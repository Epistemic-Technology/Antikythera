//! Game state: players, objects, zones, combat, continuous effects, and
//! derived characteristics. A flat, clonable value (design §4.2).

use std::cell::RefCell;
use std::sync::Arc;

use rand_chacha::ChaCha8Rng;
use serde::{Deserialize, Serialize};
use slotmap::SlotMap;
use smallvec::SmallVec;

pub use crate::card::Layer;
use crate::card::{
    AbilityId, AbilitySet, CardDef, CardPool, CardRef, CardType, CounterKind, Keyword, KeywordSet,
    Modification, ObjFilter, PaidFor, PlayerRuleKind, ReplacementAbility, RuleKind, SubtypeSet,
    SupertypeSet, TargetSpec, TypeSet,
};
use crate::event::Event;
use crate::ids::{IdMap, ObjId, PlayerId, Timestamp};
use crate::mana::{ColorSet, ManaPool};
use crate::turn::Step;
pub(crate) use static_kinds::StaticKinds;

mod stack;
pub use stack::{
    AltCast, CastInfo, DelayedTrigger, DelayedUntil, PendingTrigger, SpentMana, Spliced,
    StackAbility, extra_turn_anchor, late_combat_anchor,
};

mod pending;
mod static_kinds;
pub use pending::{DamageAssignment, Flow, MidDecision};

mod player;
pub use player::{
    HandSizeEffect, HeldCreatures, LossReason, MadeBy, PlayerState, SkipPart, SkipSpan, StepSkip,
};

mod verify;
pub use verify::{set_verify_cache, verify_cache};

#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug, Serialize, Deserialize)]
pub enum Zone {
    Library,
    Hand,
    Battlefield,
    Graveyard,
    Stack,
    Exile,
    Command,
    /// Not a zone: a phased-out permanent (CR 702.26b), still on the
    /// battlefield by the rules but treated as though it doesn't exist. It
    /// keeps its object id and is kept out of `GameState::battlefield`.
    PhasedOut,
}

impl Zone {
    /// Whether every player may look at the zone's contents (CR 400.2).
    pub const fn is_public(self) -> bool {
        matches!(
            self,
            Zone::Battlefield
                | Zone::Graveyard
                | Zone::Stack
                | Zone::Exile
                | Zone::Command
                | Zone::PhasedOut
        )
    }
}

#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug, Serialize, Deserialize)]
pub enum ObjKind {
    Card,
    Token,
    /// An emblem in the command zone (CR 114).
    Emblem,
    /// An ability on the stack (CR 113.2b). Ceases to exist when it leaves
    /// the stack.
    Ability,
}

/// A player's untapped mana sources, as `mana_sources` lists them.
pub type ManaSources = smallvec::SmallVec<[(ObjId, crate::mana::Mana); 12]>;

/// A permanent as it was just before a batch of simultaneous zone changes,
/// for leaves-the-battlefield triggers (CR 603.10a).
#[derive(Clone, Debug)]
pub struct Lookback {
    pub id: ObjId,
    pub controller: PlayerId,
    pub tapped: bool,
    pub characteristics: Characteristics,
    pub except: Option<CardRef>,
    /// Whether permanents could have triggered abilities their definitions
    /// lack then (`GameState::trigger_grants_exist`): what granted them may
    /// have left first of the batch.
    pub granted: bool,
    /// It had lost the "exile it instead" of its rules text, which isn't
    /// among `characteristics` (`CardDef::graveyard_exile`).
    pub graveyard_exile_lost: bool,
}

/// The top card of each library as an action began
/// (`GameState::tops_before`).
#[derive(Clone, Debug)]
pub struct TopsBefore {
    /// The spell or ability being cast or activated; `None` for an action
    /// done at once (a land play, a special action).
    pub by: Option<ObjId>,
    /// By player; `None` for a library that was empty, or whose top card is
    /// hidden whichever it is (`determinize`).
    pub tops: SmallVec<[Option<ObjId>; 2]>,
}

/// While it lives, `GameState::top_leaving` is set.
pub(crate) struct TopGone<'a> {
    cell: &'a std::cell::Cell<Option<PlayerId>>,
    was: Option<PlayerId>,
}

impl Drop for TopGone<'_> {
    fn drop(&mut self) {
        self.cell.set(self.was);
    }
}

/// The greatest X `GameState::spell_cant_be_cast` tries for a spell with
/// {X} under a ban by mana value.
const X_BAN_PROBE: u32 = 20;

/// Something a spell or ability can target or an effect can act on.
#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug, Serialize, Deserialize)]
pub enum Target {
    Object(ObjId),
    Player(PlayerId),
}

impl Target {
    /// A declined optional target ("up to one target artifact"): it holds
    /// the slot so the later targets keep their places (CR 601.2c). It
    /// names no object (a null key), is never legal, and doesn't count
    /// toward "all its targets are illegal" (CR 608.2b).
    #[must_use]
    pub fn none() -> Self {
        Target::Object(ObjId::default())
    }

    /// The object, if it isn't a player.
    #[must_use]
    pub fn object(&self) -> Option<ObjId> {
        match *self {
            Target::Object(id) => Some(id),
            Target::Player(_) => None,
        }
    }

    /// Whether this is a declined target's placeholder.
    #[must_use]
    pub fn is_none(self) -> bool {
        use slotmap::Key as _;
        matches!(self, Target::Object(id) if id.is_null())
    }
}

/// `GameObject::marks` bits.
/// Does not untap during its controller's next untap step (bit 8).
pub const OBJ_SKIP_UNTAP: u16 = 256;
pub const OBJ_RENOWNED: u16 = 1;
pub const OBJ_MONSTROUS: u16 = 2;
pub const OBJ_RIOT_HASTE: u16 = 4;
/// The prepared designation (CR 722.3a).
pub const OBJ_PREPARED: u16 = 8;
/// Suspected (CR 701.60): it has menace and "can't block" for as long as
/// it is suspected.
pub const OBJ_SUSPECTED: u16 = 16;
/// Came under its controller's control since the beginning of their last
/// upkeep (CR 702.30a): set as it enters and as its controller changes,
/// and turned into `OBJ_ECHO_OWED` as their next upkeep begins.
pub const OBJ_ECHO_DUE: u16 = 32;
/// Had `OBJ_ECHO_DUE` as its controller's latest upkeep began, so echo
/// triggers in that upkeep and no later one, paid or not
/// (`Condition::EchoDue`).
pub const OBJ_ECHO_OWED: u16 = 1 << 15;
/// "If it would leave the battlefield, exile it instead of putting it
/// anywhere else" (unearth, CR 702.84a; Whip of Erebos): set by
/// `Effect::ExileOnLeave`, for this object only (CR 400.7).
pub const OBJ_EXILE_ON_LEAVE: u16 = 64;
/// Exiled face down (CR 406.3): only the players in `revealed` (those an
/// effect lets look at it) know the card; to the others it has no
/// characteristics they can see. A zone change makes a new object (CR
/// 400.7), face up.
pub const OBJ_FACE_DOWN_EXILE: u16 = 128;
/// A spell to be exiled and plotted as it resolves instead of going to
/// the graveyard (`Effect::PlotOnResolve`, CR 608.2n, 702.170).
/// What the permanent's controller chose for it was chosen secretly
/// ("Then secretly choose Human, Merfolk, or Goblin.", A Killer Among Us):
/// hidden from the other players (`GameState::determinize` redraws it for
/// them) until it is revealed.
pub const OBJ_SECRET_CHOICE: u16 = 1 << 9;
pub const OBJ_PLOT_ON_RESOLVE: u16 = 1 << 10;
/// A warped card (CR 702.185a): exiled by warp's delayed trigger, for "a
/// warped creature card you own in exile" (Close Encounter). A zone
/// change makes a new object (CR 400.7), not warped.
pub const OBJ_WARPED: u16 = 1 << 11;
/// Harnessed (an Infinity Stone's "Harness ~"): its ∞ ability is active
/// (`Condition::Harnessed`). A zone change makes a new object (CR
/// 400.7), not harnessed.
pub const OBJ_HARNESSED: u16 = 1 << 12;
/// A spell that gained rebound ("Whenever you cast an instant spell from
/// your hand, it gains rebound.", Ojer Pakpatiq; CR 702.88a): cast from
/// the hand, it is exiled as it resolves and may be cast again at its
/// owner's next upkeep.
pub const OBJ_REBOUND: u16 = 1 << 14;
/// A merged permanent (CR 730.2, 702.140c), or a copy of one: it has an
/// entry in `GameState::merged` whose components' abilities it has too
/// (CR 702.140e). A zone change makes a new object (CR 400.7), not
/// merged.
pub const OBJ_MERGED: u16 = 1 << 13;

impl GameObject {
    pub const fn renowned(&self) -> bool {
        self.marks & OBJ_RENOWNED != 0
    }

    pub const fn monstrous(&self) -> bool {
        self.marks & OBJ_MONSTROUS != 0
    }

    pub const fn riot_haste(&self) -> bool {
        self.marks & OBJ_RIOT_HASTE != 0
    }

    pub const fn prepared(&self) -> bool {
        self.marks & OBJ_PREPARED != 0
    }
    pub const fn suspected(&self) -> bool {
        self.marks & OBJ_SUSPECTED != 0
    }
    /// `Condition::EchoDue`, from the beginning of its controller's upkeep.
    pub const fn echo_due(&self) -> bool {
        self.marks & OBJ_ECHO_OWED != 0
    }
    pub const fn exile_on_leave(&self) -> bool {
        self.marks & OBJ_EXILE_ON_LEAVE != 0
    }
    /// In exile face down (`OBJ_FACE_DOWN_EXILE`).
    pub fn exiled_face_down(&self) -> bool {
        self.marks & OBJ_FACE_DOWN_EXILE != 0 && self.zone == Zone::Exile
    }
}

/// Every field but `targets` and `counters` is `Copy`; `Clone` (below)
/// copies those two as slices.
#[derive(Debug)]
#[allow(clippy::struct_excessive_bools)] // independent facts
pub struct GameObject {
    /// The definition whose copiable values this object has (CR 707.2):
    /// the card itself, or what a copy effect made it a copy of.
    pub def: CardRef,
    /// The physical card (what it is again when it leaves the battlefield,
    /// CR 400.7). Equal to `def` unless a copy effect applies.
    pub card: CardRef,
    /// The definition whose `copy_except` is part of this copy's copiable
    /// values (CR 707.9b), or several (`GameState::except_pairs`): read it
    /// through `GameState::excepts`.
    pub except: Option<CardRef>,
    /// The chosen mode of a modal spell (CR 700.2) and how it was cast
    /// (kicked, with flashback), packed in one byte.
    pub cast: CastInfo,
    pub kind: ObjKind,
    pub owner: PlayerId,
    pub controller: PlayerId,
    pub zone: Zone,
    pub tapped: bool,
    pub damage: u32,
    /// Dealt damage by a deathtouch source since the last SBA check (CR 704.5h).
    pub deathtouch_damage: bool,
    /// Under its controller's control continuously since their most recent
    /// turn began (CR 302.6).
    pub controlled_since_turn_start: bool,
    /// Per-object marks (`OBJ_RENOWNED`, `OBJ_MONSTROUS`, `OBJ_RIOT_HASTE`,
    /// `OBJ_PREPARED`, `OBJ_SUSPECTED`, `OBJ_ECHO_DUE`): renowned (CR 702.112b), monstrous (CR 701.37b),
    /// riot's haste (CR 702.136a), and prepared (CR 722.3a). Two bytes, so
    /// `GameObject` stays small.
    pub marks: u16,
    /// What its controller chose as it entered ("As this land enters,
    /// choose a color", CR 614.12), for the abilities that refer to it
    /// (CR 607.2a). A new object has none (CR 400.7).
    pub chosen: Chosen,
    /// How the spell was cast, or what an exiled card is waiting for
    /// (madness, foretell, suspend, rebound).
    pub alt: AltCast,
    pub timestamp: Timestamp,
    /// Chosen targets, for a spell on the stack.
    pub targets: SmallVec<[Target; 2]>,
    /// Counters on the object (CR 122).
    pub counters: SmallVec<[(CounterKind, u32); 2]>,
    /// For Auras and Equipment: what this is attached to (CR 301.5, 303.4).
    pub attached_to: Option<ObjId>,
    /// For `ObjKind::Ability` objects.
    pub ability: Option<StackAbility>,
    /// The players (bit `i` for player `i`) who have seen this card while
    /// it is in a hidden zone: it was revealed from a hand ("Target player
    /// reveals their hand", CR 701.20) or revealed as it was put there
    /// ("reveal that card, put it into your hand"), or it came from a
    /// public zone (`GameState::seen_moving`). A zone change makes a new
    /// object (CR 400.7), so the knowledge lasts until the card moves; `determinize` keeps a card the viewer has
    /// seen where it is.
    pub revealed: u8,
    /// The base power and toughness the effect that created a token gave it
    /// (CR 111.3). Part of its copiable values (CR 707.2): a copy of it has
    /// them too.
    pub sized: TokenSize,
}

/// Which base power and toughness a token has that its definition doesn't
/// (`GameObject::sized`): an entry of `GameState::token_sizes`, counted
/// from 1, or none. One byte, as `GameObject` is cloned on every zone
/// change.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct TokenSize(u8);

impl TokenSize {
    /// The definition's.
    pub const PRINTED: Self = Self(0);

    #[inline]
    #[must_use]
    pub const fn is_printed(self) -> bool {
        self.0 == 0
    }
}

/// The base power and toughness an effect creates a token with (CR 111.3).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum CreatedSize {
    /// "Create an X/X ... token, where X is ...": X, at least 1 (the
    /// definition is 0/0).
    X(u8),
    /// "Its power is equal to that card's power and its toughness is equal
    /// to that card's toughness.": either may be negative (CR 107.1b).
    Pt(i16, i16),
}

impl GameObject {
    /// For an Aura with "Enchant player" on the battlefield (CR 303.4,
    /// 702.5): the player it is attached to ("enchanted player"), kept in
    /// `targets`, which a permanent doesn't otherwise use. A new object has
    /// none (CR 400.7).
    pub fn attached_player(&self) -> Option<PlayerId> {
        match (self.zone, self.targets.first()) {
            (Zone::Battlefield, Some(Target::Player(p))) => Some(*p),
            _ => None,
        }
    }
}

/// A choice an object remembers (`GameObject::chosen`): small, so the
/// object stays small.
#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug, Default, Serialize, Deserialize)]
pub enum Chosen {
    #[default]
    None,
    Color(crate::mana::Color),
    /// A creature type or basic land type.
    Subtype(crate::card::Subtype),
    /// A resolution's vote (CR 701.38): the votes for each of its two
    /// choices.
    Votes([u8; 2]),
    /// One of a permanent's named options (`ChoiceKind::Named`), by index.
    Option(u8),
    /// A card name ("As this artifact enters, choose a card name", CR
    /// 201.3): the pool's definition of that name (the pool holds one
    /// definition per name), in three bytes (`Chosen::card`) so the
    /// object stays small.
    Card([u8; 3]),
    /// A player and a card name ("choose an opponent and a card name",
    /// Booby Trap): the definition in the low 20 bits, as `Card` has it,
    /// the player in the high 4.
    CardFor([u8; 3]),
    /// Odd (`true`) or even, for "with mana value of the chosen quality".
    Parity(bool),
    /// Land (`true`) or nonland, for "a card of the chosen kind"
    /// (Abundant Harvest).
    LandOrNonland(bool),
    /// A number ("Choose a number between 0 and 10.").
    Number(u8),
    /// A noted life total ("note your life total", Sigarda's Splendor),
    /// little-endian `i16` bytes so the choice stays byte-aligned.
    NotedLife([u8; 2]),
    /// A card type ("choose a card type other than creature").
    CardType(crate::card::CardType),
    /// A player ("As this creature enters, choose an opponent.", "choose
    /// a player"): `ChoiceKind::Player`, read by "the chosen player".
    Player(PlayerId),
    /// Two colors ("As this artifact enters, choose two colors.",
    /// Tablet of the Guilds): `ChoiceKind::TwoColors`; "of the chosen
    /// colors" is at least one of them.
    Colors(crate::mana::ColorSet),
}

impl PlayableExile {
    /// `faces`: every way allowed.
    pub const FACES_ALL: u8 = 0;
    /// The bit of `faces` for the card cast face down (CR 702.37c).
    pub const FACE_DOWN: u8 = 1 << 7;

    /// Whether the permission lets the card be cast face down for {3}: it
    /// covers that spell, and leaves the player the choice of an
    /// alternative cost (CR 118.9a).
    pub fn allows_face_down(&self) -> bool {
        !(self.free || self.rider.life || self.rider.waterbend || self.adventure)
            && (self.faces == Self::FACES_ALL || self.faces & Self::FACE_DOWN != 0)
    }

    /// The alternative cost the permission has a spell with the
    /// characteristics `def` cast for: "without paying its mana cost",
    /// "by waterbending {X}", "pay life equal to its mana value"; or
    /// `AltCast::None`, its own costs.
    pub fn alternative(&self, def: &crate::card::CardDef) -> AltCast {
        // "You may cast Equipment spells this way without paying their
        // mana costs." (Nahiri, Forged in Fury).
        if self.free || (self.rider.free_equipment && def.is_equipment()) {
            AltCast::Free
        } else if self.rider.waterbend {
            AltCast::Waterbend
        } else if self.rider.life {
            AltCast::PayLife
        } else {
            AltCast::None
        }
    }

    /// Whether a card with the characteristics `def` may be cast by the
    /// permission without paying its mana cost (`Choice::CastFree`) or for
    /// it (`Choice::Cast`), as its player likes.
    pub fn either_cost(&self, def: &crate::card::CardDef) -> bool {
        self.rider.free_equipment && !self.free && def.is_equipment()
    }

    /// Whether the permission lets the card be cast as its face `face`
    /// (`None`: the card itself).
    pub const fn allows_face(&self, face: Option<usize>) -> bool {
        let bit = match face {
            None => 0,
            Some(i) if i < 6 => i + 1,
            Some(_) => return false,
        };
        self.faces == Self::FACES_ALL || self.faces & (1 << bit) != 0
    }
}

impl Chosen {
    /// A chosen card name (`Chosen::Card`).
    pub fn card(def: crate::card::CardRef) -> Self {
        debug_assert!(def.0 < 1 << 24, "a card pool of over 16M definitions");
        let [a, b, c, _] = def.0.to_le_bytes();
        Chosen::Card([a, b, c])
    }

    /// A player and a card name chosen together (`Chosen::CardFor`).
    pub fn card_for(p: PlayerId, def: crate::card::CardRef) -> Self {
        debug_assert!(
            def.0 < 1 << 20 && p.index() < 16,
            "a card pool of over 1M definitions, or a game of over 16 players"
        );
        let player = u32::try_from(p.index()).unwrap_or(0) << 20;
        let [a, b, c, _] = (def.0 | player).to_le_bytes();
        Chosen::CardFor([a, b, c])
    }

    /// The card name chosen, as its definition.
    pub const fn card_ref(self) -> Option<crate::card::CardRef> {
        match self {
            Chosen::CardFor([a, b, c]) => {
                Some(crate::card::CardRef(u32::from_le_bytes([a, b, c & 15, 0])))
            }
            Chosen::Card([a, b, c]) => Some(crate::card::CardRef(u32::from_le_bytes([a, b, c, 0]))),
            _ => None,
        }
    }

    pub const fn color(self) -> Option<crate::mana::Color> {
        match self {
            Chosen::Color(c) => Some(c),
            _ => None,
        }
    }

    /// The player chosen ("the chosen player").
    pub const fn player(self) -> Option<PlayerId> {
        match self {
            Chosen::Player(p) => Some(p),
            Chosen::CardFor([_, _, c]) => Some(PlayerId(c >> 4)),
            _ => None,
        }
    }
}

/// Cards waiting to be cast from exile, and foretold ones.
#[derive(Clone, Debug, Default)]
pub struct ExileCasts {
    /// Cards to be cast as the current resolution finishes ("you may cast
    /// it without paying its mana cost"): the caster, the card, how.
    pub pending: Vec<(PlayerId, ObjId, AltCast)>,
    /// Whether the player has chosen the order of the pending casts already
    /// (`order_pending_casts`).
    pub ordered: bool,
    /// Copies of cards waiting to be cast, each with the card a decision
    /// shows for it (the copy doesn't exist before the resolution).
    pub shown: Vec<(ObjId, ObjId)>,
    /// The spell or ability whose resolution the pending casts are part
    /// of: still on the stack while they are cast (CR 608.2g, 608.2n), it
    /// leaves once they have been. With `true`, exiled ("Exile
    /// Spelltwine.").
    pub unfinished: Option<(ObjId, bool)>,
    /// Whether the resolving spell's own text exiles it after the pending
    /// casts.
    pub then_exile: bool,
    /// The unfinished ability exiles its source and returns it once the
    /// pending casts are done: the source, the controller and the
    /// instructions (The Great Synthesis).
    pub then_return: Option<(ObjId, PlayerId, Vec<crate::card::Effect>)>,
    /// How many times each spell the unfinished resolution cast is copied
    /// once they are on the stack (Finale of Promise).
    pub then_copy: u32,
    /// "If you do, exile the enchanted card and attach this Aura to another
    /// instant card in a graveyard.", once the copy has been cast
    /// (Spellweaver Volute): the Aura, the card it enchanted, and the
    /// ability's controller.
    pub then_move_aura: Option<(ObjId, ObjId, PlayerId)>,
    /// "Until end of turn, you may cast instant and sorcery spells from any
    /// graveyard." (The Great Work): the player and the source; cards put
    /// into a graveyard later in the turn too.
    pub any_graveyard: Vec<(PlayerId, ObjId)>,
    /// Library cards put into their owner's graveyard once nothing is
    /// pending ("You may cast ... from among them. Then that player puts
    /// the rest into their graveyard.", Talent of the Telepath).
    pub then_graveyard: Vec<ObjId>,
    /// Exiled cards put on the bottom of their owner's library in a random
    /// order once nothing is pending: they are still in exile as a card
    /// found among them is cast (cascade, CR 702.85a; discover, CR 701.57a).
    pub then_bottom: Vec<ObjId>,
    /// Pending cards to be cast transformed, with the face they are cast
    /// as (CR 712.11a: a defeated Siege).
    pub transformed: Vec<(ObjId, CardRef)>,
    /// Pending cards to be cast for an alternative cost (CR 118.9a), with
    /// the way chosen (`GameState::effect_own_ways`).
    pub own_ways: Vec<(ObjId, crate::decision::Choice)>,
    /// Cards foretold or plotted this turn (CR 702.143a, 702.170d:
    /// castable on a later turn).
    pub foretold_this_turn: Vec<ObjId>,
    /// Cards discarded into exile by a granted madness (Falkenrath
    /// Gorger): still castable for their mana cost if the grant has gone
    /// before the madness trigger resolves (its ruling).
    pub madness_granted: Vec<ObjId>,
    /// Cards revealed for a miracle ability something gave them (CR
    /// 702.94a), and the spells they become: that ability's cost, fixed as
    /// it triggered (CR 113.7a), and whether it is the one being cast for
    /// (a card may have a miracle cost of its own too).
    pub miracle_granted: Vec<(ObjId, crate::mana::ManaCost, bool)>,
    /// Cards exiled by impulse effects that a player may play.
    pub playable: Vec<PlayableExile>,
    /// "you may play a card exiled with Raphael" this turn (`ONE_OF`): the
    /// player, the source, and how many such permissions are unused. Each
    /// covers whatever is exiled with the source at the time, a card exiled
    /// later in the turn too (CR 611.2c: it changes no characteristics).
    pub one_of_plays: Vec<(PlayerId, ObjId, u32)>,
    /// Whether some `playable` entry ever had a `CastRider`: until one
    /// does, offers don't look for one.
    pub riders: bool,
    /// Spells being cast or on the stack by such a permission, with its
    /// rider, for their payment (`spell_basis`).
    pub rider_spells: Vec<(ObjId, crate::card::CastRider)>,
    /// Cards an effect is casting as it resolves (`pending`) with what its
    /// text adds ("and mana of any type can be spent to cast that spell",
    /// "If that spell would be put into a graveyard, exile it instead"):
    /// the caster, the card, the rider (`Effect::CastFree`). Read like a
    /// permission's rider (`permission_rider`); dropped as the cast
    /// begins.
    pub effect_riders: Vec<(PlayerId, ObjId, crate::card::CastRider)>,
    /// Spells cast from among cards exiled with a permanent whose
    /// permission says "If you cast a spell this way, that creature enters
    /// with a finality counter on it." (`PlayExiledMore::finality`).
    pub finality: Vec<ObjId>,
    /// Pending cards, and the one being cast, whose effect says where they
    /// go if they aren't cast: one not cast after all, its targets gone as
    /// the cast begins or the cast undone (CR 733.1), goes there.
    pub if_uncast: Vec<(ObjId, IfUncast)>,
}

/// Where a card an effect let a player cast goes if they don't.
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub enum IfUncast {
    /// Its owner's hand (discover, CR 701.57a).
    Hand,
    /// The bottom of its owner's library (cascade, CR 702.85a; ripple, CR
    /// 702.60a).
    LibraryBottom,
    Graveyard,
    Exile,
    /// Its owner's graveyard, still the discarded card (CR 702.35a).
    Madness,
}

/// `PlayableExile::own_ends` for a warped card exiled this turn: castable
/// from the next turn on (CR 702.185a).
pub const WARP_LATER: u8 = u8::MAX;

/// `PlayableExile::own_ends` with `PlayUntil::ThisTurn`: one of the cards
/// with this mark and the same source and player may be played for each
/// time the effect gave the permission (`Effect::PlayOneExiledWith`,
/// `ExileCasts::one_of_plays`); the last play ends the others'.
pub const ONE_OF: u8 = u8::MAX - 1;

/// `PlayableExile::own_ends` with `PlayUntil::YourNextEndStep`: this plus a
/// player's index for a permission that ends at that player's next end step
/// and not its own player's (Rocco, Street Chef).
pub const END_STEP_OF: u8 = 1 << 7;

/// An exiled card a player may play (impulse draw), and until when.
#[derive(Copy, Clone, Debug)]
#[allow(clippy::struct_excessive_bools)] // independent printed options
pub struct PlayableExile {
    pub card: ObjId,
    pub player: PlayerId,
    pub until: crate::card::PlayUntil,
    /// "you may play it if you control a Kavu": the pool's static
    /// condition, judged for the player whenever they could play it.
    pub cond: Option<u16>,
    /// For `EndOfYourNextTurn`: how many more of the player's turns must
    /// end before the permission does. `WARP_LATER` with `Forever`: not
    /// until a later turn (CR 702.185a).
    pub own_ends: u8,
    /// "you may cast that card": a spell only, not a land play.
    pub cast_only: bool,
    /// "... without paying its mana cost".
    pub free: bool,
    /// The permanent whose control the permission lasts for
    /// (`PlayUntil::WhileYouControlSource`).
    pub source: ObjId,
    /// "you may cast it from your graveyard as an Adventure": only the
    /// Adventure half (CR 715.3).
    pub adventure: bool,
    /// "You may cast noncreature spells from among them" (Narset,
    /// Enlightened Master): the ways the permission's filter allows, each
    /// judged with the characteristics of the face cast (CR 715.3a-b,
    /// 712.11c). 0: every way; otherwise bit 0 the card itself and bit
    /// `i + 1` its face `i` (`PlayableExile::FACES_ALL`), the last bit
    /// the card face down (`FACE_DOWN`).
    pub faces: u8,
    /// "..., and mana of any type can be spent to cast that spell".
    pub rider: crate::card::CastRider,
    /// "you may play one of those cards" (Flameskull): playing one of the
    /// cards of this group ends the others' permissions (as `ONE_OF`, with
    /// any duration). Each time the effect happens gives a permission of
    /// its own, named by the first card it covers.
    pub one_of: Option<ObjId>,
    /// With `one_of`, "you may play up to two of those cards" (March of
    /// Reckless Joy): the first play leaves the others one more
    /// (`one_of` alone).
    pub two: bool,
}

/// The mana spent to cast a spell (CR 601.2h), as much as cards ask
/// about: how much of each color, colorless, and how much came from
/// Treasures.
/// One mana in a player's pool that may be spent only as `restriction`
/// allows (CR 106.6; `GameState::restricted_pool`). A "chosen" filter in
/// the restriction is already filled in from its source.
#[derive(Clone, Eq, PartialEq, Debug)]
pub struct RestrictedMana {
    pub player: PlayerId,
    /// A color or colorless, never `Any` or `Chosen`.
    pub mana: crate::mana::Mana,
    pub restriction: Box<crate::card::ManaRestriction>,
    /// "When you spend this mana to cast ...": what it triggers.
    pub rider: Option<Box<ManaRider>>,
    /// "Until end of turn, you don't lose this mana as steps and phases
    /// end." (Karn, Legacy Reforged; `Effect::KeepMana`): kept until the
    /// cleanup step (CR 500.4).
    pub turn: bool,
}

/// A rider on restricted mana (`Effect::SpendRider`): spent to cast a
/// spell matching `spells`, it triggers `ability` of `source`.
#[derive(Clone, Eq, PartialEq, Debug)]
pub struct ManaRider {
    /// No trigger: it happens as the spell is cast (`Effect::SpendRider`).
    pub at_once: bool,
    pub spells: crate::card::ObjFilter,
    pub ability: crate::card::AbilityId,
    pub source: ObjId,
    pub def: crate::card::CardRef,
}

impl GameState {
    /// How much restricted mana of each kind `p` has in their pool.
    pub fn restricted_pool_of(&self, p: PlayerId) -> ManaPool {
        let mut out = ManaPool::default();
        for u in self.restricted_pool.iter().filter(|u| u.player == p) {
            out.add(u.mana);
        }
        out
    }
}

/// A state snapshot (before an action that may ask a question midway)
/// clones every object; the derived `Clone` cloned the two small vectors
/// element by element, out of line, at 180 instructions an object.
impl Clone for GameObject {
    #[allow(clippy::inline_always)] // measured: out of line costs a copied state a memcpy an object
    #[inline(always)]
    fn clone(&self) -> Self {
        // Most objects (a library's cards) have neither targets nor
        // counters: `from_slice` copies even an empty slice with a call
        // to `memcpy`.
        GameObject {
            targets: if self.targets.is_empty() {
                SmallVec::new()
            } else {
                SmallVec::from_slice(&self.targets)
            },
            counters: if self.counters.is_empty() {
                SmallVec::new()
            } else {
                SmallVec::from_slice(&self.counters)
            },
            ..*self
        }
    }
}

impl GameObject {
    /// Whether a copy effect applies (CR 707).
    pub fn is_copy(&self) -> bool {
        self.def != self.card || self.except.is_some()
    }

    pub fn counters(&self, kind: CounterKind) -> u32 {
        if kind == CounterKind::Any {
            return self.counters.iter().map(|(_, n)| *n).sum();
        }
        self.counters
            .iter()
            .find(|(k, _)| *k == kind)
            .map_or(0, |(_, n)| *n)
    }

    pub fn add_counters(&mut self, kind: CounterKind, n: u32) {
        if let Some(slot) = self.counters.iter_mut().find(|(k, _)| *k == kind) {
            slot.1 += n;
        } else {
            self.counters.push((kind, n));
        }
    }

    /// Whether its counters satisfy "with a +1/+1 counter on it", "with
    /// three or more level counters on it" (CR 122.1).
    pub fn counters_match(&self, q: crate::card::CounterQual) -> bool {
        match q {
            crate::card::CounterQual::Any => self.counters.iter().any(|(_, n)| *n > 0),
            crate::card::CounterQual::Kind(k) => self.counters(k) > 0,
            crate::card::CounterQual::AtLeast(k, n) => self.counters(k) >= n,
            crate::card::CounterQual::NoCounters => self.counters.iter().all(|(_, n)| *n == 0),
            crate::card::CounterQual::Without(k) => self.counters(k) == 0,
        }
    }

    pub fn remove_counters(&mut self, kind: CounterKind, n: u32) {
        if let Some(i) = self.counters.iter().position(|(k, _)| *k == kind) {
            self.counters[i].1 = self.counters[i].1.saturating_sub(n);
            if self.counters[i].1 == 0 {
                self.counters.remove(i);
            }
        }
    }
}

/// A phased-out permanent (CR 702.26b).
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub struct PhasedOut {
    pub id: ObjId,
    /// The player it phased out under: it phases in during their untap
    /// step (CR 702.26a).
    pub controller: PlayerId,
    /// It phased out with the permanent it's attached to and phases in
    /// with it (CR 702.26g).
    pub indirect: bool,
    /// "Until the end of your next turn, they can't phase in." (Teferi,
    /// Timeless Voyager): it stays phased out while this holds
    /// (`Effect::NoPhaseIn`).
    pub lock: PhaseLock,
}

/// How long a phased-out permanent can't phase in (`PhasedOut::lock`, CR
/// 702.26a, 611.2b).
#[derive(Copy, Clone, Eq, PartialEq, Debug, Default)]
pub enum PhaseLock {
    #[default]
    None,
    /// "until the end of your next turn": until the player's turn whose
    /// `turns_begun` count is this one has ended.
    UntilTurnEnds(PlayerId, u32),
    /// "for as long as you control this Saga": while the object is on the
    /// battlefield under that player's control.
    WhileControlled(ObjId, PlayerId),
    /// "until this enchantment leaves the battlefield" (Out of Time): it
    /// phases in as that object leaves (CR 610.3), and tapped if set
    /// ("Tap that creature as it phases in this way.", Oubliette).
    UntilLeaves(ObjId, bool),
}

#[derive(Clone, Debug)]
pub struct Attacker {
    pub id: ObjId,
    /// The null object once the planeswalker or battle it attacked was
    /// removed from combat: it attacks nothing (CR 506.4c).
    pub attacking: Target,
    /// What it attacks, or did until that left combat, is a planeswalker
    /// (CR 702.19e).
    pub at_planeswalker: bool,
    pub blockers: SmallVec<[ObjId; 4]>,
    /// Set once blockers are declared; stays true even if blockers leave
    /// combat (CR 509.1h).
    pub blocked: bool,
}

/// A player who makes another's declaration of attackers or blockers
/// (`Effect::ChooseBlocks`, `Effect::ChooseAttackers`).
#[derive(Copy, Clone, Debug)]
pub struct CombatChooser {
    pub chooser: PlayerId,
    /// The combat of the turn it is for ("this combat"), or every combat
    /// this turn.
    pub combat: Option<u8>,
    /// The attackers rather than the blockers.
    pub attackers: bool,
    /// "Creatures your opponents control block this turn if able": each
    /// creature of an opponent of `chooser` blocks if able.
    pub must_block: bool,
}

/// What happened to the source of an ability on the stack
/// (`GameState::source_broke`).
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub enum SourceBroke {
    Untapped,
    Lost,
}

/// The creatures an `AttackDemand` on no one creature binds, whenever they
/// arrived (CR 611.2c: it changes no characteristics, so it isn't locked to
/// those there as it began).
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub enum DemandGroup {
    /// Those `player` controls.
    Theirs,
    /// Those `player` controls that aren't Walls (Maddening Imp).
    TheirNonWalls,
    /// Each creature, `by` being a player it must not attack if able
    /// (Maximum Carnage).
    Everyones,
}

/// An attack requirement (`GameState::attack_demands`).
#[derive(Copy, Clone, Debug)]
pub struct AttackDemand {
    /// One creature, or (`None`) each creature of `group`.
    pub creature: Option<ObjId>,
    pub group: DemandGroup,
    pub player: PlayerId,
    /// What it must attack if able: a player or a planeswalker; `None`,
    /// anything.
    pub aim: Option<Target>,
    /// It must attack a player, whoever it can (`DemandAim::Player`).
    pub a_player: bool,
    pub span: crate::card::DemandSpan,
    /// The player whose next turn ends an `UntilYourNextTurn` one.
    pub by: PlayerId,
    /// The turn it was made in.
    pub created: u32,
    /// For a `NextTurn` one, the turn it applies in, once begun.
    pub started: Option<u32>,
    /// The permanent whose ability says "each of those creatures" of the
    /// creatures it made attack (Maddening Imp).
    pub those_of: Option<ObjId>,
}

/// A block declared this turn (`GameState::blocks_this_turn`).
#[derive(Copy, Clone, Debug)]
pub struct BlockRecord {
    pub blocker: ObjId,
    pub attacker: ObjId,
    /// `GameState::combats_this_turn` as it was declared.
    pub combat: u8,
    pub blocker_c: Characteristics,
    pub attacker_c: Characteristics,
}

/// A creature that left the battlefield while in combat, as it last existed
/// (CR 608.2h).
#[derive(Clone, Debug)]
pub struct GoneFromCombat {
    pub id: ObjId,
    /// The creatures that were blocking it.
    pub blockers: SmallVec<[ObjId; 4]>,
    /// The attackers it was blocking.
    pub blocked: SmallVec<[ObjId; 4]>,
}

#[derive(Clone, Debug, Default)]
pub struct CombatState {
    pub attackers: Vec<Attacker>,
    /// The permanents being attacked, and whether each was a planeswalker
    /// and a battle at the last check (CR 506.4: one that stops being what
    /// was attacked is removed from combat).
    pub attacked: SmallVec<[(ObjId, bool, bool); 1]>,
    /// Attacking bands (CR 702.22c), two or more creatures each.
    pub bands: Vec<Vec<ObjId>>,
    /// Whether a first-strike combat damage step occurred this combat (CR 510.4).
    pub had_first_strike_step: bool,
    /// The creatures with first strike or double strike as that step
    /// began: of these only one with double strike now assigns damage in
    /// the second step (CR 510.4, 702.4c, 702.7c).
    pub struck_first: Vec<ObjId>,
    /// Creatures that attacked or blocked and have since been removed
    /// from combat, or whose attacker has ("if this creature attacked or
    /// blocked this combat").
    pub left: Vec<ObjId>,
    /// Attackers removed from combat, as they were: "sacrifice it. If you
    /// do, it deals 4 damage to each creature blocking it" (Ib Halfheart,
    /// Goblin Tactician) reads its blockers as it last existed (CR
    /// 608.2h).
    pub left_attackers: Vec<Attacker>,
    /// Blocking creatures of which an attacker they blocked has left
    /// combat: each goes on being a blocking creature until it leaves
    /// combat itself (CR 506.4, 509.1g).
    pub still_blocking: Vec<ObjId>,
    /// Creatures that left the battlefield while in combat.
    pub gone: Vec<GoneFromCombat>,
    /// The total power of the creatures declared as attackers this
    /// combat, as they were declared (pack tactics).
    pub attacked_power: i32,
    /// Declarations another player made (Odric, Master Tactician; Master
    /// Warcraft) whose costs the creatures' controller wouldn't pay: they
    /// aren't proposed again.
    pub refused_blocks: Vec<Vec<(ObjId, ObjId)>>,
    pub refused_attacks: Vec<Vec<ObjId>>,
    /// Whether this combat has come to its declare blockers step: not if
    /// the step was skipped, no creature having attacked (CR 508.8).
    pub blockers_step: bool,
}

impl CombatState {
    pub fn attacker(&self, id: ObjId) -> Option<&Attacker> {
        self.attackers.iter().find(|a| a.id == id)
    }

    /// Whether these blocks were proposed and refused (`refused_blocks`).
    pub fn blocks_refused(&self, set: &[(ObjId, ObjId)]) -> bool {
        self.refused_blocks
            .iter()
            .any(|r| r.len() == set.len() && r.iter().all(|x| set.contains(x)))
    }

    /// `blocks_refused` for attackers.
    pub fn attack_refused(&self, set: &[ObjId]) -> bool {
        self.refused_attacks
            .iter()
            .any(|r| r.len() == set.len() && r.iter().all(|x| set.contains(x)))
    }

    /// The other creatures in `id`'s attacking band (CR 702.22).
    pub fn band_of(&self, id: ObjId) -> &[ObjId] {
        self.bands
            .iter()
            .find(|b| b.contains(&id))
            .map_or(&[], Vec::as_slice)
    }

    /// `id` and the other creatures in its attacking band.
    pub fn with_band(&self, id: ObjId) -> SmallVec<[ObjId; 4]> {
        let others = self.band_of(id).iter().copied().filter(|x| *x != id);
        std::iter::once(id).chain(others).collect()
    }

    pub fn attacker_mut(&mut self, id: ObjId) -> Option<&mut Attacker> {
        self.attackers.iter_mut().find(|a| a.id == id)
    }

    pub fn blocked_by(&self, blocker: ObjId) -> Option<ObjId> {
        self.attackers
            .iter()
            .find(|a| a.blockers.contains(&blocker))
            .map(|a| a.id)
    }

    /// Whether `id` is a blocking creature (CR 509.1g), also once what it
    /// blocked has left combat.
    pub fn is_blocking(&self, id: ObjId) -> bool {
        self.still_blocking.contains(&id) || self.blocked_by(id).is_some()
    }

    /// Whether `id` is an attacking or a blocking creature.
    pub fn is_in_combat(&self, id: ObjId) -> bool {
        self.attacker(id).is_some() || self.is_blocking(id)
    }

    /// The attacking and the blocking creatures; a blocker may come up more
    /// than once.
    pub fn creatures(&self) -> impl Iterator<Item = ObjId> + '_ {
        self.attackers
            .iter()
            .flat_map(|a| std::iter::once(a.id).chain(a.blockers.iter().copied()))
            .chain(self.still_blocking.iter().copied())
    }
}

#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub enum Duration {
    UntilEndOfTurn,
    Permanent,
    /// Until the given player's next turn begins (CR 611.2b): "until your
    /// next turn".
    UntilYourNextTurn(PlayerId),
    /// "For as long as this creature remains on the battlefield" (CR
    /// 611.2b): while that object is on the battlefield.
    WhileOnBattlefield(ObjId),
    /// "For as long as it remains tapped" (CR 611.2b): while that object
    /// is a tapped permanent.
    WhileTapped(ObjId),
    /// "For as long as you control this creature" (CR 611.2b): while that
    /// object is on the battlefield under that player's control.
    WhileControlled(ObjId, PlayerId),
    /// "For as long as you control this creature and it remains tapped"
    /// (CR 611.2b): while that object is a tapped permanent under that
    /// player's control.
    WhileTappedControlled(ObjId, PlayerId),
    /// "Until this card is cast from exile": until that object leaves
    /// exile as it is cast (CR 601.2a); left another way, for good.
    WhileInExile(ObjId),
    /// "Until end of combat", "this combat" (CR 500.5a, 511.2): ends as
    /// the combat phase ends; at the cleanup step if no combat phase
    /// ended first.
    UntilEndOfCombat,
    /// "For as long as it has a blight counter on it" (CR 611.2b): while
    /// that object is a permanent with a counter of that kind.
    WhileCounter(ObjId, crate::card::CounterKind),
    /// "For as long as that Aura is attached to it" (CR 611.2b): while
    /// the first object, an Aura on the battlefield, is attached to the
    /// second.
    WhileAttached(ObjId, ObjId),
    /// "Until the end of your next turn" (CR 611.2b, 514.2): ends in the
    /// cleanup step of that player's next turn, a turn after the given
    /// one (the turn the effect began).
    UntilEndOfYourNextTurn(PlayerId, u32),
    /// "until the end of your next upkeep" (Halfdane): the player and how
    /// many upkeep steps had begun as it did (`GameState::upkeeps_begun`),
    /// the last of which doesn't end it.
    UntilEndOfYourNextUpkeep(PlayerId, u32),
    /// "For as long as that creature is enchanted" (CR 611.2b, 303.4):
    /// while that object is a permanent with an Aura attached to it.
    WhileEnchanted(ObjId),
}

impl Duration {
    /// Durations over by the cleanup step (CR 514.2): "until end of turn",
    /// and "until end of combat" if no combat phase ended it first.
    #[inline]
    pub fn ends_with_turn(self) -> bool {
        matches!(self, Duration::UntilEndOfTurn | Duration::UntilEndOfCombat)
    }

    /// Over by this turn's cleanup step, `active` the active player and
    /// `turn` the turn number: the turn's durations, and "until the end of
    /// your next turn" in that player's next turn.
    #[inline]
    pub fn ends_at_cleanup(self, active: PlayerId, turn: u32) -> bool {
        match self {
            Duration::UntilEndOfYourNextTurn(p, from) => p == active && turn > from,
            d => d.ends_with_turn(),
        }
    }

    /// Durations that end when an object leaves, untaps, or changes
    /// control: checked with the state-based actions.
    pub const fn linked(self) -> bool {
        matches!(
            self,
            Duration::WhileOnBattlefield(_)
                | Duration::WhileTapped(_)
                | Duration::WhileControlled(..)
                | Duration::WhileTappedControlled(..)
                | Duration::WhileInExile(_)
                | Duration::WhileCounter(..)
                | Duration::WhileAttached(..)
                | Duration::WhileEnchanted(_)
        )
    }
}

/// What a stored continuous effect applies to.
#[derive(Clone, Debug)]
#[allow(clippy::large_enum_variant)] // a filter, as written; few are stored
pub enum Affected {
    /// A set locked in when the effect was created (CR 611.2c).
    Objects(SmallVec<[ObjId; 2]>),
    /// A filter re-evaluated as the layers are applied (CR 611.3), judged
    /// from `controller`'s point of view.
    Filter {
        filter: ObjFilter,
        controller: PlayerId,
    },
}

/// A continuous effect created by a resolving spell or ability (CR 611.2).
/// Effects of static abilities are not stored; the layer algorithm derives
/// them from the battlefield each time (CR 611.3).
#[derive(Clone, Debug)]
pub struct ContinuousEffect {
    pub source: Option<ObjId>,
    /// The player who controlled the spell or ability that created it
    /// (CR 611.2: the effect's controller), for "you" filters and control
    /// changes.
    pub controller: PlayerId,
    pub timestamp: Timestamp,
    pub duration: Duration,
    pub affected: Affected,
    pub parts: SmallVec<[Modification; 2]>,
}

/// A text-changing effect on one object (`GameState::text_changes`).
#[derive(Copy, Clone, Debug)]
pub struct TextChange {
    pub obj: ObjId,
    pub map: crate::card::TextMap,
    pub timestamp: Timestamp,
    pub duration: Duration,
}

/// An effect that made a spell on the stack a color
/// (`GameState::spell_colors`).
#[derive(Copy, Clone, Debug)]
pub struct SpellColor {
    pub spell: ObjId,
    pub colors: ColorSet,
    /// The rest of the continuous effect it is, for the permanent the
    /// spell becomes.
    pub source: ObjId,
    pub controller: PlayerId,
    pub timestamp: Timestamp,
    pub duration: Duration,
}

/// A replacement or prevention effect created by a resolving spell or
/// ability (CR 614.3, 615.3): Fog's "this turn" effect, a damage shield.
/// Effects of static abilities are not stored; the pipeline reads them from
/// the battlefield each time.
#[derive(Clone, Debug)]
pub struct ReplacementEffect {
    /// "The next time one or more ... enter this turn" (CR 614.1c): used
    /// up by the first event it applies to (`remaining` 0 once it has),
    /// applying to the rest of that event's objects; removed before the
    /// next time a player would receive priority.
    pub next_batch: bool,
    /// The event (`GameState::batch_from`) a `next_batch` effect was used
    /// by: it applies to that event's other objects only.
    pub used_in: Option<Timestamp>,
    pub source: Option<ObjId>,
    /// The card the effect came from, for naming it.
    pub def: CardRef,
    pub controller: PlayerId,
    pub timestamp: Timestamp,
    pub duration: Duration,
    pub ability: ReplacementAbility,
    /// The spell's chosen target this effect is locked to (CR 611.2c).
    pub target: Option<Target>,
    /// Damage left on a shield (CR 615.7); 1 for an unused "next time"
    /// shield.
    pub remaining: u32,
    /// The damage source the controller chose as the effect was created
    /// (CR 609.7a).
    pub chosen: Option<ObjId>,
    /// Where a redirection effect sends the damage (CR 614.9), locked in
    /// when the effect was created.
    pub redirect: Option<Target>,
    /// The creating spell's or ability's targets, with whether each was
    /// legal as it resolved, for the effects that happen as it applies
    /// ("If damage is prevented this way, Divine Deflection deals that
    /// much damage to any target.", CR 615.5): empty for an effect locked
    /// to one target or with no such effects.
    pub then_targets: Vec<(Target, bool)>,
}

/// A "can't" effect from a resolved spell (CR 614.17), until end of turn.
#[derive(Copy, Clone, Debug)]
pub struct RuleEffect {
    pub kind: RuleKind,
    pub duration: Duration,
}

/// A chosen-name ban from a resolved spell (CR 614.17, 201.3), until
/// `until`'s next turn begins: spells with `name` can't be cast (by
/// `until`'s opponents only, with `opponents`), and with `lands`, lands
/// with that name can't be played.
#[derive(Copy, Clone, Debug)]
pub struct NameRule {
    pub name: crate::card::CardRef,
    /// The name itself when it isn't `name`'s card's: the one an object
    /// had as it last existed (`Effect::BanOwnerName`; an effect may have
    /// renamed it, CR 201.1). `NameId::NONE`: `name`'s.
    pub named: crate::card::NameId,
    pub until: PlayerId,
    pub opponents: bool,
    pub lands: bool,
    /// Only this player (`Effect::BanOwnerName`: "That creature's owner
    /// can't cast ...").
    pub only: Option<PlayerId>,
}

/// "You control target opponent during their next turn." (CR 723): the
/// `controller` makes every choice and decision `controlled` makes (CR
/// 723.5) during `controlled`'s next turn, from its beginning until the
/// next turn begins (CR 723.1), or only during the next combat phase of
/// their own turns with `combat_only` (Secret of Bloodbending). `turn` is
/// the turn it applies to, `None` until that player's next turn or combat
/// phase begins (a skipped one isn't taken, CR 723.1b). Only control of the player
/// changes (CR 723.3): objects keep their controllers, and the controlled
/// player stays the active player.
/// A pending restart of the game (CR 727): the player whose ability
/// restarted it (the new game's starting player, CR 727.1a) and the cards
/// left in exile (CR 727.5), to be put onto the battlefield under that
/// player's control as the ability finishes resolving: Karn Liberated's
/// non-Aura permanent cards.
#[derive(Clone, Debug)]
pub struct Restart {
    pub by: PlayerId,
    pub keep: Vec<ObjId>,
}

#[derive(Copy, Clone, Debug)]
pub struct PlayerControl {
    pub controller: PlayerId,
    pub controlled: PlayerId,
    pub combat_only: bool,
    pub turn: Option<u32>,
    /// With `combat_only`: which of that turn's combat phases it is
    /// (`GameState::combats_this_turn`).
    pub combat: u8,
}

/// What spells a player casts this turn cost or have, from a resolved
/// effect (`Effect::SpellsThisTurn`, CR 601.2f, 611.2a): "Spells you cast
/// this turn that are black and/or red cost {X} less to cast" (`less`
/// fixed as it resolved), "The next noncreature spell you cast this turn
/// has affinity for artifacts" (`next`: the first matching spell cast uses
/// it up).
#[derive(Clone, Debug)]
pub struct TurnSpellChange {
    pub player: PlayerId,
    pub spells: crate::card::ObjFilter,
    pub less: u32,
    /// Generic mana added instead ("spells they cast this turn cost {2}
    /// more to cast", Academy Loremaster).
    pub more: u32,
    pub grant: Option<Box<crate::card::SpellGrant>>,
    pub next: bool,
    /// "Until your next turn, ...": kept past the turn's end until this
    /// player's next turn begins (CR 611.2b).
    pub until_turn_of: Option<PlayerId>,
}

/// A "can't" effect on one player from a resolved spell (CR 614.17),
/// until end of turn: "Target player can't play lands this turn."
#[derive(Copy, Clone, Debug)]
pub struct PlayerRuleEffect {
    pub player: PlayerId,
    pub kind: PlayerRuleKind,
    /// "for as long as this creature remains on the battlefield"
    /// (`PlayerRuleKind::CantGetCountersWhileSource`): the effect applies
    /// only while this object is on the battlefield (CR 611.2b; a new
    /// object after a zone change, CR 400.7, doesn't count).
    pub source: Option<ObjId>,
}

/// "This creature loses this ability and becomes an Aura enchantment with
/// enchant creature. ... You may pay {W} to end this effect."
#[derive(Clone, Debug)]
pub struct LicidEffect {
    pub obj: ObjId,
    pub player: PlayerId,
    pub pay: crate::mana::ManaCost,
    /// The definition it goes back to.
    pub was: crate::card::CardRef,
}

/// A resolved epic spell (CR 702.50a), as each upkeep's copy copies it:
/// the spell's definition, card, X, and targets, its controller, and the
/// source the delayed trigger is keyed by (the spell's id on the stack).
#[derive(Clone, Debug)]
pub struct EpicSpell {
    pub key: ObjId,
    pub controller: PlayerId,
    pub def: CardRef,
    pub card: CardRef,
    pub x: Option<u32>,
    pub targets: SmallVec<[Target; 2]>,
}

/// "Players can't cast noncreature spells this turn." (`Effect::CastBan`):
/// `player` may cast no spell matching `spells` while it lasts; with
/// `starts`, only from the next turn `player` takes after that turn
/// number ("during that player's next turn").
#[derive(Clone, Debug)]
pub struct CastBanEffect {
    pub player: PlayerId,
    pub spells: crate::card::ObjFilter,
    pub duration: Duration,
    pub starts: Option<u32>,
}

/// Keywords a player has from a resolved spell or ability ("You gain
/// hexproof until your next turn", "you gain protection from the color of
/// your choice until end of turn"): shroud, hexproof, and protection from
/// a color apply to players (CR 702.18c, 702.11c, 702.16).
#[derive(Copy, Clone, Debug)]
pub struct PlayerGrant {
    pub player: PlayerId,
    pub keywords: crate::card::KeywordSet,
    /// "You gain protection from everything until your next turn" (The
    /// Stasis Coffin): a granted `AbilityDef::Protection`, judged on the
    /// source's characteristics (CR 702.16).
    pub protection: Option<crate::card::AbilityId>,
    /// "Until your next turn, you may cast sorcery spells as though they
    /// had flash." (Teferi, Time Raveler; CR 702.8): a granted
    /// `AbilityDef::CostChange` whose spell filter names the spells the
    /// player may cast as though they had flash.
    pub flash_for: Option<crate::card::AbilityId>,
    /// "You and permanents you control gain hexproof from blue and from
    /// black until end of turn." (Veil of Summer; CR 702.11d): a granted
    /// `AbilityDef::HexproofFrom`; spells and abilities an opponent
    /// controls from sources matching its filter can't target the player.
    pub hexproof_from: Option<crate::card::AbilityId>,
    pub duration: Duration,
}

/// An object's current characteristics (CR 109.3), derived from printed
/// values plus continuous effects.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct Characteristics {
    pub def: CardRef,
    pub colors: ColorSet,
    pub supertypes: SupertypeSet,
    pub types: TypeSet,
    pub subtypes: SubtypeSet,
    /// Stored narrow to keep `Characteristics` small (it is copied on every
    /// rules query); arithmetic saturates at the `i16` range.
    pub power: i16,
    pub toughness: i16,
    pub keywords: KeywordSet,
    pub abilities: AbilitySet,
    /// Its name (CR 201.2): its definition's, the copying card's for a
    /// copy whose exception keeps its own name (CR 707.9b), or one an
    /// effect gave it (`Modification::SetName`).
    pub name: crate::card::NameId,
}

/// `GameState::targets_of` for an object, from any handle on the pool (so
/// a resolving spell can read its definition while the state changes).
pub fn targets_in<'p>(pool: &'p CardPool, o: &GameObject) -> &'p [TargetSpec] {
    if let Some(a) = o.ability {
        let ab = pool.ability(a.ability);
        if let [crate::card::Effect::Modes(modes)] = ab.effects() {
            return modes
                .get(usize::from(o.cast.mode()))
                .map_or(&[], |m| &m.targets);
        }
        return ab.targets();
    }
    let def = pool.get(o.def);
    match def.modes() {
        Some(modes) => modes
            .get(usize::from(o.cast.mode()))
            .map_or(&[], |m| &m.targets),
        // CR 601.2c: targets only a kicked spell has (or one cast using
        // teamwork: "If this spell was cast using teamwork, instead ...";
        // or a bargained one: "If this spell was bargained, target ...").
        None if o.cast.kicked()
            || o.cast.teamwork()
            || (def.bargain && o.cast.bargained())
            || (def.behold_optional() && !o.cast.other_cost()) =>
        {
            def.kicked_cast_targets()
        }
        None => def.unkicked_cast_targets(),
    }
}

/// What the targets of `o`, on the stack, may be changed to, or a copy's
/// chosen anew from: `targets_in`, but for "You can't choose an untapped
/// creature as this spell's target as you cast it.", which is about the
/// cast alone (Enthralling Hold's ruling).
pub fn new_target_specs(pool: &CardPool, o: &GameObject) -> Vec<TargetSpec> {
    let def = pool.get(o.def);
    if o.ability.is_none() && def.cast_target_tapped {
        return def.enchant().into_iter().collect();
    }
    targets_in(pool, o).to_vec()
}

/// `GameState::effects_of` for an object, from any handle on the pool.
pub fn effects_in<'p>(pool: &'p CardPool, o: &GameObject) -> &'p [crate::card::Effect] {
    if let Some(a) = o.ability {
        let ab = pool.ability(a.ability);
        if let [crate::card::Effect::Modes(modes)] = ab.effects() {
            return modes
                .get(usize::from(o.cast.mode()))
                .map_or(&[], |m| &m.effects);
        }
        return ab.effects();
    }
    let def = pool.get(o.def);
    match def.modes() {
        Some(modes) => modes
            .get(usize::from(o.cast.mode()))
            .map_or(&[], |m| &m.effects),
        None => def.spell_ability().map_or(&[], |(_, e)| e),
    }
}

/// Power or toughness into the stored range (saturating).
#[inline]
pub fn pt16(x: i32) -> i16 {
    i16::try_from(x.clamp(i32::from(i16::MIN), i32::from(i16::MAX))).unwrap_or(0)
}

impl Characteristics {
    /// Power as a plain integer.
    #[inline]
    pub fn power(&self) -> i32 {
        i32::from(self.power)
    }

    /// Toughness as a plain integer.
    #[inline]
    pub fn toughness(&self) -> i32 {
        i32::from(self.toughness)
    }

    /// Whether it has first strike, double strike, vigilance or haste
    /// (Path of Mettle).
    pub fn is_keen(&self) -> bool {
        use crate::card::Keyword as K;
        [K::FirstStrike, K::DoubleStrike, K::Vigilance, K::Haste]
            .into_iter()
            .any(|k| self.has(k))
    }

    pub fn is_creature(&self) -> bool {
        self.types.contains(CardType::Creature)
    }

    pub fn is_land(&self) -> bool {
        self.types.contains(CardType::Land)
    }

    pub fn is_planeswalker(&self) -> bool {
        self.types.contains(CardType::Planeswalker)
    }

    pub fn is_battle(&self) -> bool {
        self.types.contains(CardType::Battle)
    }

    pub fn has(&self, k: Keyword) -> bool {
        self.keywords.contains(k)
    }

    /// Has every creature type: "~ is every creature type", or changeling
    /// (CR 702.73a) unless a later effect set its creature types (CR
    /// 613.7), which leaves it the keyword; not while it is neither a
    /// creature nor kindred (CR 205.1a, 205.3d; One with the Stars).
    pub fn every_creature_type(&self) -> bool {
        use crate::card::Subtype;
        (self.subtypes.contains(&Subtype::ALL_CREATURE_TYPES)
            || self.has(Keyword::Changeling) && !self.supertypes.creature_types_set())
            && self.types.can_have(Subtype::ALL_CREATURE_TYPES)
    }

    /// Shares a creature type with `other` (CR 205.3m); a changeling has
    /// every creature type (CR 702.73a).
    pub fn shares_creature_type(&self, other: &Characteristics) -> bool {
        let all = Characteristics::every_creature_type;
        let some = |c: &Characteristics| all(c) || c.subtypes.iter().any(|s| s.is_creature_type());
        if all(self) {
            return some(other);
        }
        if all(other) {
            return some(self);
        }
        self.subtypes
            .iter()
            .any(|s| s.is_creature_type() && other.subtypes.contains(s))
    }

    /// Has this subtype; a changeling has every creature type (CR 702.73a).
    /// One whose card type an earlier effect of layer 4 removed is listed
    /// until the layer is done, but it doesn't have it (CR 205.3d).
    pub fn has_subtype(&self, s: crate::card::Subtype) -> bool {
        (self.subtypes.contains(&s) && self.types.can_have(s))
            // Planar Nexus (CR 205.3i).
            || (s.is_nonbasic_land_type()
                && self
                    .subtypes
                    .contains(&crate::card::Subtype::ALL_NONBASIC_LAND_TYPES))
            || (s.is_creature_type() && self.every_creature_type())
    }

    /// Whether this object has protection from something with `source`'s
    /// colors (CR 702.16b–e). `opposing`: whether the source's controller is
    /// an opponent ("protection from creatures your opponents control").
    #[inline]
    pub fn protected_from(
        &self,
        source: &Characteristics,
        opposing: ProtectionOpposes,
        pool: &crate::card::CardPool,
        spell: bool,
        source_mana_value: impl FnOnce() -> u32,
    ) -> bool {
        self.keywords
            .intersects(crate::card::KeywordSet::PROTECTION)
            && ((spell
                && self.has(Keyword::ProtectionFromColoredSpells)
                && !source.colors.is_colorless())
                || (spell && self.has(Keyword::ProtectionFromSpellsAndCast))
                || crate::mana::Color::ALL.into_iter().any(|col| {
                    self.has(Keyword::protection_from(col)) && source.colors.contains(col)
                })
                || self.has(Keyword::ProtectionFromFilter)
                    && {
                        let mv = source_mana_value();
                        self.abilities.iter().any(|a| {
                        matches!(pool.ability(*a),
                        crate::card::AbilityDef::Protection(f) if f.status.counter.is_none()
                            // (`GameState::counter_protected`)
                            && f.matches_characteristics(source)
                            && f.who.is_none_or(|w| (w == crate::card::Who::Opponents) == opposing.judge(f))
                            // "protection from mana value 3 or greater"
                            // (Mistmeadow Skulk): the source's, with X as
                            // chosen for a spell on the stack (CR 202.3e),
                            // and a back face's or melded permanent's from
                            // its front (CR 202.3b, c). "each mana
                            // value other than the chosen number" (Haktos
                            // the Unscarred): below it or (`or`) above it.
                            && {
                                let ok = |g: &crate::card::ObjFilter| {
                                    g.mana_value
                                        .is_none_or(|(cmp, n)| cmp.holds(mv, u32::from(n)))
                                };
                                ok(f) || f.or.as_deref().is_some_and(|g| g.mana_value.is_some() && ok(g))
                            })
                        })
                    })
    }

    /// CR 205.1a, 205.3d: drop the subtypes of card types it no longer
    /// has (creature types without Creature or Kindred, land types without
    /// Land, an Equipment's type without Artifact, ...).
    pub fn retain_typed_subtypes(&mut self) {
        let types = self.types;
        self.subtypes.retain(|s| types.can_have(*s));
    }

    /// No keyword or other abilities (Muraganda Petroglyphs). "Doesn't
    /// untap during its controller's untap step" given by an Aura
    /// (Dehydration) is the Aura's effect, not an ability of the creature;
    /// no creature prints it as its only ability, so it is never one here.
    /// Nor is any other rule an effect makes about it, "target creature
    /// can't be blocked this turn" (the Petroglyphs' ruling). A printed
    /// ability only casting the card or another zone uses counts: "As an
    /// additional cost to cast this spell, ..." (CR 113.2b), dredge.
    pub fn has_no_abilities(&self) -> bool {
        (!self.abilities.unlisted() || self.supertypes.printed_lost())
            && (self.supertypes.rules_only() || self.lists_no_abilities())
            // CR 305.6: a basic land type's mana ability is one.
            && self.land_mana().next().is_none()
    }

    fn lists_no_abilities(&self) -> bool {
        self.keywords
            .difference(crate::card::KeywordSet::of([Keyword::DoesntUntap]))
            .is_empty()
            && self.abilities.is_empty()
    }

    /// The colors of mana its basic land types let it tap for (CR 305.6),
    /// one for each such type, unless it has lost all abilities.
    pub fn land_mana(&self) -> impl Iterator<Item = crate::mana::Color> + '_ {
        let has = self.is_land() && !self.supertypes.land_mana_lost();
        self.subtypes
            .iter()
            .filter(move |_| has)
            .filter_map(|s| s.basic_color())
    }

    /// No keyword or other ability besides a basic land type's mana
    /// ability, which is never listed (CR 305.6).
    pub fn has_no_listed_abilities(&self) -> bool {
        self.keywords.is_empty() && self.abilities.is_empty()
    }
}

/// Derived characteristics for one `GameState::version`.
#[derive(Clone)]
pub enum Derived {
    /// Nothing modifies anything: every object has its printed characteristics.
    Printed,
    /// Characteristics of battlefield objects; others are printed.
    Battlefield(CharMap),
}

/// Characteristics by object, indexed by the object's arena slot: a
/// lookup is two array reads and a key compare. It replaced an `IdMap`
/// whose probe was most of a cached `characteristics` call.
#[derive(Clone)]
pub struct CharMap {
    /// Per arena slot: 1 + the position in `entries` of that slot's
    /// object, or 0.
    slots: Vec<u32>,
    /// The objects and their characteristics, pairwise: the pass's own
    /// vectors, kept as they are rather than zipped into a new one.
    ids: Vec<ObjId>,
    chars: Vec<Characteristics>,
}

impl CharMap {
    #[inline]
    fn slot(id: ObjId) -> usize {
        use slotmap::Key;
        // The low half of the key is the arena index; the high half its
        // version, which `entries` checks.
        (id.data().as_ffi() & 0xffff_ffff) as usize
    }

    /// The map of `ids` to `chars`, pairwise; a repeated id keeps its last.
    pub fn new(ids: Vec<ObjId>, chars: Vec<Characteristics>) -> CharMap {
        let len = ids.iter().map(|id| Self::slot(*id) + 1).max().unwrap_or(0);
        let mut slots = vec![0u32; len];
        debug_assert_eq!(ids.len(), chars.len());
        for (i, id) in ids.iter().enumerate() {
            slots[Self::slot(*id)] = u32::try_from(i + 1).expect("fewer objects than u32::MAX");
        }
        CharMap { slots, ids, chars }
    }

    #[inline]
    pub fn get(&self, id: &ObjId) -> Option<&Characteristics> {
        let i = (*self.slots.get(Self::slot(*id))? as usize).wrapping_sub(1);
        match self.ids.get(i) {
            Some(k) if k == id => self.chars.get(i),
            _ => None,
        }
    }

    /// Takes `id`'s characteristics out: a later `get` or `remove` of it
    /// finds nothing.
    pub fn remove(&mut self, id: &ObjId) -> Option<Characteristics> {
        let c = *self.get(id)?;
        self.slots[Self::slot(*id)] = 0;
        Some(c)
    }
}

impl std::ops::Index<&ObjId> for CharMap {
    type Output = Characteristics;
    fn index(&self, id: &ObjId) -> &Characteristics {
        self.get(id).expect("an object the pass derived")
    }
}

/// Off-battlefield power and toughness: the `GameState::version` each was
/// worked out at, the card, its power, its toughness.
type CdaCache = SmallVec<[(u64, ObjId, i16, i16); 2]>;

/// Cache of derived characteristics, valid for one `GameState::cversion`.
/// A cloned state keeps it (the copy has the same `cversion`): a state
/// restored from a mid-event snapshot then needs no layer pass, which
/// costs far more than copying the map.
#[derive(Default, Clone)]
pub struct DerivedCache(
    pub(crate) RefCell<Option<(u64, Derived)>>,
    /// Cache hits, for sampling the debug consistency check.
    #[cfg_attr(not(debug_assertions), allow(dead_code))]
    pub(crate) std::cell::Cell<u32>,
    /// The library tops the cache was derived with (`GameState::top_key`),
    /// read only while a static ability looks at them
    /// (`GameState::top_static_sources`).
    pub(crate) std::cell::Cell<u64>,
    /// Whether a cost changer in play grants flash (`flash_granted`), for
    /// `cversion` + 1 (0: not worked out).
    pub(crate) std::cell::Cell<(u64, bool)>,
    /// The player-level static sources (`GameState::player_static_ids`),
    /// for `cversion` + 1 (0: not worked out).
    pub(crate) RefCell<(u64, SmallVec<[ObjId; 4]>)>,
    /// The power and toughness a characteristic-defining ability gives
    /// cards off the battlefield (`GameState::cda_off_battlefield`), each
    /// for the `GameState::version` it was worked out at.
    pub(crate) RefCell<CdaCache>,
    /// Cache verification's notes (`verify`); unused while it is off.
    pub(crate) std::cell::Cell<verify::VerifyMark>,
    /// Whether the pass that filled the cache read only the board
    /// (`layers::compute_battlefield_noting`): `GameState::off_board_bump`
    /// then leaves it be.
    pub(crate) std::cell::Cell<bool>,
    /// The permanents trigger detection looks at
    /// (`GameState::watching_permanents`), and whether the list is current.
    pub(crate) RefCell<(bool, Vec<ObjId>)>,
    /// The kinds of player-level statics in play
    /// (`GameState::static_in_play`), for `cversion` + 1 (0: not worked
    /// out).
    pub(crate) std::cell::Cell<(u64, StaticKinds)>,
);

/// A current borrow of the characteristics cache
/// (`GameState::battlefield_chars`).
pub struct BattlefieldChars<'a> {
    pool: &'a CardPool,
    cache: std::cell::Ref<'a, Option<(u64, Derived)>>,
}

impl BattlefieldChars<'_> {
    /// The characteristics of the battlefield object `id` (`o`), as
    /// `GameState::characteristics` gives them.
    #[inline]
    pub fn get(&self, id: ObjId, o: &GameObject) -> Option<&Characteristics> {
        debug_assert_eq!(o.zone, Zone::Battlefield);
        match self.cache.as_ref() {
            Some((_, Derived::Printed)) => self.pool.get(o.def).printed.as_ref(),
            Some((_, Derived::Battlefield(map))) => map.get(&id),
            None => None,
        }
    }
}

impl std::fmt::Debug for DerivedCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DerivedCache")
    }
}

/// A zone change made by a resolving spell or ability, or by paying its
/// costs: the object's id before (its last known information, CR 608.2h)
/// and after.
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
#[allow(clippy::struct_excessive_bools)] // independent records
pub struct Moved {
    pub old: ObjId,
    pub new: ObjId,
    pub from: Zone,
    pub to: Zone,
    pub owner: PlayerId,
    /// It left the battlefield by being sacrificed (CR 701.21) or
    /// destroyed (CR 701.7), rather than by another effect of the same
    /// resolution ("destroy target creature. If the sacrificed permanent
    /// was a Vehicle": the destroyed creature was not sacrificed).
    pub sacrificed: bool,
    pub destroyed: bool,
    /// It was milled (CR 701.17a), wherever a replacement effect sent it.
    pub milled: bool,
    /// It was drawn (CR 121.1), not found, returned or put into the hand.
    pub drawn: bool,
    /// An instruction returned it from the battlefield to a hand, wherever
    /// a replacement effect sent it.
    pub returned: bool,
    /// It was modified (CR 700.9) as it was sacrificed: "If the modified
    /// creature was sacrificed" (Lethal Throwdown). Its Equipment and
    /// Auras come off before the spell resolves, so it is noted then.
    pub modified: bool,
}

/// "Return target creature card ... to the battlefield. It's a Skeleton in
/// addition to its other types and has no abilities.": the continuous
/// effects that apply to a card as it enters (CR 611.2e), each one's parts.
#[derive(Clone, Debug)]
pub struct EntersAs {
    pub source: ObjId,
    pub controller: PlayerId,
    pub effects: Vec<SmallVec<[crate::card::Modification; 2]>>,
    /// A card has been given them.
    pub used: bool,
}

/// What a resolution did "this way" (CR 608.2c).
/// The results of damage dealt at once (CR 120.3), worked out together once
/// all of it has been dealt (CR 120.4c): what one source's damage does
/// doesn't show as the next source's is judged.
#[derive(Clone, Debug, Default)]
pub struct DamageResults {
    /// The life each player loses (CR 120.3a).
    pub losses: Vec<(PlayerId, u32)>,
    /// The poison counters each player is given, and by whom (CR 120.3b,
    /// 120.3g).
    pub poison: Vec<(PlayerId, Option<PlayerId>, u32)>,
    /// The loyalty and defense counters removed (CR 120.3c, 120.3h).
    pub removed: Vec<(ObjId, crate::card::CounterKind, u32)>,
    /// The damage dealt to each permanent, for the excess (CR 120.10).
    pub dealt: Vec<DamageDealt>,
}

/// The damage dealt at once to one permanent (`DamageResults::dealt`).
#[derive(Copy, Clone, Debug)]
pub struct DamageDealt {
    pub to: ObjId,
    /// Its controller as it was dealt the damage.
    pub controller: PlayerId,
    /// The damage that would have been lethal before any of it was dealt,
    /// for a creature.
    pub lethal: Option<u32>,
    /// The loyalty of a planeswalker or the defense of a battle, the lesser
    /// if it is both, before any of it was dealt.
    pub counters: Option<u32>,
    pub total: u32,
    /// Some of it came from a source with deathtouch (CR 702.2c).
    pub deathtouch: bool,
    /// All of it is combat damage.
    pub combat: bool,
}

impl DamageDealt {
    /// The least damage that would have been lethal, or taken every loyalty
    /// or defense counter: for several of the types, the lesser, so the
    /// excess is the greatest (CR 120.10).
    #[must_use]
    pub fn enough(&self) -> u32 {
        let lethal = self
            .lethal
            .map(|n| if self.deathtouch { n.min(1) } else { n });
        lethal
            .into_iter()
            .chain(self.counters)
            .min()
            .unwrap_or(u32::MAX)
    }

    /// The excess damage dealt (CR 120.10).
    #[must_use]
    pub fn excess(&self) -> u32 {
        self.total.saturating_sub(self.enough())
    }
}

/// One change of a life total among the results of damage dealt at once
/// (`GameState::life_results`).
#[derive(Copy, Clone, Debug)]
pub struct LifeResult {
    pub player: PlayerId,
    pub delta: i32,
    /// Life lost to damage, which a life floor caps (Worship).
    pub floor: bool,
    /// The lifelink source it is gained from (`GameState::life_source`).
    pub source: Option<ObjId>,
}

#[derive(Clone, Debug, Default)]
#[allow(clippy::struct_excessive_bools)] // independent records
pub struct ThisWayLog {
    /// The resolving spell's or ability's controller ("Spells and
    /// abilities your opponents control can't cause you to sacrifice
    /// permanents.").
    pub controller: Option<PlayerId>,
    /// The resolving spell or ability ("Whenever a white instant or
    /// sorcery spell causes you to gain life"); `None` while costs are
    /// paid.
    pub resolving: Option<ObjId>,
    /// The mana spent to activate the resolving ability, when its
    /// activation recorded it (`StaticCondition::ActivationSpent`).
    pub activation_spent: Option<SpentMana>,
    /// Cards this resolution puts onto the battlefield as something else
    /// ("those permanents are 4/4 creatures", CR 614.12): the effects on
    /// them follow them there, and end with the resolution if they don't
    /// go.
    pub entering_as: Vec<ObjId>,
    /// While an instruction puts cards onto the battlefield: what the
    /// instructions after it say they are.
    pub enters_as: Option<Box<EntersAs>>,
    pub moved: Vec<Moved>,
    /// How many of `moved`, first, the stack object's costs paid (seeded
    /// by `begin_this_way`) rather than its resolution.
    pub paid: usize,
    /// Life players lost.
    pub life_lost: u32,
    /// Damage dealt (CR 120.3), and of it the excess (CR 120.4a).
    pub damage: u32,
    pub excess: u32,
    /// "The damage can't be prevented" (CR 615.12): this resolution's
    /// damage.
    pub unpreventable: bool,
    /// "Excess damage is dealt to that creature's controller instead."
    pub excess_to_controller: bool,
    /// The permanents dealt damage, in order ("a creature dealt damage
    /// this way").
    pub damaged: Vec<ObjId>,
    /// The players dealt damage ("If a player is dealt damage this way").
    pub damaged_players: Vec<PlayerId>,
    /// The cards the resolution revealed (`Effect::RevealCard`,
    /// `Effect::RevealTop`): "If an instant or sorcery card is revealed
    /// this way" (Delver of Secrets) isn't met by a card another effect
    /// revealed.
    pub revealed: Vec<ObjId>,
    /// The resolution searched its controller's library ("If you search
    /// your library this way", CR 701.19).
    pub searched: bool,
    /// The card the resolution's search exiled face up ("Search your
    /// library for a card, exile it, ... Any opponent may have you put
    /// that card into your hand.", Distant Memories).
    pub searched_exile: Option<ObjId>,
    /// The permanents dealt excess damage (CR 120.4a), for "When excess
    /// damage is dealt to the creature an opponent controls this way".
    pub excess_to: Vec<ObjId>,
    /// The excess each of `excess_to` was dealt, by index ("add that
    /// much {R}" after "If the creature the opponent controls is dealt
    /// excess damage this way").
    pub excess_each: Vec<u32>,
    /// The objects the most recent group recipient denoted ("Untap
    /// them", `Recipient::ThoseObjects`).
    pub group: Vec<ObjId>,
    /// The objects of the batch the resolving "one or more ..." ability
    /// triggered on (`GameState::stack_batches`, `Recipient::BatchKept`).
    pub batch: Vec<ObjId>,
    /// The Aura or Equipment that granted the resolving ability, for
    /// `Recipient::Granter` (`GameState::granters`).
    pub granter: Option<ObjId>,
    /// Whether the granter was unattached from a Ninja for the ability's
    /// cost (`GrantedBy::from_ninja`).
    pub unattached_from_ninja: bool,
    /// The player a per-player effect is acting on as it happens for
    /// each of its players, for counts of "they"/"their"
    /// (`ThatPlayer::Acting`, `CountExpr::Their`).
    pub acting: Option<PlayerId>,
    /// "Each player ... draws that many cards" (Incendiary Command): the
    /// acting player's own discards are "that many" (`CountExpr::ThisWay`).
    pub each_draws: bool,
    /// The players the most recent per-player act (a discard, a counted
    /// sacrifice, "may ... or ...") asked, for "for each opponent who
    /// didn't discard ...".
    pub asked: Vec<PlayerId>,
    /// The permanents the resolution put counters on ("each creature that
    /// had a +1/+1 counter put on it this way", Fangs of Kalonia).
    pub countered_objs: Vec<ObjId>,
    /// Of those, the players who didn't or couldn't do it ("each opponent
    /// who didn't", "each opponent who can't"; `Recipient::Declined`).
    pub declined: Vec<PlayerId>,
    /// The permanents the last choice of the resolution chose, with the
    /// player each was chosen for (`Effect::ChooseFor`,
    /// `Effect::PlayerChooses`; "creatures chosen this way", "the chosen
    /// creature they control").
    pub chosen: Vec<(PlayerId, ObjId)>,
    /// Those it could have chosen and didn't ("the rest",
    /// `Recipient::Rest`).
    pub unchosen: Vec<ObjId>,
    /// The mana value of the card a discover of this resolution found
    /// (CR 701.57a), for "the discovered card's mana value"
    /// (`CountExpr::DiscoveredMv`).
    pub discovered: Option<u32>,
    /// The spells and abilities the resolution countered (CR 701.5),
    /// for "each spell and ability countered this way"
    /// (`CountExpr::CounteredThisWay`).
    pub countered: u32,
    /// The sources of the abilities among them (CR 113.7), for "If an
    /// ability of an artifact ... is countered this way, that permanent
    /// ..." (`Recipient::CounteredSources`).
    pub countered_sources: Vec<ObjId>,
    /// The spells and abilities it would have countered that can't be, for
    /// "the spell countered this way" (Psychic Rebuttal).
    pub uncountered: Vec<ObjId>,
    /// The Auras and Equipment the resolution attached, each with what it
    /// became attached to (CR 701.3; `ThisWay::Attached`).
    pub attached: Vec<(ObjId, ObjId)>,
    /// "repeat this process" was reached this pass, and whether it was
    /// "repeat this process once" (`Effect::RepeatProcessAgain`).
    pub repeat_asked: Option<bool>,
    /// The permanents the resolution gained control of, each with its
    /// controller before (`Effect::GainControl`): "Gain control of target
    /// nonland permanent an opponent controls. That opponent draws three
    /// cards." (Rules of Acquisition; `Recipient::ControllerOf`).
    pub control_was: Vec<(ObjId, PlayerId)>,
}

/// A spell cast this turn (`GameState::cast_this_turn`): who cast it, its
/// card (the face cast), and its id on the stack.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct CastRecord {
    pub caster: PlayerId,
    pub def: crate::card::CardRef,
    pub spell: ObjId,
    /// Cast with its kicker or multikicker paid (CR 702.33d; not a
    /// promised gift): "the first kicked spell you cast each turn".
    pub kicked: bool,
}

/// A spell cast this turn as the readers of spells cast this turn judge it
/// (`GameState::casts_this_turn`): its characteristics and mana value as
/// it last existed on the stack.
#[derive(Copy, Clone, Debug)]
pub struct CastSeen {
    pub caster: PlayerId,
    pub def: crate::card::CardRef,
    pub chars: Characteristics,
    pub mana_value: u32,
}

/// Marks a `GameObject::except` that is a place in
/// `GameState::except_pairs`, not a definition.
const EXCEPT_PAIR: u32 = 1 << 31;

/// Whether a source's controller is an opponent, for an object's protection
/// abilities that name opponents.
#[derive(Copy, Clone, Debug)]
pub struct ProtectionOpposes {
    /// "from creatures your opponents control", a quality of the source: an
    /// opponent of the object's controller now (Crypsis's ruling).
    pub now: bool,
    /// "from each of your opponents", the players themselves: given by a
    /// resolved spell or ability, they are fixed as it resolves (Cliffside
    /// Rescuer's ruling).
    pub players: bool,
}

impl ProtectionOpposes {
    /// The same for either wording.
    pub fn all(opposes: bool) -> Self {
        ProtectionOpposes {
            now: opposes,
            players: opposes,
        }
    }

    /// The one for the protection from `f`.
    fn judge(self, f: &crate::card::ObjFilter) -> bool {
        if f.names_players() {
            self.players
        } else {
            self.now
        }
    }
}

/// A copy effect that ends (`GameState::temp_copies`).
/// A resolved "<permanents> target player controls don't untap during
/// their next untap step" (`GameState::untap_locks`): the group and what
/// its filter is read against.
#[derive(Clone, Debug)]
pub struct UntapLock {
    pub player: PlayerId,
    pub group: u16,
    pub source: ObjId,
    pub controller: PlayerId,
    pub targets: Vec<Target>,
}

/// The copiable values an object has by its definition, its copy
/// exceptions and an X/X token's X (`GameObject::def`, `except`, `sized`).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Copiable {
    pub def: crate::card::CardRef,
    pub except: Option<crate::card::CardRef>,
    pub sized: TokenSize,
}

/// The status of a permanent, and which face of its card is up, where its
/// definition doesn't say (`GameState::face_statuses`): most permanents
/// have no entry.
#[derive(Copy, Clone, Debug)]
#[allow(clippy::struct_excessive_bools)] // independent facts
pub struct FaceStatus {
    pub obj: ObjId,
    /// Flipped, for good (CR 710.4), whatever it is a copy of (CR 110.5c).
    pub flipped: bool,
    /// A double-faced permanent that is a copy of something else: its
    /// definition is the copied one, and `back_up` says which of its own
    /// faces is up (CR 712.9's example).
    pub copy: bool,
    pub back_up: bool,
    /// A token copy of a permanent that wasn't double-faced, though what
    /// it copied is a double-faced card (CR 707.8a): it can't transform.
    pub single: bool,
    /// When it last transformed (CR 701.27f); 0 if it hasn't.
    pub turned_over: Timestamp,
    /// Face down: what it is face up, if not simply its card (CR 708.10).
    pub under: Option<Copiable>,
}

#[derive(Copy, Clone, Debug)]
pub struct TempCopy {
    pub obj: ObjId,
    pub def: crate::card::CardRef,
    pub except: Option<crate::card::CardRef>,
    /// Its `GameObject::sized` before the copy.
    pub sized: TokenSize,
    /// Its `GameObject::chosen` before the copy, which has no choice made
    /// for the abilities it copied (CR 607.2d).
    pub chosen: Chosen,
    /// What the copy made it: a later copy effect isn't undone.
    pub copied: crate::card::CardRef,
    /// A double-faced permanent that wasn't a copy before: it goes back to
    /// the face of its own card that is up by then (CR 712.9's example).
    pub own: bool,
    /// `None`: at the cleanup step; `Some(p)`: as `p`'s next turn begins.
    pub next_turn_of: Option<crate::ids::PlayerId>,
    /// "until this Aura leaves the battlefield" (`(source, false)`), "for
    /// as long as this Equipment remains attached to it" (`(source,
    /// true)`): ends once the source has left (or is no longer attached to
    /// the copy; `GameState::settle_linked_copies`), not with the turn (CR
    /// 611.2b).
    pub linked: Option<(ObjId, bool)>,
    /// "until the next end step": ends as the next end step begins.
    pub end_step: bool,
}

/// Something noted about a permanent as it entered
/// (`GameState::enter_notes`).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum EnterNote {
    /// It devoured this permanent (its old id, for last-known
    /// information; CR 702.82c).
    Devoured(ObjId),
    /// Its tribute was paid (CR 702.104b).
    TributePaid,
    /// It enters under this player's control, settled before it became a
    /// copy (CR 616.1b): Gather Specimens and a Clone that copies an
    /// uncrewed Vehicle. Used up as it enters, as is the next.
    Under(PlayerId),
    /// A permanent spell that enters tapped as the copy it became (a Clone
    /// of a Vesuva).
    Tapped,
}

/// A merged permanent (CR 730.2) or a copy of one (`GameState::merged`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Merged {
    /// The permanent: the object the mutating spells merged with (CR
    /// 730.2c: it stays the same object). Its own card is the topmost
    /// component (`GameObject::card`).
    pub perm: ObjId,
    /// The components under the top one, top first: objects held out of
    /// every zone (`Zone::PhasedOut` with no `phased_out` entry) that go
    /// where the permanent goes as it leaves the battlefield (CR 730.3).
    /// Empty for a copy of a merged permanent.
    pub cards: SmallVec<[ObjId; 3]>,
    /// The definitions whose abilities the permanent has besides its own
    /// (CR 702.140e), as copiable values (CR 730.2a, 707.2): those of
    /// `cards`, or of what a copy copied.
    pub defs: SmallVec<[CardRef; 3]>,
    /// The copy exceptions of each of `defs` (`GameObject::except`): what
    /// they give is among its abilities (CR 707.9a).
    pub excepts: SmallVec<[Option<CardRef>; 3]>,
    /// Those of `top` and then of `defs`: all the permanent's own
    /// (`GameState::own_abilities`).
    pub abilities: crate::card::AbilitySet,
    /// The definition these abilities go with: while a later copy effect
    /// gives the permanent another one, they don't apply (CR 707.2).
    pub top: CardRef,
    /// "the number of times this creature has mutated" (0 for a copy).
    pub mutations: u8,
    /// The flags of `defs`, part of the permanent's (`flags_of`).
    pub flags: crate::card::DefFlags,
    /// What a copy of a merged permanent copied from under its top card,
    /// with the exceptions: among `defs` and `excepts` whatever it merges
    /// with later (CR 707.2).
    pub copied: SmallVec<[(CardRef, Option<CardRef>); 1]>,
    /// Those of `cards` that were there as a copy effect gave the permanent
    /// other values: their abilities aren't among `defs` while it does (CR
    /// 613.2a).
    pub masked: SmallVec<[ObjId; 1]>,
}

/// What one or two cards each set up for the rest of the turn, kept apart
/// so that a game without them carries one empty pointer.
#[derive(Clone, Default, Debug)]
pub struct TurnRare {
    /// "The next time target creature adapts this turn, it adapts as though
    /// it had no +1/+1 counters on it." (Biomancer's Familiar; CR 701.46).
    pub readapts: Vec<ObjId>,
    /// "... and you can't get additional poison counters this turn"
    /// (Melira, the Living Cure).
    pub poisoned: Vec<PlayerId>,
    /// "Each token that would be created under an opponent's control this
    /// turn is created under your control instead." (Crafty Cutpurse): one
    /// entry for each such effect, its controller.
    pub token_takers: Vec<PlayerId>,
    /// "The next time you cast an instant or sorcery spell from your hand
    /// this turn, put that card into your hand instead ..." (Soulfire Grand
    /// Master): the players whose next such spell it is.
    pub next_returns: Vec<PlayerId>,
    /// The spells those became, which go to the hand as they resolve.
    pub returning: Vec<ObjId>,
    /// What an Aura token being created is attached to (Arna Kennerüd; CR
    /// 303.4f), set only while it is.
    pub token_host: Option<ObjId>,
    /// "Whenever a permanent entering causes a triggered ability to
    /// trigger" (Strict Proctor): each with the timestamp of the ability
    /// it is about, until the abilities with other trigger conditions are
    /// on the stack (CR 603.3b).
    pub about_triggers: Vec<(Timestamp, PendingTrigger)>,
    /// Creature spells that have gained riot (Domri, Chaos Bringer), one
    /// entry for each instance, with when they did (CR 702.136b).
    pub riots: Vec<(ObjId, Timestamp)>,
}

/// Lists one card each fills, apart from `GameState` so that copying a game
/// without them copies one empty pointer. Unlike `TurnRare`'s they don't all
/// end as a turn begins.
#[derive(Clone, Default, Debug)]
pub struct OneOffLists {
    /// "Until end of turn, ... you may look at the top card of their library
    /// any time, you may play the top card of their library" (Xanathar,
    /// Guild Kingpin): the player who may and whose library.
    pub shared_tops: Vec<(PlayerId, PlayerId)>,
    /// "This turn, that player can't ... activate abilities and plays with
    /// their hand revealed. You may play lands and cast spells from that
    /// player's hand this turn." (Sen Triplets): the player who may and
    /// whose hand.
    pub shared_hands: Vec<(PlayerId, PlayerId)>,
    /// (player, permanent) pairs, as `GameState::giant_damage`: a Spider
    /// that player controlled dealt damage to the permanent this turn, kept
    /// only with `CardPool::HISTORY_SPIDER_DAMAGE` (Shelob, Child of
    /// Ungoliant).
    pub spider_damage: Vec<(PlayerId, ObjId)>,
    /// The copiable values an Aura locked in as it entered, which what it
    /// enchants has while it does (`ChoiceKind::CreatureToCopy`).
    pub locked_copies: Vec<(ObjId, Copiable, Chosen)>,
}

/// A card a permanent exiled (`GameState::linked_exiles`).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // each is one printed wording
pub struct LinkedExile {
    /// The permanent whose ability exiled it, as the object it was on the
    /// battlefield (its leaves-the-battlefield trigger has the same id).
    pub source: ObjId,
    /// The card in exile.
    pub card: ObjId,
    /// Exiled "until" the source leaves the battlefield (CR 610.3).
    pub until: bool,
    /// Exiled from a hand "until": it returns there (CR 610.3), not to
    /// the battlefield.
    pub to_hand: bool,
    /// Exiled from a graveyard "until": it returns there (Idol of
    /// Endurance).
    pub to_graveyard: bool,
    /// The card last chosen by the source's "Choose a creature card
    /// exiled with Koh" (`Effect::ChooseLinked`), whose abilities "the
    /// last chosen card" names (`CountExpr::LastChosen`).
    pub chosen: bool,
    /// The turn it was exiled with the source ("cards exiled with Maralen
    /// this turn", `PlayExiledMore::this_turn`).
    pub turn: u32,
    /// "When an exiled card enters under your control this way, put two
    /// +1/+1 counters on it." (Lagrella, the Magpie;
    /// `Effect::OnExiledReturn`): the delayed ability, its controller
    /// and the source's definition, triggering as the card returns
    /// under that player's control.
    pub on_return: Option<(AbilityId, PlayerId, CardRef)>,
    /// Exiled until this other permanent leaves the battlefield ("until
    /// target enchantment you control leaves the battlefield", Calix,
    /// Destiny's Hand; CR 610.3): it returns as that one leaves, and is
    /// exiled with `source`, not with it (CR 607.2a).
    pub host: Option<ObjId>,
    /// Exiled by an ability the permanent no longer has, a copy effect
    /// having begun or ended since: no ability it has now is linked to
    /// that one (CR 607.5), so `source` names nothing. The permanent, and
    /// its definition then if the end of a copy effect can bring the
    /// ability back (`GameState::shelve_links`).
    pub shelved: Option<(ObjId, Option<CardRef>)>,
    /// Exiled by an ability the permanent `shelved` names had from another
    /// card, the definition there (`GameState::lent`): only that card's
    /// abilities are linked to it (CR 607.5), none of the permanent's own.
    pub lent: bool,
}

impl LinkedExile {
    /// Whether the card was exiled with `source` for an ability of its own,
    /// or for one it has from the card `lent` (`GameState::lent`).
    pub fn is_of(&self, source: ObjId, lent: Option<CardRef>) -> bool {
        match lent {
            None => self.source == source,
            Some(_) => self.lent && self.shelved == Some((source, lent)),
        }
    }
}

impl Moved {
    /// A further card of a merged or melded permanent, held apart until the
    /// permanent left the battlefield: that was one permanent (CR 730.3,
    /// 712.21), counted by its own entry.
    pub fn component(&self) -> bool {
        self.from == Zone::PhasedOut
    }

    /// Whether this zone change was `verb` ("exiled", "discarded").
    pub fn is(&self, verb: crate::card::ThisWay) -> bool {
        use crate::card::ThisWay;
        match verb {
            // A permanent sacrificed or destroyed that a replacement
            // effect sent to exile (Rest in Peace) was sacrificed or
            // destroyed, not exiled this way (Living End); one returned to
            // a hand (unearth) likewise.
            ThisWay::Exiled => {
                self.to == Zone::Exile
                    && self.from != Zone::Exile
                    && !self.sacrificed
                    && !self.destroyed
                    && !self.milled
                    && !self.returned
            }
            ThisWay::Sacrificed => self.sacrificed,
            ThisWay::Destroyed => self.destroyed,
            ThisWay::Discarded => self.from == Zone::Hand && self.to != Zone::Hand,
            // CR 701.17c: a milled card is found in the public zone it went
            // to (exile, under Rest in Peace).
            ThisWay::Milled => {
                self.from == Zone::Library
                    && (self.to == Zone::Graveyard || self.milled && self.to == Zone::Exile)
            }
            ThisWay::PutInHand => self.to == Zone::Hand && self.from != Zone::Hand,
            ThisWay::Returned => self.returned || self.is(ThisWay::PutInHand),
            ThisWay::Tapped => self.from == Zone::Battlefield && self.to == Zone::Battlefield,
            ThisWay::Shuffled => self.to == Zone::Library && self.from != Zone::Library,
            // Not a zone change: a card revealed from a hand to pay a
            // cost ("the revealed card's mana value"); a count reads the
            // resolution's revealed cards (`CountExpr::ThisWay`).
            // A permanent chosen to pay a behold cost ("the creature you
            // chose or the card you revealed") is noted Stack to Stack.
            ThisWay::Revealed => {
                self.from == self.to && matches!(self.from, Zone::Hand | Zone::Stack)
            }
            ThisWay::PutInGraveyard => self.to == Zone::Graveyard && self.from != Zone::Graveyard,
            ThisWay::PutOntoBattlefield => {
                self.to == Zone::Battlefield && self.from != Zone::Battlefield
            }
            // Not zone changes (`ThisWayLog::damaged`, `damaged_players`,
            // `searched`).
            ThisWay::Damaged
            | ThisWay::DamagedPlayer
            | ThisWay::Searched
            | ThisWay::ExcessDamaged
            | ThisWay::Countered
            | ThisWay::Attached => false,
            ThisWay::Drawn => self.drawn,
            // Not a zone change: kept on top by a scry or surveil.
            ThisWay::PutOnTop => self.from == Zone::Library && self.to == Zone::Library,
        }
    }
}

/// Whether a replacement effect is of a kind that asks nothing as it
/// applies: it prevents, multiplies or adds to the event, or moves it
/// elsewhere, with no "you may" and no effects of its own but taking
/// counters of one kind off itself (Phantom Tiger). (Two that meet
/// on one event still ask their order, CR 616.1.) For
/// `GameState::asking_replacement_in_play`; a kind not listed is taken to
/// ask.
fn plain_replacement(r: &crate::card::ReplacementAbility) -> bool {
    use crate::card::Replacement;
    !r.may
        && r.then.iter().all(|e| {
            matches!(e, crate::card::Effect::RemoveCounters { kind, to: crate::card::Recipient::Source, .. }
                if *kind != CounterKind::Any)
        })
        // The order of several cards on the bottom (Wheel of Sun and Moon).
        && !matches!(
            r.replaces,
            crate::card::Replaces::ToGraveyard {
                enchanted: true,
                ..
            }
        )
        && matches!(
            r.replacement,
            Replacement::Prevent
                | Replacement::PreventNext(_)
                | Replacement::PreventNextTime
                | Replacement::PreventHalfUp
                | Replacement::PreventHalfDownNextTime
                | Replacement::PreventAllBut(_)
                | Replacement::HealFirst
                | Replacement::Regenerate
                | Replacement::Double
                | Replacement::Triple
                | Replacement::TripleToThat
                | Replacement::HalfDown
                | Replacement::PlusOne
                | Replacement::MinusOne
                | Replacement::PlusN { .. }
                | Replacement::RaiseTo(_)
                | Replacement::PlusCount(_)
                | Replacement::LoseInstead
                | Replacement::Instead(_)
                | Replacement::SkipDraw
                | Replacement::DrawTwo
                | Replacement::WinGame
                | Replacement::EnterTapped
        )
}

/// An `Effect::ExileOnResolve` waiting for its spell to resolve.
#[derive(Copy, Clone, Debug)]
pub struct ExileThenOnResolve {
    pub spell: ObjId,
    pub source: ObjId,
    pub controller: PlayerId,
    pub then: crate::card::AbilityId,
}

/// `GameState::convoking`.
#[derive(Clone, Debug, Default)]
pub struct Convoking {
    /// Each creature that may be tapped for it, with the mana it pays.
    pub by: Vec<(ObjId, crate::mana::Mana)>,
    pub tapped: SmallVec<[ObjId; 4]>,
}

/// An Aura or Equipment (or other permanent) attached to a permanent, as it
/// was when that permanent left the battlefield (`LastKnown::attached`):
/// since then it may have left too, or stopped being what it was (a
/// bestowed Aura is a creature again, CR 702.103f).
#[derive(Clone, Debug)]
pub struct AttachedWas {
    pub id: ObjId,
    pub controller: PlayerId,
    pub characteristics: Characteristics,
}

impl AttachedWas {
    pub fn is_aura(&self) -> bool {
        self.characteristics.has_subtype(crate::card::Subtype::AURA)
    }

    pub fn is_equipment(&self) -> bool {
        self.characteristics
            .has_subtype(crate::card::Subtype::EQUIPMENT)
    }
}

/// Last-known information about an object that left its zone (CR 113.7a).
#[derive(Clone, Debug)]
pub struct LastKnown {
    pub object: GameObject,
    pub characteristics: Characteristics,
    /// The object it became in its new zone (CR 400.7), if it moved rather
    /// than ceased to exist.
    pub moved_to: Option<ObjId>,
    /// It was an attacking or a blocking creature as it left the
    /// battlefield ("If it was attacking", CR 608.2h).
    pub attacking: bool,
    pub blocking: bool,
    /// What was attached to it as it left the battlefield ("destroy all
    /// Equipment attached to that creature", CR 608.2h), what left at the
    /// same time included (CR 603.10a).
    pub attached: Vec<AttachedWas>,
    /// What it was attached to (`object.attached_to`) had left the
    /// battlefield before it did, so it last existed there attached to
    /// nothing (an Aura put into the graveyard for it, CR 704.5m).
    pub host_left: bool,
    /// The number of times it had mutated (`GameState::times_mutated`).
    pub mutations: u8,
    /// The X chosen for it if it was a spell or ability on the stack (CR
    /// 107.3m, 202.3e; `GameState::x_of`).
    pub x: u32,
    /// What was spliced onto it there (CR 702.47c), likewise.
    pub spliced: Option<Box<Spliced>>,
    /// The division it had there, for a copy made once it has left (CR
    /// 608.2h, 707.10).
    pub division: Option<Vec<u32>>,
}

/// The effects that follow a replaced or prevented event, with what they
/// know of it ("If damage is prevented this way, ~ deals that much damage
/// to any target", CR 615.5).
#[derive(Clone, Debug)]
pub struct AfterDamage {
    /// The source of the replacement or prevention effect.
    pub source: ObjId,
    pub controller: PlayerId,
    pub targets: Vec<Target>,
    /// Per target: still legal.
    pub legal: Vec<bool>,
    /// The damaged permanent, or the source of damage to a player.
    pub damaged: Option<ObjId>,
    /// The damaged player, or the player who would draw.
    pub player: Option<PlayerId>,
    /// The damage's source.
    pub by: Option<ObjId>,
    /// "That much".
    pub amount: u32,
    pub effects: Vec<crate::card::Effect>,
    /// They happen instead of the damage (`Replacement::DamageInstead`).
    pub instead: bool,
}

/// A turn in which this many spells and abilities resolve is a loop, and
/// the game is a draw. The backstop behind `engine::loops`, which finds a
/// loop of mandatory actions (CR 104.4b) long before if it repeats exactly,
/// and has an optional one repeated as often as its player says (CR 732.2):
/// those repetitions aren't counted here. No turn of ordinary play comes
/// near this, and each repetition may add an until-end-of-turn effect, so
/// the cap also bounds how long one turn can take.
///
/// A chain that takes a player to a lower life total every 500 resolutions
/// is on its way to an end (Exquisite Blood and Sanguine Bond, a life at a
/// time), so it isn't cut short until `MAX_CAP_EXTENSIONS` such stretches.
pub const MAX_RESOLUTIONS_PER_TURN: u32 = 1000;

/// How many times in a turn 500 more resolutions are allowed because a
/// player's life keeps falling.
pub const MAX_CAP_EXTENSIONS: u8 = 20;

#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug, Serialize, Deserialize)]
pub enum GameResult {
    Win { winner: PlayerId },
    Draw,
}

/// Records of the turn so far that static conditions read, one bit per
/// player unless noted; `TurnLog::default()` as each turn begins.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct TurnLog {
    /// How many events of each kind each player had this turn (life for
    /// the life kinds), by `TurnEvent` and player index: what
    /// `StaticCondition::Happened` and `CountExpr::Happened` read. Counted
    /// in one place per kind (`GameState::log_event`).
    pub tally: [[u32; 4]; crate::card::TurnEvent::COUNT],
    /// The card types among the objects of each kind's events, by player,
    /// for the kinds a count asks types of (`TurnCount::types`): the
    /// permanents put into a graveyard from the battlefield, the cards put
    /// into a graveyard, and the permanents sacrificed.
    pub types: [[crate::card::TypeSet; 4]; crate::card::TurnEvent::COUNT],
    /// Generic mana face-down spells each player casts this turn cost less
    /// ("face-down spells you cast this turn cost {1} less to cast").
    pub face_down_less: [u8; 4],
}

impl Default for TurnLog {
    fn default() -> Self {
        TurnLog {
            tally: [[0; 4]; crate::card::TurnEvent::COUNT],
            types: [[crate::card::TypeSet::EMPTY; 4]; crate::card::TurnEvent::COUNT],
            face_down_less: [0; 4],
        }
    }
}

/// Day and night (CR 731): neither until something makes it day.
#[derive(Copy, Clone, Default, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DayNight {
    #[default]
    Neither,
    Day,
    Night,
}

/// A player's dungeon in the command zone (CR 309): the dungeon card's
/// object and the room their venture marker is in (an index into the
/// definition's `rooms`).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct DungeonMarker {
    pub obj: ObjId,
    pub room: u8,
}

/// Player designations and progress tracks: the monarch (CR 725), the
/// initiative (CR 726), day and night (CR 731), the city's blessing (CR
/// 702.131), speed (CR 702.179), the Ring (CR 701.54), and dungeons (CR
/// 309). Inline and `Copy`, since the state is cloned constantly; `live`
/// stays false until any designation that has triggered abilities exists,
/// so event emission pays one test without them.
#[derive(Copy, Clone, Default, Debug, PartialEq, Eq, Hash)]
pub struct Designations {
    /// Any of the monarch, the initiative, speed, or the Ring exists:
    /// their inherent triggered abilities may trigger.
    pub live: bool,
    pub monarch: Option<PlayerId>,
    pub initiative: Option<PlayerId>,
    pub day_night: DayNight,
    /// The previous turn's active player, for the day/night check at the
    /// untap step (CR 502.2).
    pub last_active: Option<PlayerId>,
    /// Players with the city's blessing, one bit each.
    pub blessed: u8,
    /// Players with an enduring story (CR 702.195b), one bit each.
    pub storied: u8,
    /// Each player's speed (CR 702.179b: 0 is "no speed").
    pub speed: [u8; 4],
    /// Players whose speed-increasing ability triggered this turn (CR
    /// 702.179d: "only once each turn"), one bit each.
    pub sped: u8,
    /// How many times the Ring has tempted each player (CR 701.54c).
    pub tempted: [u8; 4],
    /// Each player's Ring-bearer, as chosen (CR 701.54a); it stops being
    /// one as it leaves the battlefield, and for good as another player
    /// gains control of it.
    pub ring_bearer: [Option<ObjId>; 4],
    /// Each player's emblem named The Ring (CR 701.54c), the source of
    /// its triggered abilities.
    pub ring: [Option<ObjId>; 4],
    pub dungeon: [Option<DungeonMarker>; 4],
    /// Dungeons each player has completed (CR 309.7).
    pub completed: [u8; 4],
    /// Which dungeons each player has completed, one bit per index of
    /// `dungeons::DUNGEON_NAMES` ("you've completed Tomb of Annihilation",
    /// "differently named dungeons you've completed").
    pub completed_names: [u8; 4],
    /// Players who have ventured into the dungeon this turn, one bit each
    /// (Keen-Eared Sentry).
    pub ventured: u8,
    /// The command-zone objects standing for the monarch's, the
    /// initiative's, and speed's sourceless triggered abilities (CR 725.2,
    /// 726.2, 702.179d), each made the first time one is needed.
    pub inherent: [Option<ObjId>; 4],
}

impl Designations {
    pub fn blessed(&self, p: PlayerId) -> bool {
        self.blessed & (1 << p.index().min(7)) != 0
    }

    pub fn storied(&self, p: PlayerId) -> bool {
        self.storied & (1 << p.index().min(7)) != 0
    }

    pub fn speed(&self, p: PlayerId) -> u8 {
        self.speed[p.index().min(3)]
    }

    pub fn tempted(&self, p: PlayerId) -> u8 {
        self.tempted[p.index().min(3)]
    }

    pub fn completed(&self, p: PlayerId) -> u8 {
        self.completed[p.index().min(3)]
    }

    /// The bits of the dungeons `p` has completed (`completed_names`).
    pub fn completed_names(&self, p: PlayerId) -> u8 {
        self.completed_names[p.index().min(3)]
    }

    pub fn dungeon(&self, p: PlayerId) -> Option<DungeonMarker> {
        self.dungeon[p.index().min(3)]
    }
}

/// A creature tapped to pay a crew or saddle cost (`GameState::crewed`).
#[derive(Clone, Debug)]
pub struct Crewing {
    /// The Vehicle or Mount.
    pub vehicle: ObjId,
    /// The creature, as the object it was then.
    pub crew: ObjId,
    /// The player who controlled the creature then.
    pub controller: PlayerId,
    /// The creature's characteristics as it was tapped: "if an Assassin
    /// crewed it this turn" (Adrestia) asks what it was, not what it is.
    pub was: std::sync::Arc<Characteristics>,
}

#[derive(Clone)]
// Independent dirty flags and switches, not a state machine.
#[allow(clippy::struct_excessive_bools)]
pub struct GameState {
    pub pool: Arc<CardPool>,
    /// Bumped on every change to the state.
    pub version: u64,
    /// Bumped only on changes that can alter derived characteristics (the
    /// battlefield, counters, continuous effects, attachments, control,
    /// copy effects, graveyards for characteristic-defining abilities).
    /// The characteristics cache is keyed on it, so damage, life, tapping,
    /// and drawing do not invalidate it.
    pub cversion: u64,
    /// Whether anything a state-based action looks at (CR 704.5) may have
    /// changed since the last check: set by `cbump`, damage, life changes,
    /// and drawing from an empty library; cleared by a check that found
    /// nothing to do. Tapping and mana leave it alone, so most priority
    /// passes skip the check.
    pub sba_dirty: bool,
    /// Tokens that left the battlefield and are not yet removed (CR 704.5d).
    pub stray_tokens: Vec<ObjId>,
    /// Emblems in the command zone (CR 114), sources of static abilities.
    pub emblems: Vec<ObjId>,
    /// Planeswalkers whose loyalty ability was activated this turn (CR
    /// 606.3: one per planeswalker per turn).
    pub loyalty_activated: Vec<ObjId>,
    /// Planeswalkers another activated ability of which was activated this
    /// turn ("target planeswalker that was activated this turn", CR
    /// 700.10; with `loyalty_activated`).
    pub walkers_activated: Vec<ObjId>,
    /// Static abilities that applied to the draw being replaced, or to the
    /// instruction being carried out ("If you would draw a card, reveal
    /// the top card ... Otherwise, draw a card.", Enduring Renewal): the
    /// draws made instead aren't replaced by the same ability again (CR
    /// 614.5). Empty but while one applies.
    pub replacing_draw: Vec<(ObjId, crate::card::AbilityId)>,
    /// "Activate only once each turn" abilities used this turn.
    pub activated_once: Vec<(ObjId, crate::card::AbilityId)>,
    /// Of the uses in `activated_once` (false) and `activated_ever` (true),
    /// those of an ability had from another object ("has all activated
    /// abilities of ..."), and which object: the restriction is only on
    /// the ability as acquired from that one (CR 602.5c).
    pub borrowed_uses: Vec<BorrowedUse>,
    /// "a land and ... a permanent spell of each permanent type from your
    /// graveyard" (`GraveRider::each_type`, Muldrotha): each permission's
    /// permanent types used this turn, as bits of `CardType` (CR 601.3).
    pub grave_types_used: Vec<(ObjId, crate::card::AbilityId, u16)>,
    /// Creature spells cast from the top of a library by a permission with
    /// "that creature enters with an additional +1/+1 counter on it"
    /// (`TopPlayMore::counter`), while they're on the stack.
    pub top_counter_spells: Vec<ObjId>,
    /// Triggered abilities limited each turn (`TurnLimit::Triggers`): one
    /// entry each time one triggered this turn. A new object has a new id,
    /// so it starts fresh (CR 400.7).
    pub limited_this_turn: Vec<(ObjId, crate::card::AbilityId)>,
    /// "Do this only once each turn" (`TurnLimit::Do`): the abilities whose
    /// action was taken this turn, each with the player who took it. The
    /// ability still triggers for a player who has gained control of its
    /// source since and hasn't taken it (CR 603.2h).
    pub done_this_turn: Vec<(ObjId, crate::card::AbilityId, PlayerId)>,
    /// The same for a limited triggered ability a static ability of
    /// another permanent grants (Cursed Wombat): its object, the ability,
    /// and the granter. A granter that left and returned is a new object,
    /// and grants a new ability that may trigger again (ruling).
    pub limited_granted_this_turn: Vec<(ObjId, crate::card::AbilityId, ObjId)>,
    /// "it enters with additional counters on it equal to ... the copied
    /// permanent has on it" (Dominion Saboteur): the entering object and
    /// the counters it is to enter with, from its copy choice until it
    /// enters.
    pub copy_counters: Vec<(ObjId, crate::card::CounterKind, u32)>,
    /// The counters a copy effect's exception has the entering object enter
    /// with ("... except it enters with an additional shield counter on
    /// it", Undercover Operative), until it has entered: another copy effect
    /// applied after that one takes them away (CR 707.9e).
    pub except_counters: Vec<(ObjId, crate::card::CounterKind, u32)>,
    /// The counters the tokens being created enter with ("The token enters
    /// with half that many +1/+1 counters on it", Ochre Jelly), while they
    /// are.
    pub token_counters: Option<(crate::card::CounterKind, u32)>,
    /// "For as long as Lwaxana Troi remains tapped, if a triggered ability
    /// of that creature triggers, that ability triggers an additional
    /// time." (`Effect::TriggerAgainWhileTapped`): (the tapped source, the
    /// creature), dropped as the source untaps; a source that has left
    /// the battlefield is no longer that object (CR 400.7) and counts for
    /// nothing.
    pub trigger_again_links: Vec<(ObjId, ObjId)>,
    /// Abilities of each source resolved this turn, once per resolution
    /// ("if this is the second time this ability has resolved this turn").
    pub resolved_this_turn: Vec<(ObjId, crate::card::AbilityId)>,
    /// While an ability resolves: how many times its source's ability has
    /// resolved this turn, counting this time (0 otherwise).
    pub resolution_number: u8,
    /// The resolving spell or ability that last put a card from a public
    /// zone on top of a library, and whose library: another card it puts
    /// there is in an order only that library's owner knows (CR 401.4).
    pub put_on_top: Option<(ObjId, PlayerId)>,
    /// `put_on_top`, for the bottom of a library, where a random order may
    /// hide it from the owner too.
    pub put_on_bottom: Option<(ObjId, PlayerId)>,
    /// While a `TurnLimit::Do` ability resolves: its source and ability,
    /// for its first "you may".
    pub doing_once: Option<(ObjId, crate::card::AbilityId)>,
    /// "Create an X/X ... token, where X is ...": the size
    /// `Effect::TokenPtX` or `Effect::TokenPt` fixed just before, for the
    /// next `Effect::CreateToken` (CR 111.3).
    pub token_pt: Option<TokenSize>,
    /// The sizes tokens have been created with this game, each once
    /// (`GameState::token_size`).
    pub token_sizes: Vec<CreatedSize>,
    /// "Activate only once" abilities used (exhaust, CR 702.177a;
    /// power-up, CR 702.193a): never cleared, since the object a new
    /// zone makes is a new object with a new id (CR 400.7).
    pub activated_ever: Vec<(ObjId, crate::card::AbilityId)>,
    /// Modes chosen for "choose one that hasn't been chosen [this turn]"
    /// abilities (`Mode::once`): the source, its ability, the mode, and
    /// whether the entry lapses as the turn ends. A new object has a new
    /// id, so it starts fresh (CR 400.7).
    pub modes_chosen: Vec<(ObjId, crate::card::AbilityId, u8, bool)>,
    /// Creatures declared as attackers this turn (boast, CR 702.142a);
    /// one put onto the battlefield attacking was never declared.
    pub attackers_this_turn: Vec<ObjId>,
    /// Creatures that attacked a battle this turn (CR 310.5: "as long as
    /// it attacked a battle this turn").
    pub battle_attackers_this_turn: Vec<ObjId>,
    /// (creature, player) pairs: the creatures declared attacking a
    /// player this turn ("each player this creature attacked this turn",
    /// Angel of Destiny; `Recipient::PlayersSourceAttacked`).
    pub player_attackers_this_turn: Vec<(ObjId, PlayerId)>,
    /// Where the attacks of the latest declaration begin in
    /// `player_attackers_this_turn` ("the number of players you attacked
    /// this combat").
    pub combat_attacks_from: usize,
    /// The creatures each player attacked with during their last turn
    /// ("if it attacked during your last turn").
    pub attacked_last_turn: Vec<(PlayerId, ObjId)>,
    /// Creatures declared as blockers this turn ("that blocked this
    /// turn").
    pub blockers_this_turn: Vec<ObjId>,
    /// Each block declared this turn (CR 509.1), with the combat it was
    /// declared in and both creatures' characteristics then ("that blocked
    /// or was blocked by a Zombie this turn", "creatures it blocked this
    /// turn"; `ObjFilter::blocked_with`). A creature put onto the
    /// battlefield blocking was never declared (Ride Down's ruling).
    pub blocks_this_turn: Vec<BlockRecord>,
    /// Sources that dealt damage this turn ("that dealt damage this
    /// turn"), each once.
    pub dealt_damage_this_turn: Vec<ObjId>,
    /// (source, player) pairs: the source dealt damage to the player this
    /// turn ("target creature that dealt damage to you this turn"), each
    /// once.
    pub damaged_players_this_turn: Vec<(ObjId, PlayerId)>,
    /// The same for combat damage alone ("each nonland permanent ...
    /// whose controller was dealt combat damage by this creature this
    /// turn", Steel Hellkite), each once.
    pub combat_damaged_players_this_turn: Vec<(ObjId, PlayerId)>,
    /// (player, creature): the creature attacked or blocked since the
    /// player's last upkeep (Shape of the Wiitigo), forgotten as that
    /// player's upkeep ends. Kept only with such a card in the pool
    /// (`CardPool::HISTORY_FOUGHT`).
    pub fought_since_upkeep: Vec<(PlayerId, ObjId)>,
    /// (creature, player) pairs: a Pirate then dealt combat damage to the
    /// player this turn, each once (Admiral Beckett Brass, its ruling: what
    /// it is now doesn't matter). Kept only with such a card in the pool
    /// (`CardPool::HISTORY_PIRATE_HITS`).
    pub pirate_hits_this_turn: Vec<(ObjId, PlayerId)>,
    /// The source of each combat damage dealt to a player this turn, once
    /// for each time (`CombatTrigger::FirstCombatDamage`).
    pub combat_hits_this_turn: Vec<ObjId>,
    /// The same for damage the source dealt as a creature ("if you've
    /// been dealt damage by two or more creatures this turn", Inferno
    /// Trap): a planeswalker that pinged, then dealt damage as a creature,
    /// counts from its creature damage.
    pub creature_damaged_players_this_turn: Vec<(ObjId, PlayerId)>,
    /// Counters put on permanents this turn, with the player who put them
    /// and whether they were +1/+1 counters ("as long as you've put one or
    /// more +1/+1 counters on this creature this turn"), each once; kept
    /// only with such a card in the pool (`CardPool::HISTORY_COUNTERS`).
    pub counters_put_this_turn: Vec<(ObjId, PlayerId, bool)>,
    /// The Sagas their controller put a lore counter on this turn (as one
    /// entered, as their first main phase began, or by an effect):
    /// "During any turn you put a lore counter on this Saga"
    /// (`PlayUntil::LoreCounterTurns`). Cleared as each turn begins.
    pub lore_put_this_turn: Vec<ObjId>,
    /// The groups of cards resolutions exiled that a delayed trigger they
    /// created counts ("for each of those cards that are still exiled",
    /// `CountExpr::ThoseStillExiled`): the delayed ability's
    /// `trigger_amount` is its group's index plus one.
    pub remembered_exiles: Vec<SmallVec<[ObjId; 4]>>,
    /// Cards exiled "by an ability you controlled" (Evelyn, the Covetous),
    /// each with that player: the id is the card's in exile, so an entry
    /// says nothing once it has moved (CR 400.7).
    pub exiled_by: Vec<(ObjId, PlayerId)>,
    /// The creature types noted for each Saga (Long List of the Ents).
    pub noted_types: Vec<(ObjId, crate::card::Subtype)>,
    /// The kinds of counters put on the source of a "put one of each of
    /// those kinds" ability (Aragorn, Company Leader): a trigger's amount
    /// is a set of them, by index.
    pub counter_kinds: Vec<crate::card::CounterKind>,
    /// This turn's effects of a few cards (`TurnRare`); `None` when there
    /// are none, and as each turn begins.
    pub rare: Option<Box<TurnRare>>,
    /// What a few other cards set up, each list with an end of its own;
    /// `None` until one of them does.
    pub one_offs: Option<Box<OneOffLists>>,
    /// The life each player paid in the last round of payments (Plague of
    /// Vermin), for "each 1 life they paid this way".
    pub life_paid_round: Vec<(PlayerId, u32)>,
    /// "Return those cards to the battlefield at the beginning of the next
    /// end step" (Sudden Disappearance): one delayed triggered ability
    /// about several objects (CR 603.7), by the first, which it carries as
    /// its object, and the ability: the others.
    pub delayed_groups: Vec<(ObjId, crate::card::AbilityId, SmallVec<[ObjId; 4]>)>,
    /// While such an ability resolves: its first object and the others.
    pub resolving_group: Option<(ObjId, SmallVec<[ObjId; 4]>)>,
    /// Sources that have dealt damage, and whether combat damage, since
    /// they became the objects they are ("as long as it hasn't dealt
    /// damage yet"), each once; kept only with such a card in the pool
    /// (`CardPool::HISTORY_DAMAGE`).
    pub dealt_damage_ever: Vec<(ObjId, bool)>,
    /// Players dealt noncombat damage during the previous turn, one bit
    /// each ("if an opponent was dealt noncombat damage last turn").
    pub noncombat_last_turn: u8,
    /// Players who lost life during the previous turn, one bit each ("if
    /// you lost life last turn").
    pub lost_life_last_turn: u8,
    /// Players whose hand was empty as this turn began, one bit each ("if
    /// you had no cards in hand at the beginning of this turn", Mindstorm
    /// Crown).
    pub hand_empty_at_turn_start: u8,
    /// Players dealt combat damage since their own last turn ended, one
    /// bit each ("if you haven't been dealt combat damage since your last
    /// turn").
    pub combat_damaged_since_turn: u8,
    /// Players who had a creature enter the battlefield under their
    /// control during the previous turn (`TurnEvent::CreatureEntered`),
    /// one bit each ("if you had another creature enter the battlefield
    /// under your control last turn", Ephara, God of the Polis).
    pub creature_entered_last_turn: u8,
    /// The creatures that entered this turn and during the previous turn,
    /// with the player they entered under the control of: "another
    /// creature" leaves out the source itself (Ephara entering as a
    /// creature).
    pub creatures_entered: Vec<(PlayerId, ObjId)>,
    pub creatures_entered_last: Vec<(PlayerId, ObjId)>,
    /// "Creatures and lands target opponent controls don't untap during
    /// their next untap step." (Exhaustion): waiting for that step, to
    /// hold what has come under that player's control since (CR 611.2c).
    pub untap_locks: Vec<UntapLock>,
    /// The main phases begun this turn, for "your second main phase"
    /// (`TriggerSpec::SecondMain`).
    pub mains_begun: u8,
    /// Permanents that entered the battlefield this turn, with the player
    /// they entered under the control of ("another Knight entered the
    /// battlefield under your control this turn").
    pub entered_this_turn: Vec<(PlayerId, ObjId)>,
    /// The same permanents with their characteristics as they entered, for
    /// "if you had another Wizard enter the battlefield under your control
    /// this turn" (Nimble Trapfinder's ruling: a type gained later doesn't
    /// count, nor does it matter if it has lost one since). Kept only if
    /// a card asks (`CardPool::entered_counts`).
    pub entered_as: Vec<(PlayerId, ObjId, Characteristics)>,
    /// (source, creature) pairs: the source dealt damage to the creature
    /// this turn ("a creature dealt damage by this creature this turn"),
    /// each once.
    pub damaged_by_this_turn: Vec<(ObjId, ObjId)>,
    /// How much damage each permanent was dealt this turn, marked or not
    /// (wither and infect damage is dealt as -1/-1 counters, CR
    /// 120.3d): "the amount of damage dealt to it this turn" (Tangled
    /// Colony).
    pub damage_dealt_to_this_turn: Vec<(ObjId, u32)>,
    /// The tokens being created are copies of this permanent instead, of
    /// this definition, its copiable values ("that many tokens that are
    /// copies of enchanted permanent", Moonlit Meditation): set by
    /// `tokens_to_create` for the creation that follows it.
    pub token_copy_host: Option<(crate::card::CardRef, ObjId)>,
    /// (player, permanent) pairs: a source that player controlled dealt
    /// damage to the permanent this turn ("a creature dealt damage this
    /// turn by a source you controlled", Etching of Kumano), each once.
    pub damaged_by_player_this_turn: Vec<(PlayerId, ObjId)>,
    /// Sources that dealt combat damage to a creature this turn ("if
    /// equipped creature didn't deal combat damage to a creature this
    /// turn", Thirsting Axe), each once.
    pub combat_damaged_creature_this_turn: Vec<ObjId>,
    /// Permanents dealt noncombat damage this turn ("If it was dealt
    /// noncombat damage this turn", Grisly Sigil), each once.
    pub noncombat_damaged_this_turn: Vec<ObjId>,
    /// (source, player, amount): the damage each source dealt each player
    /// this turn ("if it has dealt 10 or more damage to that player this
    /// turn", Vessel of the All-Consuming).
    pub damage_to_players_this_turn: Vec<(ObjId, PlayerId, u32)>,
    /// (source, amount): all the damage each source dealt this turn ("if
    /// Chandra has dealt 3 or more damage this turn").
    pub damage_by_source_this_turn: Vec<(ObjId, u32)>,
    /// Cards encoded on creatures (CR 702.99b): the exiled card and the
    /// creature, each as the object it was when encoded; an entry lapses
    /// once either has moved (702.99c).
    pub encoded: Vec<(ObjId, ObjId)>,
    /// Phased-out permanents (CR 702.26), with the player they phased out
    /// under and whether they phased out with what they're attached to.
    pub phased_out: Vec<PhasedOut>,
    /// Objects about to enter as a copy until end of turn (Cursed Mirror,
    /// `EntersCopy::until_eot`), with the copiable values they go back
    /// to: a `TempCopy` once they are on the battlefield.
    pub copy_eot_pending: Vec<(ObjId, CardRef, Option<CardRef>, TokenSize)>,
    /// The permanents the last `Effect::PhaseOut` phased out directly, for
    /// an `Effect::NoPhaseIn` after it ("they can't phase in").
    pub last_phased: Vec<ObjId>,
    /// Mounts saddled this turn (CR 702.171b: until end of turn, or until
    /// it leaves the battlefield, which makes it a new object).
    pub saddled: Vec<ObjId>,
    /// (exploiter, exploited) for each creature sacrificed to an exploit
    /// ability (CR 702.110b): "if it exploited that creature" (Silumgar
    /// Scavenger). A permanent that leaves is a new object, so entries
    /// are never wrong, only stale.
    pub exploited: Vec<(ObjId, ObjId)>,
    /// Each creature tapped to pay a crew or saddle cost this turn (CR
    /// 702.122, 702.171): "creature that crewed it this turn", "creatures
    /// that saddled it this turn". One that has left the battlefield still
    /// counts ("for each creature that crewed it this turn", Luxurious
    /// Locomotive).
    pub crewed: Vec<Crewing>,
    /// The first timestamp of this turn: a permanent whose timestamp is
    /// not older entered this turn (power-up, CR 702.193a), as a
    /// permanent's timestamp is the time it entered (CR 613.7e).
    pub turn_started_at: Timestamp,
    /// The first timestamp of the current combat phase ("that wasn't put
    /// there this combat", Storrev, Devkarin Lich); read only while
    /// `combat` is set.
    pub combat_started_at: Timestamp,
    /// The first timestamp after each player's most recent turn ended
    /// ("entered since your last turn ended", Premature Burial).
    pub last_turn_ended_at: Vec<(PlayerId, Timestamp)>,
    /// X as chosen for spells on the stack (CR 107.3), kept off
    /// `GameObject` so the hot struct stays at 120 bytes.
    pub x_values: Vec<(ObjId, u32)>,
    /// An Aura, Equipment or Fortification on the battlefield and the
    /// timestamp it got when it last became attached (CR 613.7e): its
    /// effects apply by that one. Likewise a Room and the time a half with
    /// static abilities was unlocked (`unlock`), and a permanent that turned
    /// face up or face down or transformed and the time it did (CR 613.7f-g).
    /// Its own timestamp stays the time it entered ("entered this turn").
    /// Kept off `GameObject`.
    pub attached_at: Vec<(ObjId, Timestamp)>,
    /// An ability on the stack and the second object of the event that
    /// triggered it (`PendingTrigger::trigger_other`); kept off
    /// `GameObject` like `x_values`, and removed with the ability.
    pub trigger_others: Vec<(ObjId, ObjId)>,
    /// X of the spell each permanent was as it resolved, for its own
    /// enters triggers (CR 107.3m; the permanent's own X is 0). Cleared
    /// at cleanup: such a trigger resolves the turn it triggered.
    pub entered_x: Vec<(ObjId, u32)>,
    /// X of the resolution that made a reflexive ability trigger ("You
    /// may pay {X}. When you do, ..."), by the pending trigger's
    /// timestamp, for the ability's X once it is on the stack.
    pub reflexive_x: Vec<(Timestamp, u32)>,
    /// What the resolution that made a reflexive ability trigger
    /// sacrificed or otherwise moved ("You may sacrifice another
    /// creature. When you do, ... equal to that creature's power"), by
    /// the pending trigger's timestamp: the ability's "this way" record
    /// once it is on the stack (`paid_costs`).
    pub reflexive_moved: Vec<(Timestamp, Vec<Moved>)>,
    /// The objects of the batch a pending "one or more ..." trigger
    /// triggered on (CR 603.2c), by the pending trigger's timestamp, for
    /// an ability naming them (`Recipient::BatchKept`: "put them onto the
    /// battlefield tapped"); moved to `stack_batches` as it goes on the
    /// stack. Empty unless such an ability triggered.
    pub batch_kept: Vec<(Timestamp, Vec<ObjId>)>,
    /// The pending triggers, by timestamp, that their own source's
    /// attacking caused (`TriggerSpec::AttackTriggersAbility`). Empty
    /// unless a permanent watches for them.
    pub attack_caused: Vec<Timestamp>,
    /// Those objects, by the stack object of the ability: the
    /// resolution's `ThisWayLog::batch`.
    pub stack_batches: Vec<(ObjId, Vec<ObjId>)>,
    /// The cards the resolution that made a reflexive ability trigger
    /// revealed ("Reveal any number of Dragon cards from your hand. When
    /// you do, ... where X is the number of cards revealed this way",
    /// Invasion of Tarkir), by the pending trigger's timestamp; moved to
    /// `stack_revealed` as it goes on the stack.
    pub reflexive_revealed: Vec<(Timestamp, Vec<ObjId>)>,
    /// Those cards, by the stack object of the ability: its resolution's
    /// revealed cards.
    pub stack_revealed: Vec<(ObjId, Vec<ObjId>)>,
    /// The Aura or Equipment that granted a pending triggered ability
    /// naming it (`Recipient::Granter`), by the pending trigger's
    /// timestamp; moved to `granters` as it goes on the stack.
    pub pending_granters: Vec<(Timestamp, ObjId)>,
    /// The granter of each ability on the stack that names it, keyed by
    /// the stack object: the resolution's `ThisWayLog::granter`. Empty
    /// unless a card with such an ability is in the game.
    pub granters: Vec<GrantedBy>,
    /// The granters of abilities naming them that a permanent gained from
    /// another until end of turn (Quicksilver Elemental): the Auras and
    /// Equipment attached to that one then.
    pub lent_granters: Vec<LentGranter>,
    /// Ninjutsu abilities and sneaked spells on the stack (CR 702.49c,
    /// 702.190b), by the stack object, and what the creature returned for
    /// the cost was attacking.
    pub ninjutsu: Vec<(ObjId, Target)>,
    /// Spells being cast with a permanent sacrificed for their offering
    /// (CR 702.48a), which `additional_of` then asks for.
    pub offered: Vec<ObjId>,
    /// Spells being cast for their harmonize cost (CR 702.180a), the
    /// creature chosen to tap, and its power then: the generic mana the
    /// cost is reduced by.
    pub harmonized: Vec<(ObjId, ObjId, u32)>,
    /// Spells being cast and the creatures chosen to tap for conspire (CR
    /// 702.78a), two for each instance paid.
    pub conspire_taps: Vec<(ObjId, ObjId)>,
    /// Exerted permanents and who exerted each (CR 701.43a: it won't
    /// untap during that player's next untap step, whoever controls it
    /// in between), until that untap step.
    pub exerted: Vec<(ObjId, PlayerId)>,
    /// "It doesn't untap during your next untap step.": likewise, for the
    /// ability's controller, without exerting.
    pub stays_tapped: Vec<(ObjId, PlayerId)>,
    /// The effect putting the next permanent onto the battlefield attaches
    /// it itself (an Aura "attached to that creature", or to a host
    /// already chosen): `put_onto_battlefield_with` asks for none.
    pub aura_hosted: bool,
    /// Prevention abilities with a fixed rider ("prevent that damage.
    /// Remove a +1/+1 counter from this creature") that have applied to
    /// the damage being dealt at once: each applies to the rest of it
    /// without its rider or its condition again (CR 615.13). Wolverine,
    /// Fierce Fighter's too, which heals once.
    pub shield_batch: Vec<(ObjId, crate::card::AbilityId)>,
    /// The redirection chosen among several for the combat damage that would
    /// be dealt to each of these: it takes all of the damage dealt at once
    /// (Pariah's ruling). Empty except while combat damage is dealt.
    pub(crate) combat_redirects: Vec<(Target, crate::engine::ReplacementKey)>,
    /// While damage is dealt at once: what follows the prevention of it by
    /// an ability that removes "that many" counters (Ugin's Conjurant),
    /// with the damage it has prevented so far. Carried out once, for all
    /// of it, when that damage is done (CR 615.5, 510.2). Without an
    /// ability: the life a spell's or ability's shield gains for it (Awe
    /// Strike), for each source of the damage, carried out with the
    /// damage's own results.
    pub damage_riders: Vec<(Option<crate::card::AbilityId>, AfterDamage)>,
    /// The permanents a shield counter has protected from the damage being
    /// dealt at once: the rest of it is prevented as well, for the one
    /// counter (CR 122.1c, 615.13).
    pub shield_counter_batch: Vec<ObjId>,
    /// The "next time" shields (by `ReplacementEffect::timestamp`) used by
    /// the damage being dealt at once: all of it is that one time (CR
    /// 510.2, 615.7), so each still applies to the rest of it.
    pub next_time_batch: Vec<Timestamp>,
    /// How many effects that follow prevented or replaced damage are being
    /// carried out, one inside another (`GameState::after_damage`).
    pub after_damage_depth: u8,
    /// Those that wait for the outermost to finish. Empty between events.
    pub after_damage_waiting: std::collections::VecDeque<AfterDamage>,
    /// Cards Wheel of Sun and Moon has put on the bottom of a library, not
    /// yet ordered (`GameState::order_bottomed`).
    pub bottomed: Vec<ObjId>,
    /// Spells being cast and the hand cards chosen for their "you may
    /// exile any number of white cards from your hand" additional cost
    /// (`CardDef::hand_exile_less`), exiled as the costs are paid.
    pub hand_exile_picks: Vec<(ObjId, ObjId)>,
    /// Spells being cast or on the stack and how many of their Phyrexian
    /// mana symbols the caster chose to pay with life (CR 601.2b): for
    /// compleated (CR 702.150a). Kept from the choice until the spell
    /// leaves the stack; a spell paying none is dropped once paid.
    pub phyrexian_life: Vec<(ObjId, u8)>,
    /// Spells being cast whose caster answered whether mana that makes
    /// them uncounterable pays for them (`Flow::ChoosingUncounterable`):
    /// `false` keeps it out of the payment. Dropped as the spell is paid.
    pub uncounterable_answers: Vec<(ObjId, bool)>,
    /// Bargained spells being cast (CR 702.166a) and the permanent to
    /// sacrifice as their costs are paid.
    pub bargains: Vec<(ObjId, ObjId)>,
    /// The creatures chosen to sacrifice for the casualty costs of a spell
    /// being cast (CR 702.153b: one for each instance paid), by spell.
    pub casualties: Vec<(ObjId, ObjId)>,
    /// How many times each replicate instance but the first of a spell
    /// being cast was paid (CR 702.56b), with its place in
    /// `GameState::replicates`; `CastInfo::replicated` is the first's.
    pub more_replicates: Vec<(ObjId, u8, u32)>,
    /// How spells and abilities on the stack divide damage or counters
    /// among their targets (CR 601.2d), in target order from the variable
    /// group's first target; kept off `GameObject` like `x_values`.
    pub divisions: Vec<(ObjId, Vec<u32>)>,
    /// Creatures paired by soulbond (CR 702.95b), each pair once, and who
    /// controlled them then: another player gaining control of either, or
    /// of both, unpairs them (CR 702.95e).
    pub pairs: Vec<(ObjId, ObjId, PlayerId)>,
    /// Spells with cards spliced onto them (CR 702.47a), kept off
    /// `GameObject` like `x_values`.
    pub splices: Vec<Spliced>,
    /// Goaded creatures and who goaded them (CR 701.15a), until that
    /// player's next turn; the creature's "attacks each combat if able"
    /// is an ordinary until-your-next-turn effect, this list the
    /// requirement to attack a player other than the goader (701.15b).
    pub goads: Vec<(ObjId, PlayerId)>,
    /// The cards drawn this turn, as the objects they became in the hand
    /// ("cards in your hand drawn this turn", Sylvan Library).
    pub drawn_this_turn: SmallVec<[ObjId; 4]>,
    /// Abilities on the stack whose source has become untapped (`Untapped`)
    /// or left their controller's control (`Lost`) since they were put
    /// there: "for as long as it remains tapped" or "for as long as you
    /// control it" is over before it began, tapped or controlled again or
    /// not (CR 611.2b). May name abilities that have left the stack.
    pub source_broke: Vec<(ObjId, SourceBroke)>,
    /// Permanents that changed controller this turn, in order: who lost
    /// each, whether that player had controlled it since their turn began,
    /// and who got it.
    pub control_changes: Vec<(ObjId, PlayerId, bool, PlayerId)>,
    /// The permanents changing controller at once as their events happen,
    /// and who controlled each before: abilities that trigger on control
    /// lost look back in time (CR 603.10d). Empty otherwise.
    pub control_before: Vec<(ObjId, PlayerId)>,
    /// Attack requirements made by resolved spells and abilities
    /// (`Effect::AttackDemand`, CR 508.1d).
    pub attack_demands: Vec<AttackDemand>,
    pub turn_number: u32,
    /// Spells and abilities that have resolved this turn; at
    /// `MAX_RESOLUTIONS_PER_TURN` the game is a draw.
    pub resolutions_this_turn: u32,
    /// How often the cap was put off this turn (`MAX_CAP_EXTENSIONS`), and
    /// each player's lowest life as that was last judged.
    pub falling_life: (u8, [i32; 4]),
    /// Rounds of triggered abilities put on the stack one after another
    /// without a player having priority, each round triggered by the one
    /// before going there (CR 603.3b), and when the current one began.
    /// Nothing resolves in such a chain, so it has a cap of its own:
    /// `MAX_RESOLUTIONS_PER_TURN` rounds are a draw (CR 104.4b).
    pub trigger_rounds: (u32, Timestamp),
    /// Generic mana the next spell each player casts this turn costs less
    /// ("the next spell you cast this turn costs {1} less to cast"), by
    /// player index like `spells_this_turn`; zero in most games.
    pub next_spell_less: [u16; 4],
    /// "The next red or green creature spell you cast this turn can be
    /// cast without paying its mana cost" (`Effect::NextSpellFree`): the
    /// player and the spells' filter, and whether it lasts the turn
    /// (`Effect::SpellsFreeThisTurn`: "Until end of turn, you may cast
    /// spells from your hand without paying their mana costs.") rather than
    /// being used up; empty in most games.
    pub next_spell_free: Vec<(PlayerId, crate::card::ObjFilter, bool)>,
    /// "You may play a card you own from outside the game this turn."
    /// (Wish; `Effect::OutsidePlayThisTurn`): one entry for each such
    /// permission, used up by the card played and ending with the turn.
    pub outside_plays: Vec<PlayerId>,
    /// Players (by index bit) whose next spell this turn can't be
    /// countered (`Effect::NextSpellUncounterable`); zero in most games.
    pub next_uncounterable: u8,
    /// The players who have activated an ability of an artifact this turn,
    /// a mana ability included, a bit for each (`AbilityClass::
    /// FirstOfArtifact`).
    pub artifact_ability_used: u8,
    /// Keywords spells on the stack gained ("That spell gains deathtouch
    /// and lifelink", `Effect::SpellGains`): the spell and what it gained,
    /// for as long as it is that object (CR 400.7); emptied each turn.
    pub spell_gains: Vec<(ObjId, crate::card::KeywordSet)>,
    /// +1/+1 counters spells on the stack will enter with ("that creature
    /// enters with an additional +1/+1 counter on it",
    /// `Effect::SpellEntersWith`): the spell, how many, and whether they
    /// are for an additional cost paid for it (Chorus of the Conclave),
    /// which a copy of the spell has too (CR 707.10); emptied each turn.
    pub spell_counters: Vec<(ObjId, u32, bool)>,
    /// Bloodthirst spells on the stack gained ("it gains bloodthirst 3",
    /// `Effect::SpellBloodthirst`): the spell, N and when it gained it;
    /// emptied each turn.
    pub spell_bloodthirst: Vec<(ObjId, u32, Timestamp)>,
    /// "Artifact spells you cast this turn cost {1} less to cast", "The
    /// next noncreature spell you cast this turn has affinity for
    /// artifacts" (`Effect::SpellsThisTurn`); empty in most games.
    pub turn_spell_changes: Vec<TurnSpellChange>,
    /// Total mana each player has spent to cast spells this turn (expend,
    /// CR 700.14), and what it was before their latest spell was paid
    /// for: "Whenever you expend 4" triggers on the spell that crosses 4.
    pub mana_spent_this_turn: [u16; 4],
    pub mana_spent_before_cast: [u16; 4],
    /// "Target creature blocks this creature this turn if able": (blocker,
    /// attacker) requirements for this turn, or only this combat if `true`
    /// ("this combat if able", provoke; CR 509.1c).
    pub block_demands: Vec<(ObjId, ObjId, bool)>,
    /// "Target creature can't block this creature this turn": (blocker,
    /// attacker) restrictions for this turn (CR 509.1b).
    pub block_bans: Vec<(ObjId, ObjId)>,
    /// The same for a group ("Creatures without defender can't block this
    /// creature this turn."), judged as blockers are declared (CR 611.2c):
    /// the group, the effect's source and controller, and the attacker.
    pub block_group_bans: Vec<(crate::card::ObjFilter, ObjId, PlayerId, ObjId)>,
    /// "Target creature can't be blocked by creatures that player controls
    /// this turn" (The Black Gate): (attacker, player) restrictions for
    /// this turn, judged by who controls the blocker as blockers are
    /// declared (CR 509.1b).
    pub player_block_bans: Vec<(ObjId, PlayerId)>,
    /// Permanents that can't be regenerated this turn (CR 701.15).
    pub no_regen: Vec<ObjId>,
    /// Creatures that assign no combat damage this turn (CR 510.1a).
    /// With `true`, only for this combat ("assigns no combat damage this
    /// combat").
    pub no_combat_damage: Vec<(ObjId, bool)>,
    /// Those creatures as they last existed (CR 700.4): the object they
    /// were, their controller, and their characteristics, for "for each
    /// Zubera that died this turn". Empty, unallocated, on most turns.
    /// Each creature that died this turn: its controller, its last
    /// characteristics, and whether it was a token ("nontoken creature").
    pub died_this_turn: Vec<(ObjId, PlayerId, Characteristics, bool)>,
    /// The permanents sacrificed this turn as they last existed, with the
    /// player who sacrificed them, for "if you've sacrificed a Food this
    /// turn" (CR 701.21). Empty, unallocated, on most turns.
    pub sacrificed_this_turn: Vec<(ObjId, PlayerId, Characteristics)>,
    /// The players who dealt combat damage to a player this turn with a
    /// source of each creature type (`Subtype::ALL_CREATURE_TYPES`: every
    /// one; CR 702.76a), kept only with a prowl card in the pool.
    pub prowl_damage: Vec<(PlayerId, crate::card::Subtype)>,
    /// What happened as permanents entered, for their later abilities:
    /// what each devoured (CR 702.82c), whether tribute was paid (CR
    /// 702.104b). Keyed by the permanent; pruned as turns begin once it
    /// has left the battlefield.
    pub enter_notes: Vec<(ObjId, EnterNote)>,
    /// Cards with mayhem discarded this turn, as the graveyard objects
    /// they became (castable for their mayhem cost until the turn ends).
    pub mayhem_discarded: Vec<ObjId>,
    /// Cards discarded this turn, as the graveyard objects they became
    /// ("cards in your graveyard that you cycled or discarded this turn",
    /// Shadow of the Grave).
    pub discarded_this_turn: Vec<ObjId>,
    /// Graveyard cards given flashback until end of turn
    /// (`Effect::GrantFlashback`), castable for their mana cost while
    /// they stay there.
    pub granted_flashback: Vec<ObjId>,
    /// Of `granted_flashback`, the cards whose flashback cost is {0}
    /// ("gains flashback {0} until end of turn"): cast without paying
    /// their mana costs (`AltCast::Free`, with flashback).
    pub granted_flashback_free: Vec<ObjId>,
    /// Graveyard cards given "You may cast this card from your graveyard"
    /// until end of turn (`Effect::GrantGraveyardCast`), castable for their
    /// costs while they stay there and not exiled as they leave the stack.
    pub granted_graveyard_cast: Vec<ObjId>,
    /// The land cards given "You may play this card from your graveyard"
    /// until end of turn (`Effect::GrantGraveyardPlay`), playable while
    /// they stay there.
    pub granted_graveyard_play: Vec<ObjId>,
    /// Graveyard cards given harmonize until end of turn, castable for
    /// their mana cost (as their harmonize cost) while they stay there.
    pub granted_harmonize: Vec<ObjId>,
    /// Graveyard cards given embalm until end of turn, its cost their
    /// mana cost (CR 702.128a; `CardPool::embalm_grant`), while they stay
    /// there.
    pub granted_embalm: Vec<ObjId>,
    /// When each graveyard card was given one of those abilities, this turn:
    /// "Cards in graveyards lose all abilities." takes away what an older
    /// effect gave (CR 613.7; `given_ability_lost`).
    pub grave_grant_times: Vec<(ObjId, Timestamp)>,
    /// The spells cast this turn, by caster ("if you've cast a noncreature
    /// spell this turn"); inline, so copying the state rarely allocates.
    /// Read through `casts_this_turn`, which adds `cast_as`.
    pub cast_this_turn: SmallVec<[CastRecord; 4]>,
    /// The spells cast this game, by caster and card, kept only with a
    /// card in the pool that reads it (`CardPool::HISTORY_CAST_NAMES`;
    /// "you've cast another spell named Approach of the Second Sun this
    /// game").
    pub cast_this_game: Vec<(PlayerId, crate::card::CardRef)>,
    /// The cards cycled this game, by player, kept only with a card in the
    /// pool that reads it (`CardPool::HISTORY_CYCLED`; "if you've cycled a
    /// card named Yidaro, Wandering Monster four or more times this game").
    pub cycled_this_game: Vec<(PlayerId, crate::card::CardRef)>,
    /// (player, permanent) pairs: a Giant, a Wizard or a spell that player
    /// controlled dealt damage to the permanent this turn, each once, kept
    /// only with `CardPool::HISTORY_GIANT_DAMAGE` (Aegar, the Freezing
    /// Flame).
    pub giant_damage: Vec<(PlayerId, ObjId)>,
    /// The spells of `cast_this_turn` (by position) whose characteristics
    /// or mana value on the stack differed from their card's printed ones
    /// (CR 601.2i, 608.2h: a creature spell Leyline of Transformation gave
    /// a type, a spell cast transformed with its front face's mana value,
    /// CR 712.8c, a spell with X, CR 202.3e): those values, as the spell
    /// last existed on the stack. Empty in almost every game.
    pub cast_as: Vec<(u16, Characteristics, u32)>,
    /// More of what happened this turn, reset as each turn begins.
    pub turn_log: TurnLog,
    /// The monarch, the initiative, day and night, speed, the Ring, and
    /// dungeons.
    pub desig: Designations,
    /// Casting from exile's bookkeeping, boxed: most games never need it,
    /// and the state is copied for every mid-event snapshot.
    pub exile_casts: Option<Box<ExileCasts>>,
    /// Suspended cards in exile, so upkeeps skip the scan without any.
    pub suspended_count: u32,
    /// A card has been exiled with refine counters this game (Uvilda, Dean
    /// of Perfection): each upkeep then looks for one.
    pub refining: bool,
    /// An object whose card, or one of its faces, has an "As this
    /// transforms" ability that asks something has been in this game in any
    /// zone (Curse of Leeches; `CardDef::as_transforms`). Never cleared.
    pub as_transforms_cards: bool,
    /// Likewise one with "enter as a copy of enchanted creature" (Infinite
    /// Reflection; `Replacement::EnterAsCopy`).
    pub enter_as_host_cards: bool,
    /// Cards in graveyards with a triggered ability that works there
    /// (CR 113.6k), so trigger detection skips the graveyards without any.
    pub graveyard_trigger_cards: u32,
    /// Cards in graveyards with a static ability that works there
    /// (`CardDef::graveyard_statics`), so the layer system skips the
    /// graveyards without any.
    pub graveyard_static_cards: u32,
    /// Cards in exile with a triggered or activated ability that works
    /// there (`CardDef::exile_works`), so trigger detection and priority
    /// skip exile without any.
    pub exile_works_cards: u32,
    /// Cards with dredge in the game, in any zone (CR 702.52): with any,
    /// a draw may ask whether to dredge instead.
    pub dredge_cards: u32,
    /// Cards in the game with an ability that works from the graveyard by
    /// what is above them (`CardDef::grave_order`): with one, the owner of
    /// cards put into a graveyard at once orders them where it matters (CR
    /// 404.3).
    pub grave_order_cards: u32,
    /// Cards put into a graveyard, not yet ordered (`order_graved`); kept
    /// only with a `grave_order_cards`.
    pub graved: Vec<ObjId>,
    /// The card being discarded to pay its own cycling cost (CR 702.29a),
    /// while it moves: "and it wasn't cycled" (`StatusQuals::not_cycled`,
    /// Abandoned Sarcophagus).
    pub cycling_now: Option<ObjId>,
    /// Cards in the game, in any zone, whose additional or alternative
    /// cost takes several permanents of the caster's choice
    /// (`CardDef::picks_many_cost`): casting one asks which as it is
    /// paid.
    pub pick_cost_cards: u32,
    /// A card in the game has a mana ability that sacrifices permanents of
    /// its controller's choice (Phyrexian Tower): any payment may activate
    /// it, and asks which.
    pub altars: bool,
    /// Cards in the game, in any zone, with a non-mana cost to attack
    /// (`AbilityDef::AttackCost`). Only such a card, or a copy of one,
    /// can have the cost, so combat looks for it only when this is set.
    pub attack_cost_cards: u32,
    /// Likewise for an optional cost to attack
    /// (`AbilityDef::AttackOption`): exert, enlist.
    pub attack_option_cards: u32,
    /// Cards in the game, in any zone, with a mana ability activated from
    /// the hand (Simian Spirit Guide): payment looks at hands only then.
    pub hand_mana_cards: u32,
    /// Cards in the game with an "As this enters, choose ..." ability, or
    /// Auras (CR 303.4f: one put onto the battlefield without resolving
    /// asks what it enchants): with any, every way onto the battlefield
    /// may ask a question.
    pub enters_choice_cards: u32,
    /// Cards in the game with "If this would be put into a graveyard from
    /// anywhere, ..." (Legacy Weapon): with another replacement in play
    /// their move to a graveyard asks which applies first, wherever the
    /// card is.
    pub own_graveyard_replacers: u32,
    /// Cards in the game with "If a spell or ability an opponent controls
    /// causes you to discard a card, you may reveal that card and put it
    /// on top of your library" (Nephalia Academy): a discard may ask.
    pub discard_top_cards: u32,
    /// Cards in the game that are something more anywhere but on the
    /// battlefield (`CardDef::off_battlefield`, Grist, the Hunger Tide): 0
    /// in almost every game, keeping `base_characteristics` a plain copy.
    pub off_battlefield_cards: u32,
    /// Whether a shield counter has been put on a permanent this game
    /// (CR 122.1c; never cleared): with one, another replacement of
    /// damage or destruction may meet the counter's.
    pub shield_counters: bool,
    /// Whether a keyword counter for a triggered keyword (an exalted
    /// counter, CR 122.1b) has been put on a permanent this game (never
    /// cleared): with one, trigger detection looks at every permanent's
    /// keywords, as it does once abilities may have been granted.
    pub trigger_counters: bool,
    /// How many times a permanent has become prepared this game (CR
    /// 722.3a), never decreased: with none, priority skips looking for
    /// prepared permanents.
    pub prepared_ever: u32,
    pub spells_last_turn: [u8; 4],
    pub active_player: PlayerId,
    pub starting_player: PlayerId,
    pub step: Step,
    pub priority: PlayerId,
    pub consecutive_passes: u8,
    pub players: Vec<PlayerState>,
    pub objects: SlotMap<ObjId, GameObject>,
    pub battlefield: Vec<ObjId>,
    /// Index 0 is the bottom; the last element is the top.
    pub stack: Vec<ObjId>,
    pub combat: Option<CombatState>,
    pub effects: Vec<ContinuousEffect>,
    /// Replacement and prevention effects from resolved spells (CR 614.3).
    pub replacements: Vec<ReplacementEffect>,
    /// "Can't" effects from resolved spells (CR 614.17).
    pub rules: Vec<RuleEffect>,
    /// "Target player can't play lands this turn": until end of turn.
    pub player_rules: Vec<PlayerRuleEffect>,
    /// Spell bans from resolved effects (`Effect::CastBan`); empty in
    /// most games.
    pub cast_bans: Vec<CastBanEffect>,
    /// "You can cast only one more spell this turn." (`Effect::OneMoreSpell`):
    /// each player and the number of spells they may have cast this turn;
    /// emptied each turn.
    pub cast_caps: Vec<(PlayerId, u32)>,
    /// "Until your next turn, your opponents can't cast spells with the
    /// chosen name." (`Effect::BanChosenName`): until that player's next
    /// turn begins (CR 611.2b).
    pub name_rules: Vec<NameRule>,
    /// Players controlled by other players (CR 723), pending or during
    /// their turn.
    pub player_control: Vec<PlayerControl>,
    /// "After that turn, that player takes an extra turn." (Emrakul, the
    /// Promised End): a player and the turn the extra turn follows, `None`
    /// until that player's next turn begins (like `PlayerControl::turn`).
    /// Empty in nearly every game.
    pub extra_after_next: Vec<(PlayerId, Option<u32>)>,
    /// "Restart the game" (Karn Liberated, CR 727): set as the ability
    /// resolves, done once the resolution has finished
    /// (`GameState::restart_game`).
    pub restart: Option<Box<Restart>>,
    /// The cards a restart left in exile, put onto the battlefield under
    /// `.0`'s control just before the first turn's untap step (CR 727.4).
    pub restart_return: Option<(PlayerId, Vec<ObjId>)>,
    /// How many times this game has been restarted (CR 727).
    pub restarts: u32,
    /// "Until your next turn, your opponents can't cast spells from
    /// anywhere other than their hands." (Avatar's Wrath): the players
    /// whose opponents can't, until each one's next turn begins.
    pub hand_only_casts: Vec<PlayerId>,
    /// (attacking player, attacked player) pairs this turn: a player
    /// attacked, or a planeswalker they control was (Sandswirl
    /// Wanderglyph's "each opponent who attacked you or a planeswalker
    /// you control this turn").
    pub attacked_this_turn: Vec<(PlayerId, PlayerId)>,
    /// "They can't attack you or planeswalkers you control this turn.":
    /// (attacking player, protected player) pairs until end of turn; a
    /// player paired with itself can't attack at all ("they can't attack
    /// this turn").
    pub attack_bans: Vec<(PlayerId, PlayerId)>,
    /// "Until your next turn, creatures can't attack you.": the protected
    /// players, each until their next turn begins.
    pub attack_you_bans: Vec<PlayerId>,
    /// "Creatures that player controls can't attack you or planeswalkers
    /// you control until your next turn" (Orzhov Advokist): who can't, and
    /// whom, until that player's next turn begins.
    pub attack_bans_until: Vec<(PlayerId, PlayerId)>,
    /// "Until your next turn, creatures can't attack you or planeswalkers
    /// you control unless their controller pays {2} for each of those
    /// creatures." (Forbidding Spirit): (protected player, generic mana
    /// per attacker), each until that player's next turn begins.
    pub attack_you_taxes: Vec<(PlayerId, u32)>,
    /// "This turn, creatures can't attack unless their controller pays {X}
    /// for each attacking creature they control." (War Tax; `true`:
    /// "can't block", War Cadence; CR 508.1d, 509.1d): the generic mana
    /// per creature, until the turn ends.
    pub turn_combat_taxes: Vec<(bool, u32)>,
    /// "Until end of turn, if you tap a land you control for mana, it
    /// produces {U} instead of any other type." (Deep Water): the effect's
    /// controller, what it covers and what it makes of the mana, until end
    /// of turn. Counted in `eot_mana_triggers`.
    pub turn_mana_shifts: Vec<(PlayerId, crate::card::ObjFilter, crate::card::Replacement)>,
    /// "You choose which creatures block this turn ..." (Master
    /// Warcraft, Odric, Brutal Hordechief; `Effect::ChooseBlocks`,
    /// `ChooseAttackers`), latest last; cleared as each turn begins.
    pub combat_choosers: Vec<CombatChooser>,
    /// "Any player may pay {2} for that player to ignore this effect until
    /// end of turn." (Leonin Arbiter, `PlayerStaticKind::NoSearch`): the
    /// (player, source) pairs paid for this turn.
    pub search_ban_ignored: Vec<(PlayerId, ObjId)>,
    /// The Licids that are Auras (`Effect::BecomeLicid`), each effect with
    /// who may pay to end it. One whose object is gone, or is no longer
    /// that Aura, means nothing (CR 400.7).
    pub licids: Vec<LicidEffect>,
    /// "Target creature can't be the target of spells or abilities your
    /// opponents control this turn" (`Effect::CantBeTargeted`): the
    /// permanent, the effect's controller, and what can't target it;
    /// until end of turn. Empty in almost every game.
    pub untargetable: Vec<(ObjId, PlayerId, crate::card::TargetBan)>,
    /// The same for a group ("Permanents you control can't be the targets
    /// of ..."): it changes no characteristics, so it covers what fits at
    /// the time, a permanent that enters later too (CR 611.2c). The group,
    /// the effect's source and controller, and what can't target it; until
    /// end of turn.
    pub untargetable_groups: Vec<(
        crate::card::ObjFilter,
        ObjId,
        PlayerId,
        crate::card::TargetBan,
    )>,
    /// Keywords players gained (`PlayerGrant`).
    pub player_grants: Vec<PlayerGrant>,
    /// Players who may activate loyalty abilities of their planeswalkers
    /// matching the filter any time they could cast an instant, until end
    /// of turn (`Effect::LoyaltyAnyTime`).
    pub loyalty_any_time: Vec<(PlayerId, crate::card::ObjFilter)>,
    /// Players who may activate the loyalty abilities of their
    /// planeswalkers matching the filter twice this turn rather than only
    /// once (`Effect::LoyaltyTwice`, CR 606.3).
    pub loyalty_twice: Vec<(PlayerId, crate::card::ObjFilter)>,
    /// Players who may activate one more loyalty ability of each
    /// planeswalker they control this turn "as though none of its loyalty
    /// abilities have been activated this turn" (`Effect::LoyaltyAgain`,
    /// The Chain Veil), once per entry.
    pub loyalty_again: Vec<PlayerId>,
    /// Planeswalkers whose own loyalty abilities may be activated twice
    /// this turn rather than only once (Kaito, Dancing Shadow), each once.
    pub loyalty_twice_walkers: Vec<ObjId>,
    /// Battlefield objects whose definition has a replacement or
    /// prevention ability, so that events on plain boards cost nothing.
    pub replacement_sources: u32,
    /// Cards the active player had drawn this turn as their draw step
    /// began, so "except the first one you draw in each of your draw
    /// steps" (Bard, King of Dale) knows the first (CR 504.1).
    pub drawn_before_draw_step: u32,
    /// The game was set up to start in the draw step that the starting
    /// player skips (CR 103.8a), so that step has no draw. Cleared as the
    /// step begins.
    pub set_up_in_first_draw: bool,
    /// Battlefield objects whose definition has a control-changing static
    /// ability (Control Magic), and stored effects with a control part;
    /// `sync_control` does nothing while both are zero.
    pub control_sources: u32,
    pub control_effects: u32,
    /// Permanents that entered under the control of a player other than
    /// their owner (a stolen permanent spell, a creature card returned
    /// "under your control", CR 110.2a): `sync_control` starts each from
    /// that player, not the owner. Stale entries are dropped there.
    pub entered_under: Vec<(ObjId, PlayerId)>,
    /// Spells, and permanents that were spells, whose control passed from
    /// the player who cast them before they entered, and that player
    /// (`GameState::cast_by`).
    pub cast_by_other: Vec<(ObjId, PlayerId)>,
    /// Spells on the stack an effect made a color ("Target instant or
    /// sorcery spell becomes the color of your choice.", Vodalian Mystic):
    /// `characteristics` reads it for a spell (effects apply only on the
    /// battlefield there), and the permanent it becomes keeps the color for
    /// the effect's duration (CR 400.7a). Stale entries are dropped as one
    /// is added.
    pub spell_colors: Vec<SpellColor>,
    /// Resolved text-changing effects on spells and permanents (CR 612).
    pub text_changes: Vec<TextChange>,
    /// Whether `sync_text` has anything to do: a text-changing effect
    /// applies, or did until just now.
    pub text_active: bool,
    /// Tokens whose text names the permanent that created them, with it
    /// (Gutter Grime, `CountExpr::MakerCounters`).
    pub token_makers: Vec<(ObjId, ObjId)>,
    /// The player whose loss of life Enduring Angel just replaced, and the
    /// event it was part of (`batch_from`).
    pub kept_at_three: Option<(PlayerId, Timestamp)>,
    /// A control source or effect just went away: the next `sync_control`
    /// must run even though the counts say nothing applies.
    pub control_dirty: bool,
    /// Legendary permanents on the battlefield, for the legend rule's
    /// snapshot gate (see `may_need_mid_decision`).
    pub legendary_count: u32,
    /// An object that is legendary, or has a legendary face, has been in
    /// this game in any zone: what an effect puts onto the battlefield may
    /// then meet its namesake, there already or entering with it (CR
    /// 704.5j). Never cleared.
    pub legends: bool,
    /// A permanent that could become a legend, or another one, with
    /// nothing entering has been on the battlefield: a double-faced or flip
    /// card, a copy, a face-down or phased-out permanent. Never cleared.
    /// `legends_may_meet` is then asked whatever `legendary_count` says.
    pub legends_shift: bool,
    /// An effect or static ability has named a permanent or made it
    /// legendary in this game (`Modification::SetName`, `AddSupertype`;
    /// `DefFlags::has_renames`): names and the legend rule then read
    /// characteristics. Never cleared: such an effect can outlast its
    /// source (Origin of Spider-Man).
    pub renamed: bool,
    /// Battlefield objects whose definition has a token-creation
    /// replacement that may ask (`DefFlags::has_token_copies`): creating
    /// tokens may then need a mid-event decision.
    pub token_copy_sources: u32,
    /// Battlefield objects whose definition has or grants "can't be
    /// sacrificed" (`DefFlags::has_cant_sac`).
    pub cant_sac_sources: u32,
    /// Battlefield objects whose definition has an activated ability, so
    /// that listing a player's options costs nothing extra without any.
    pub activated_sources: u32,
    /// Battlefield objects whose definition has a life-dependent CDA, so
    /// that life changes bump `cversion` only when one is in play.
    pub life_cda_sources: u32,
    /// Battlefield permanents with a static ability whose condition looks
    /// at tapped permanents (see `DefFlags::TAP_STATIC`).
    pub tap_static_sources: u32,
    /// Battlefield permanents with a static ability changing spell costs.
    pub cost_change_sources: u32,
    /// Battlefield permanents with a restricted mana ability (CR 106.6),
    /// so payment looks for such sources only when one is in play.
    pub restricted_mana_sources: u32,
    /// Restricted mana in players' pools (CR 106.6), one entry per mana:
    /// "Add two mana in any combination of colors. Spend this mana only to
    /// cast legendary spells." It is not in `PlayerState::mana_pool`;
    /// payment offers each unit as a source where its restriction allows
    /// (see the engine's `restricted_sources`), and it empties with the
    /// pool (CR 500.4). Empty in almost every game.
    pub restricted_pool: Vec<RestrictedMana>,
    /// Riders of the restricted mana the payment being made has spent
    /// (`RestrictedMana::rider`), for the spell being cast to trigger.
    pub spent_riders: Vec<(PlayerId, ManaRider)>,
    /// The payment being made has spent mana whose restriction says "and
    /// that spell can't be countered" (`SpendWays::UNCOUNTERABLE`).
    pub spent_uncounterable: bool,
    /// The players who choose how costs are paid (CR 601.2g-h), a bit for
    /// each: every payment asks them (`DecisionKind::PayMana`), and tapping
    /// a land for mana is offered at priority (`Choice::TapForMana`). 0,
    /// the default, leaves payment to the engine. `Engine::set_pay_by_hand`.
    pub pay_asks: u8,
    /// While such a payment is made: the spell or ability on the stack it
    /// is for (`None`: a cost that is neither's).
    pub paying: Option<ObjId>,
    /// Spells cast with such mana (Cavern of Souls): they can't be
    /// countered. Emptied as steps end, when the stack is empty.
    pub uncounterable_spells: Vec<ObjId>,
    /// Battlefield permanents with a triggered mana ability (CR 605.1b,
    /// `DefFlags::MANA_TRIGGER`): tapping for mana and payment look for
    /// them only then.
    pub mana_trigger_sources: u32,
    /// Delayed triggered mana abilities lasting until end of turn ("Until
    /// end of turn, whenever a player taps an Island for mana", High
    /// Tide), counted in `mana_trigger_sources` too until the cleanup step
    /// ends them.
    pub eot_mana_triggers: u32,
    /// The mana the permanent whose triggered mana abilities are
    /// resolving was just tapped for (`Effect::AddManaProduced`: "one
    /// mana of any type that land produced").
    pub tapped_produced: crate::mana::ManaPool,
    /// Battlefield permanents with a static ability reading this turn's
    /// history or step (`DefFlags::TURN_STATIC`).
    pub turn_static_sources: u32,
    /// Battlefield permanents with a state trigger
    /// (`DefFlags::STATE_TRIGGER`, CR 603.8).
    pub state_trigger_sources: u32,
    /// Battlefield permanents with ascend, start your engines!, or
    /// becoming day as they enter (`DefFlags::MARKS`): state-based
    /// actions look for them only then.
    pub mark_sources: u32,
    /// Battlefield permanents with an attack or block condition
    /// (`DefFlags::ATTACK_RULE`): declarations check them only then.
    pub attack_rule_sources: u32,
    /// Face-down permanents on the battlefield, so listing options skips
    /// the turn-face-up check without any.
    pub face_down_count: u32,
    /// Permanents an effect turned face down (Ixidron; CR 708.2): one
    /// that wasn't manifested or cloaked turns face up only by its morph
    /// or disguise cost, not its mana cost (CR 701.34a, 701.58b). The ids
    /// go stale as the permanents leave (a new object, CR 400.7).
    pub turned_face_down: Vec<ObjId>,
    /// Permanents that are flipped, copies of something else while
    /// double-faced, something other than their card under a face-down
    /// status, or that have transformed. An entry outlives its permanent
    /// until a cleanup step, for its last known information.
    pub face_statuses: Vec<FaceStatus>,
    /// Cards put into a library by a batch of simultaneous moves
    /// (`lookback`): the old id, the new, and whether on top. Cleared at
    /// cleanup; entries of earlier batches are told by the old id.
    pub placed_together: Vec<(ObjId, ObjId, bool)>,
    /// Room permanents on the battlefield (CR 709.5): priority looks for
    /// locked doors to unlock only when there are any.
    pub room_count: u32,
    /// Permanents on the battlefield that let their controller play from
    /// the top of the library or reveal it (`DefFlags::TOP_PLAY`):
    /// priority and the views look only when there are any.
    pub top_play_sources: u32,
    /// Permanents on the battlefield with a static ability reading the
    /// top card of a library (`DefFlags::TOP_STATIC`): the characteristics
    /// cache then keys on the library tops (`top_key`).
    pub top_static_sources: u32,
    /// Permanents on the battlefield with a static ability that gives
    /// spells and cards off the battlefield types
    /// (`Modification::OffBattlefieldToo`, `DefFlags::ZONE_TYPES`): 0 in
    /// almost every game, and then `base_characteristics` stays a plain
    /// copy of the printed values.
    pub zone_type_sources: u32,
    /// Permanents on the battlefield with a static ability that changes
    /// types, subtypes or colors (`DefFlags::TYPE_STATICS`): a permanent
    /// about to enter is then judged through the layers as it would exist
    /// on the battlefield (CR 614.12, `entering_characteristics`).
    pub type_static_sources: u32,
    /// Permanents on the battlefield with a static ability reading the
    /// cards their controller owns in exile (`DefFlags::EXILE_STATIC`):
    /// moves into and out of exile then bump the characteristics cache.
    pub exile_static_sources: u32,
    /// Permanents on the battlefield with a static ability reading the
    /// number of cards in a library (`DefFlags::LIBRARY_STATIC`): moves
    /// into and out of libraries then bump the characteristics cache.
    pub library_static_sources: u32,
    /// Permissions to play from the top of a library until end of turn
    /// (`Effect::TopPermission`), by player.
    pub top_grants: Vec<(PlayerId, crate::card::TopPlay)>,
    /// Permissions to cast spells from a graveyard until end of turn
    /// (`Effect::GraveCastTurn`): the player, the cards, the rider.
    pub grave_turn_grants: Vec<(PlayerId, crate::card::ObjFilter, crate::card::GraveRider)>,
    /// Spells being cast or on the stack that a permission to cast from a
    /// graveyard let be cast (`GrantedWay::Cast`, `Effect::GraveCastTurn`),
    /// with its rider: its cost is paid with the spell's, and a finality
    /// counter put on the permanent it becomes.
    pub grave_cast_spells: Vec<(ObjId, crate::card::GraveRider)>,
    /// Each player's starting life total (CR 103.4): the game's, or 20
    /// for a prepared position.
    pub starting_life: i32,
    /// Permanents on the battlefield with an activated ability another
    /// player may activate (`DefFlags::FOREIGN_ACTIVATED`): priority looks
    /// at other players' permanents only when there are any.
    pub foreign_activated_sources: u32,
    /// Battlefield permanents with a cast trigger "using mana produced by
    /// this" (`DefFlags::MANA_FROM_WATCH`): payment records its sources
    /// only then.
    pub mana_from_watchers: u32,
    /// Battlefield permanents whose abilities from the cards exiled with
    /// them may be activated only once each turn (`CardDef::granted_once`,
    /// Locus of Enlightenment): mana sources and payment check
    /// `GameState::once_granted` only then.
    pub granted_once_sources: u32,
    /// The permanents tapped for mana (or whose mana abilities were
    /// activated) while the last spell whose payment was recorded was
    /// paid for, with that spell (null while it is paid for); only while
    /// `mana_from_watchers` is nonzero. "Whenever you cast a permanent
    /// spell using mana produced by Tecutlan".
    pub cast_sources: Vec<(ObjId, ObjId)>,
    /// Keywords effects gave permanent spells until end of turn ("If that
    /// mana is spent on a creature spell, it gains haste until end of
    /// turn."), with each effect's source and controller: the permanent
    /// the spell becomes gets them as it enters. Cleared as the turn ends.
    /// The fifth field: for as long as the permanent is that object ("it
    /// gains haste", Hall of the Bandit Lord), not until end of turn. The
    /// last: an ability granted the same way (Thief of Existence's cast
    /// trigger: "If you do, Thief of Existence gains \"When this creature
    /// leaves the battlefield, ...\"").
    #[allow(clippy::type_complexity)]
    pub spell_grants: Vec<(
        ObjId,
        crate::card::KeywordSet,
        ObjId,
        PlayerId,
        bool,
        Option<crate::card::AbilityId>,
    )>,
    /// Sagas with chapter abilities on the battlefield (CR 714): the
    /// precombat main phase and state-based actions look for them only
    /// when there are any.
    pub saga_count: u32,
    /// Battlefield permanents with a player-level static ability
    /// (`AbilityDef::PlayerStatic`): land plays, player targeting, and
    /// casting look for them only when there are any.
    pub player_static_sources: u32,
    /// Player-level static abilities an effect has granted to a permanent
    /// ("he ... gains \"You may play lands from your graveyard\"", Nog,
    /// Ambitious Cadet), counted for good as each is granted (each also
    /// counts in `player_static_sources`): `player_statics_of` looks past
    /// printed abilities only while there are any.
    pub granted_player_statics: u32,
    /// State-triggered abilities an effect has granted to a permanent
    /// ("It gains \"When you don't control a legendary Vampire, exile
    /// this creature.\"", Olivia, Crimson Bride), counted for good as
    /// each is granted (each also counts in `state_trigger_sources`):
    /// `check_state_triggers` looks past printed abilities only while
    /// there are any (CR 603.8).
    pub granted_state_triggers: u32,
    /// Battlefield permanents with a permission to play exiled cards by a
    /// counter on them (`DefFlags::COUNTER_PLAY`): offers walk the exile
    /// zones for such cards only while there are any.
    pub counter_play_sources: u32,
    /// Spells on the stack to be exiled with a counter as they resolve,
    /// instead of going to the graveyard (`Effect::ExileWithCounter` with
    /// `on_resolve`, CR 608.2n).
    pub exile_on_resolve: Vec<(ObjId, crate::card::CounterKind)>,
    /// Spells to exile instead of putting them into the graveyard as they
    /// resolve, with a delayed trigger about the exiled card
    /// (`Effect::ExileOnResolve`, CR 608.2n).
    pub exile_then_on_resolve: Vec<ExileThenOnResolve>,
    /// What reversing the cast or activation under way takes, and those
    /// just reversed (CR 733.1).
    pub undo: crate::engine::undo::Undo,
    /// The spell whose cast began last, the card it was and the zone it was
    /// in, for the log of a cast undone.
    pub cast_origin: Option<(ObjId, ObjId, Zone)>,
    /// How many casts and activations have been undone (CR 733.1) this game.
    /// Nothing in the game reads it: the legality check (`engine/legality.rs`)
    /// compares it before and after an action.
    pub undone_actions: u32,
    /// The tops of the libraries as the cast, activation or special action
    /// under way began: a card that became one since is not revealed, and
    /// not to be looked at, until it is done (CR 401.5; `top_is_hidden`).
    pub tops_before: Option<TopsBefore>,
    /// Activated abilities granted to cards in exile, each with its card
    /// ("That nonland card gains \"Exile a card from your hand: ...
    /// Activate only during your turn and only if this card is
    /// exiled.\"", Q, Stacking the Deck): offered to the card's owner at
    /// priority while it stays exiled (a card leaving exile is a new
    /// object, CR 400.7, and its entries are dropped as others are added).
    pub exile_abilities: Vec<(ObjId, crate::card::AbilityId)>,
    /// Battlefield permanents, emblems and cards in graveyards whose static
    /// abilities work there with a static ability granting abilities, plus
    /// grants made this turn by effects: while nonzero, any permanent
    /// may have activated or triggered abilities its definition lacks.
    pub grant_sources: u32,
    /// Of `grant_sources`, those whose grant could be a triggered ability
    /// (`DefFlags::grants_triggers`): trigger detection reads them.
    pub trigger_grant_sources: u32,
    pub eot_grants: u32,
    /// Grants made with a duration longer than the turn ("until your next
    /// turn", "for as long as ..."): `eot_grants` starts each turn here.
    pub lasting_grants: u32,
    /// The duration a resolving `Effect::Lasting` gives the effects it
    /// creates in place of "until end of turn" (CR 611.2b).
    pub lasting: Option<crate::card::Lasting>,
    /// Effects whose duration is linked to an object
    /// (`Duration::linked`): while nonzero the state-based actions end
    /// those whose object left, untapped, or changed control.
    pub linked_durations: u32,
    /// Effects created "until end of combat" (`Duration::UntilEndOfCombat`)
    /// since the last combat phase ended: nonzero means the end of combat
    /// has some to expire.
    pub combat_durations: u32,
    pub mid: MidDecision,
    pub lki: IdMap<LastKnown>,
    /// What the resolving spell or ability has done so far, for "this
    /// way" (`ThisWayCond`); `None` outside a resolution, so zone changes
    /// then record nothing.
    pub this_way: Option<ThisWayLog>,
    /// The sacrifices and discards paid as costs of spells and abilities
    /// on the stack (CR 601.2h, 602.2b), keyed by the stack object: what
    /// "the sacrificed creature" refers to as it resolves.
    pub paid_costs: Vec<(ObjId, Vec<Moved>)>,
    /// Permanents exiled this turn as a craft cost's materials, as they
    /// were on the battlefield (`TriggerSpec::ExiledWhileCrafting`).
    pub craft_exiled: Vec<ObjId>,
    /// Spells being cast by a permanent's permission to cast the cards
    /// exiled with it that adds "by removing N counters from among
    /// creatures you control" (`PlayExiledMore::remove`), and N.
    pub exile_cast_costs: Vec<(ObjId, u8)>,
    /// Cards exiled by a permanent's ability for its linked ability's "the
    /// exiled card" (CR 607.2a), or until it leaves the battlefield (CR
    /// 610.3); see `Effect::ExileLinked`. Empty on most boards: zone
    /// changes check it only when it isn't.
    pub linked_exiles: Vec<LinkedExile>,
    /// The cards exiled face down that are still there, each with the spell
    /// or ability that exiled it, or itself: those one exiled are one pile
    /// (CR 406.4).
    pub exile_piles: Vec<(ObjId, ObjId)>,
    /// Emblems with a permission to play the cards exiled with the
    /// permanent that made them, each with that permanent (Tibalt, Cosmic
    /// Impostor). An emblem never leaves the command zone.
    pub play_emblems: Vec<(ObjId, ObjId)>,
    /// The cards delve exiled while paying for the spell being cast (CR
    /// 702.66a), linked to it once the payment is done ("each instant and
    /// sorcery card exiled with it", Murktide Regent, CR 607.2a). Empty
    /// except during a delve payment.
    pub delve_exiled: Vec<ObjId>,
    /// Melded permanents (CR 712.4a) and the other card that represents
    /// each, held out of every zone while melded (`Zone::PhasedOut`, as a
    /// merged permanent's components are); it goes where the permanent goes
    /// as it leaves the battlefield (CR 712.21). Empty on most boards:
    /// zone changes check it only when it isn't.
    pub melded: Vec<(ObjId, ObjId)>,
    /// Merged permanents (CR 730.2, mutate) and copies of them. Empty on
    /// most boards: zone changes, copies and the layers check it only
    /// when it isn't.
    pub merged: Vec<Merged>,
    /// The levels permanents have gained (CR 716.2b) and, marked `true`,
    /// those that are solved (CR 719.3b), each as the index in
    /// `CardDef::stages` of what a Class or Case with it is. "A level is a
    /// designation that any permanent can have": it stays with the
    /// permanent whatever it is a copy of or has merged with.
    pub designated: Vec<(ObjId, bool, u8)>,
    /// The unlocked doors (left, right) of permanents that were Rooms until
    /// a copy effect began or ended (CR 709.5c), for when one is a Room
    /// again. A Room's own are its definition's (`CardDef::doors`).
    pub doors_kept: Vec<(ObjId, [bool; 2])>,
    /// Merged permanents that have left the battlefield: the object the
    /// top card became and those its other components became (CR 730.3).
    /// An effect that finds the object the permanent became finds them
    /// all (`GameState::merged_siblings`). Kept while the top card's
    /// object exists off the battlefield.
    pub merged_left: Vec<(ObjId, SmallVec<[ObjId; 3]>)>,
    /// Set while a merged permanent's zone change is announced: its entry
    /// is gone, and its leaves-the-battlefield abilities from under the
    /// top card still trigger (CR 702.140e, 603.10a).
    pub merged_leaving: bool,
    /// The prepare spell each prepared permanent became prepared with
    /// (CR 722.3c): the copy in exile is of that spell, whatever the
    /// permanent becomes a copy of afterwards. Entries of permanents no
    /// longer prepared are dropped as one is added.
    pub prepared_spells: Vec<(ObjId, crate::card::CardRef)>,
    /// Copy effects with a duration ("becomes a copy of ... until end of
    /// turn"): the permanent, the definition and `except` it had before,
    /// the definition the copy gave it, and when it ends (with the
    /// player for "until your next turn").
    pub temp_copies: Vec<TempCopy>,
    /// Copy exceptions made over what already had some (CR 707.3): the
    /// copy effect's own definition and the `GameObject::except` of what
    /// it copied. An `except` with `EXCEPT_PAIR` set is a place here
    /// (`except_over`, `excepts`); one pair is kept once.
    pub except_pairs: Vec<(CardRef, CardRef)>,
    /// While an ability of a permanent whose card refers to "cards exiled
    /// with" it resolves (`CardDef::links_exile`): that permanent, so what
    /// the resolution exiles is linked to it (CR 607.2a).
    pub linking: Option<ObjId>,
    /// While an ability resolves that isn't one its source has of its own
    /// now: the source, the card the ability is printed on, and whether
    /// the source only had it from that card (`GameState::lent`), rather
    /// than before it became a copy of something else. What it exiles is
    /// linked to that card's abilities alone (CR 607.2a, 607.5).
    pub linking_for: Option<(ObjId, CardRef, bool)>,
    /// While "This ability can't cause the total number of +1/+0 counters
    /// on this creature to be greater than four." (Clockwork Swarm) puts
    /// its counters: the permanent, the kind and the most it may have.
    pub counter_cap: Option<(ObjId, crate::card::CounterKind, u32)>,
    /// The mana spent to cast each spell (CR 601.2h), keyed by the spell and then by the
    /// permanent it became ("if {B} was spent to cast it"). Kept until the
    /// turn ends, for intervening "if"s that resolve after the permanent
    /// left.
    pub spent_mana: Vec<(ObjId, SpentMana)>,
    /// The creatures tapped for convoke (CR 702.51a) to cast spells with
    /// convoke of their own, keyed by the spell and then by the permanent
    /// it became ("each creature that convoked it", CR 702.51c); kept
    /// until the turn ends.
    pub convoked: Vec<(ObjId, SmallVec<[ObjId; 4]>)>,
    /// The counters an untargeted distribution has chosen so far
    /// (`Effect::DistributeOne`), put at once by `Effect::DistributeFlush`.
    /// Empty outside one.
    pub distributing: Vec<(ObjId, CounterKind, u32)>,
    /// Abilities on the stack whose source had moved before they were put
    /// there but which can still find it: activated abilities whose own
    /// costs moved it ("{T}, Sacrifice this: draw a card at the beginning
    /// of the next upkeep", CR 400.7j), and triggered abilities about that
    /// move ("when this dies, return it", CR 400.7e). `Recipient::Source`
    /// follows it for these (`EffectCtx::source_left` is for a source gone
    /// in response).
    pub moved_source_known: Vec<ObjId>,
    /// When the keyword counters of a kind on a permanent were last added to
    /// (CR 613.7c: each of the kind then has that timestamp). One that
    /// entered with them isn't listed: they have its own timestamp.
    pub counter_stamps: Vec<(ObjId, crate::card::CounterKind, Timestamp)>,
    /// When each suspected permanent became suspected (CR 613.7, 701.60c).
    pub suspect_stamps: Vec<(ObjId, Timestamp)>,
    /// While a payment is being recorded, what it has spent so far.
    pub spending: Option<SpentMana>,
    /// While paying for a spell that convoke, improvise, delve or waterbend
    /// may help pay for: what they have paid so far. It passes through the
    /// mana pool but is no mana spent (CR 702.51a, 702.126a, 702.66a).
    pub helped: Option<crate::mana::ManaPool>,
    /// While paying for a spell that reads what convoked it
    /// (`CardDef::reads_convoked`), what may (`GameState::helper_sources`)
    /// and what has so far (CR 702.51c).
    pub convoking: Option<Box<Convoking>>,
    /// Battlefield permanents with a condition on the mana spent to cast
    /// the spell that triggers them (`DefFlags::watches_spent`): while
    /// nonzero, payment looks for what they want spent.
    pub spent_watchers: u32,
    /// Battlefield permanents with valiant (`DefFlags::has_valiant`):
    /// while nonzero, targeting records `targeted_by_controller`.
    pub valiant_watchers: u32,
    /// Battlefield permanents with `DefFlags::watches_player_targets`:
    /// while nonzero, targeting a player emits `Event::PlayerTargeted`.
    pub player_target_watchers: u32,
    /// Battlefield permanents with `DefFlags::denies_counters`: while
    /// nonzero, putting counters on a permanent checks for
    /// `Keyword::CantHaveCounters`.
    pub counter_deniers: u32,
    /// An "As this enters, choose ..." choice made early, while its own
    /// "enters with a counter for each creature of the chosen type"
    /// replacement was counting (CR 614.12: the choice comes first): the
    /// zone change uses it instead of asking again (Banner of Kinship).
    pub entering_chosen: Option<(ObjId, Chosen)>,
    /// Equipment state-based actions unattached this turn, and Auras they
    /// put into the graveyard because the host had left, with what each
    /// was attached to (CR 704.5m, 704.5n): "attach an Equipment that was attached
    /// to Zack Fair" after Zack Fair was sacrificed.
    pub unattached_from: Vec<(ObjId, ObjId)>,
    /// Who secretly chose for a permanent (`OBJ_SECRET_CHOICE`), who alone
    /// knows the choice and can reveal it (A Killer Among Us' ruling).
    pub secret_choosers: Vec<(ObjId, PlayerId)>,
    /// While a delayed trigger is matched against an event: its source and
    /// what its creator chose (`DelayedTrigger::chosen`); while an ability
    /// resolves whose source has become a copy of something else since, the
    /// source and what it chose for that ability. Read by `source_choice`.
    pub watch_chosen: Option<(ObjId, Chosen)>,
    /// How many times each object became tapped or had counters put on it
    /// this turn ("if it's the first time that creature has become tapped
    /// this turn", `Condition::FirstTime`), kept once some card in the pool
    /// asks (`CardPool::object_firsts`).
    pub object_events: Vec<(ObjId, crate::card::ObjEvent, u16)>,
    /// Permanents that became the target of a spell or ability their
    /// controller controlled this turn (valiant's "for the first time
    /// each turn"), recorded only while `valiant_watchers` is nonzero.
    pub targeted_by_controller: Vec<ObjId>,
    /// Objects that have become the target of a spell or ability this turn,
    /// kept while a card in the game asks whether one is the first
    /// (`CardPool::first_targets`).
    pub targeted_this_turn: Vec<ObjId>,
    /// The `CardPool::cast_snapshots` conditions that held as a permanent
    /// spell without one of its own was cast, by the spell and then the
    /// permanent it became.
    pub cast_held: Vec<(ObjId, u16)>,
    /// Delayed triggers about another object made once their source had
    /// left: the source and the ability. Only these find the card it became
    /// (CR 400.7j, 603.7c).
    pub delayed_after_move: Vec<(ObjId, AbilityId)>,
    /// Triggered abilities waiting to be put on the stack (CR 603.3).
    pub pending_triggers: Vec<PendingTrigger>,
    /// Delayed triggered abilities waiting for their event (CR 603.7).
    pub delayed_triggers: Vec<DelayedTrigger>,
    /// A permanent with a "When the chosen creature leaves the
    /// battlefield" trigger and the permanent its "choose a creature ..."
    /// chose (Zenos yae Galvus); empty in most games.
    pub chosen_links: Vec<(ObjId, ObjId)>,
    /// Paradigm spells that have resolved (CR 702.192a): their controller,
    /// the card, and the exiled card that is the source of the delayed
    /// trigger copying it (the copy is made even if that card has left
    /// exile).
    pub paradigms: Vec<(PlayerId, crate::card::CardRef, ObjId)>,
    /// Epic spells that have resolved (CR 702.50a): what each copy of one
    /// copies, its controller unable to cast spells for the rest of the
    /// game; empty in most games.
    pub epics: Vec<EpicSpell>,
    /// The copies epic made that are on the stack: each is a copy "except
    /// for its epic ability" (CR 702.50a), where any other copy of an
    /// epic spell has epic.
    pub epic_made: Vec<ObjId>,
    /// Battlefield objects whose definition has a triggered ability, so
    /// that events on trigger-free boards cost nothing to detect over.
    pub trigger_sources: u32,
    /// Set during a batch of simultaneous zone changes: the battlefield as
    /// it was before the batch (CR 603.10a).
    pub lookback: Option<Vec<Lookback>>,
    pub rng: ChaCha8Rng,
    pub next_timestamp: Timestamp,
    /// The first timestamp of the current event (CR 603.2c): a "one or
    /// more" trigger waiting with an earlier one triggered on an earlier
    /// event and isn't joined. Each effect of a resolution and each pass
    /// of state-based actions starts one.
    pub batch_from: Timestamp,
    /// The first timestamp of the damage being dealt at once (CR 510.2, one
    /// instruction, or damage instructions in a row): a "whenever this is
    /// dealt damage" or "deals damage" trigger waiting with a later one is
    /// about the same damage (`Engine::join_damage`).
    pub damage_from: Timestamp,
    /// The damage dealt so far in the damage being dealt at once to an
    /// object (`true`) or by it, where a "is dealt 3 or more damage" or
    /// "deals 4 or more damage" ability watches it
    /// (`Engine::damage_at_once`). Cleared as `damage_from` moves.
    pub damage_totals: Vec<(ObjId, bool, u32)>,
    /// Damage instructions in a row are being applied
    /// (`Engine::apply_effects`): the next one doesn't move `damage_from`.
    pub damage_run: bool,
    /// While damage is dealt at once and there is a shield for a limited
    /// amount (`Engine::limited_shield_up`): the damage
    /// still to be dealt, before anything applies to it. The shield's
    /// player chooses which damage it takes (CR 615.7), knowing the rest.
    pub damage_ahead: Vec<DamageAssignment>,
    /// The kind of the last instruction applied, when it is one that a
    /// card joins with "and" into one event ("create a Snake, a Wolf and
    /// an Elephant", "exile it and all Auras attached to it", "return up
    /// to two target cards"): the next instruction of the same kind
    /// continues its event (`apply_effect`). 0 for any other.
    pub batch_kind: u8,
    /// Enters-the-battlefield events of the instruction being applied,
    /// held until it is done: permanents one instruction puts onto the
    /// battlefield enter at once, and what triggers on one entering sees
    /// the others there (CR 603.6a; Valakut with six Mountains from
    /// Scapeshift). `None` outside an instruction.
    pub held_enters: Option<Vec<Event>>,
    /// The life totals from before life was paid for how a permanent
    /// enters ("you may pay 2 life"), while its event is held
    /// (`held_enters`): how the permanents entering with it enter is judged
    /// by these (the rulings of Abandoned Campground).
    pub entering_life: Vec<(PlayerId, i32)>,
    /// The objects entering the battlefield now, or put there or elsewhere
    /// by the same instruction, that may still be where they were: no
    /// choice made as one of them enters can move another (CR 614.13a),
    /// and cards milled or exiled from the top of a library then are the
    /// ones under them (CR 614.13c). An instruction drops what it added
    /// (`GameState::apply_effect`).
    pub entering: Vec<ObjId>,
    /// The permanents whose held enters events are happening now
    /// (`release_enters`): they entered at once, so none was on the
    /// battlefield as another of the cards left a graveyard (CR 603.10a).
    pub entered_at_once: Vec<ObjId>,
    /// The permanents that last entered at once, for a tie under the world
    /// rule (CR 704.5k), until state-based actions are checked. Kept only
    /// with a world card in the game (`CardPool::worlds`).
    pub worlds_at_once: Vec<ObjId>,
    /// The permanents that had the supertype world at the last check of
    /// state-based actions, each with the time it got it (CR 704.5k). Kept
    /// as `worlds_at_once` is.
    pub world_since: Vec<(ObjId, Timestamp)>,
    /// `next_timestamp` as of that check: what entered since has a later
    /// timestamp.
    pub worlds_judged: Timestamp,
    /// The permanents that have left the battlefield in the event now being
    /// carried out, for what lasts "until this leaves the battlefield"
    /// (`Engine::end_untils`). Empty between events.
    pub left_until: Vec<ObjId>,
    /// Set while each player does one thing (Show and Tell): the players
    /// act at once (CR 101.4), so the instructions inside go on
    /// holding what the others put onto the battlefield.
    pub held_keep: bool,
    /// Batched triggers ("one or more ... enter") whose condition must
    /// hold for every object of the batch ("if none of them were cast",
    /// `StaticCondition::NoManaSpent`) and failed for one: the ability, its
    /// source, and the batch's `batch_from`. Empty in most games.
    pub failed_batches: Vec<(crate::card::AbilityId, ObjId, Timestamp)>,
    pub flow: Flow,
    /// Set when a cleanup step must repeat (CR 514.3a).
    pub cleanup_repeat: bool,
    /// Set by a resolving "End the turn." (CR 724.1): once the resolution
    /// is over, the game skips to the cleanup step.
    pub end_turn: bool,
    /// The extra turns (by their place in `extra_turns`) whose untap step
    /// is skipped (Savor the Moment).
    pub skip_untap_extra: Vec<usize>,
    /// "Skip the untap step of that turn": this turn is such an extra
    /// turn, its untap step still to come.
    pub skip_untap_turn: bool,
    /// Extra turns to come (CR 500.7), the next last: each player takes
    /// them directly after the current turn, the most recently created
    /// first.
    pub extra_turns: Vec<PlayerId>,
    /// The extra turns (by their place in `extra_turns`) during which
    /// power-up abilities can't be activated (Kang the Conqueror).
    pub no_powerup_extra: Vec<usize>,
    /// "During that turn, power-up abilities can't be activated": this
    /// turn is such an extra turn.
    pub no_powerup_turn: bool,
    /// The extra turns (by their place in `extra_turns`) during which
    /// damage can't be prevented (Alchemist's Gambit).
    pub unpreventable_extra: Vec<usize>,
    /// "During that turn, damage can't be prevented": this turn is such
    /// an extra turn (CR 615.12).
    pub unpreventable_turn: bool,
    /// This turn is an extra turn (CR 500.7): "Medomai can't attack
    /// during extra turns." (`StaticCondition::ExtraTurn`).
    pub extra_turn_now: bool,
    /// The controller of the spell or ability whose effect is being
    /// applied: who puts counters it puts ("Whenever you put one or more
    /// +1/+1 counters on a creature", CR 122.6).
    pub effect_controller: Option<PlayerId>,
    /// While what is being done pays a cost, though instructions of an
    /// effect say how (`Effect::CumulativeUpkeepDo`): counters put so
    /// aren't put by an effect (Doubling Season's ruling).
    pub paying_cost: bool,
    /// Counters are being put by wither or infect damage, a result of the
    /// damage (CR 120.3d) and not of an effect ("if an effect would put
    /// one or more counters", Doubling Season; Selesnya Loft Gardens'
    /// ruling), though `effect_controller` says whose they are.
    pub damage_counters: bool,
    /// While a source with lifelink causes its controller to gain life
    /// (CR 702.15b): that source, for "Whenever a white instant or sorcery
    /// spell causes you to gain life" (`TriggerSpec::GainsLifeFrom`).
    pub life_source: Option<ObjId>,
    /// While damage dealt at the same time is being dealt (combat damage,
    /// CR 510.2; one instruction of a spell or ability): the life each
    /// lifelink source's damage gains its controller, gained once for the
    /// source's total when the damage is done (CR 120.3f, 702.15b).
    pub lifelink_batch: Option<Vec<(ObjId, PlayerId, u32)>>,
    /// While `lifelink_batch` is open: the -1/-1 counters damage from
    /// sources with wither or infect puts on each creature (CR 120.3d),
    /// with the first source's controller, put together when the damage is
    /// done.
    pub wither_batch: Vec<(ObjId, Option<PlayerId>, u32)>,
    /// While `lifelink_batch` is open: the permanents sacrificed instead of
    /// some of that damage (Dralnu, Lich Lord), whose abilities don't
    /// trigger on the rest of it.
    pub damage_sacrificed: Vec<ObjId>,
    /// The timestamp before anything triggered on that damage.
    pub damage_batch_from: Timestamp,
    /// While `lifelink_batch` is open: the damage's other results waiting
    /// for the rest of it.
    pub damage_results: DamageResults,
    /// One damage is being replaced, prevented and dealt: an instruction
    /// carried out now follows from that (CR 615.5), and doesn't end the
    /// damage being dealt at once (`Engine::settle_damage`).
    pub damage_open: bool,
    /// While `lifelink_batch` is open, from the first damage on, where
    /// something may replace or prevent some of it: every permanent as it
    /// was before any of it was dealt (CR 510.2). Counters put or removed
    /// for one source's damage (Phytohydra, Vigor, Phantom Tiger) come too
    /// late for what the others deal at the same time.
    pub damage_frozen: Vec<(ObjId, Characteristics)>,
    /// `characteristics` reads `damage_frozen`: damage dealt at once is
    /// being replaced, prevented or dealt.
    pub damage_judging: bool,
    /// While the results of damage dealt at once are replaced (CR 120.4c):
    /// the life they gain and lose, which changes all at once (CR 120.4d).
    pub life_results: Option<Vec<LifeResult>>,
    /// While a modular triggered ability puts its +1/+1 counters (CR
    /// 702.43a): what "If a modular triggered ability would put ..."
    /// (Zabaz, the Glimmerwasp) replaces.
    pub modular_putting: bool,
    /// While extra turns run: whose regular turn comes after them.
    pub resume_player: Option<PlayerId>,
    /// Additional phases added after the current phase (CR 500.8), each
    /// by the step that begins it (`BeginningOfCombat` or
    /// `PostcombatMain`, CR 505.1a), in the order they come.
    pub extra_phases: Vec<Step>,
    /// "Only land creatures can attack during that combat phase": the
    /// restrictions waiting each for its additional combat phase, the one with
    /// this many queued phases after it, and the one on the combat phase
    /// under way (CR 508.1c).
    pub pending_combat_attackers: Vec<(crate::card::ObjFilter, usize)>,
    pub combat_attackers: Option<crate::card::ObjFilter>,
    /// While additional phases run: the step the turn goes on with after
    /// them (what would have followed the phase they were added after).
    pub resume_step: Option<Step>,
    /// Combat phases begun this turn ("if it's the first combat phase of
    /// the turn").
    pub combats_this_turn: u8,
    /// End steps begun this turn ("if it's the first end step of the
    /// turn").
    pub end_steps_this_turn: u8,
    /// Upkeep steps begun this turn ("enchanted player's first upkeep
    /// each turn", Paradox Haze).
    pub upkeeps_this_turn: u8,
    /// Upkeep steps begun this game (`Duration::UntilEndOfYourNextUpkeep`).
    pub upkeeps_begun: u32,
    /// Whether a combat phase was skipped this turn (CR 506.8e).
    pub combat_skipped: bool,
    /// Steps and phases that effects skip (CR 500.11).
    pub step_skips: Vec<StepSkip>,
    /// Main phases begun this turn (World at War's "the second main
    /// phase").
    pub mains_this_turn: u8,
    /// World at War's phases to come "after the second main phase this
    /// turn", each by the anchor (`late_combat_anchor`) of its delayed
    /// trigger.
    pub late_combats: smallvec::SmallVec<[u32; 1]>,
    /// The same once queued in `extra_phases`: with how many queued phases
    /// come after its combat phase.
    pub late_combats_queued: smallvec::SmallVec<[(usize, u32); 1]>,
    /// World at Wars resolved this game: the last one's anchor.
    pub late_combat_count: u32,
    /// "Until your next upkeep, target permanent can't phase out.": the
    /// permanent and the player whose upkeep ends it.
    pub no_phase_out: smallvec::SmallVec<[(ObjId, PlayerId); 1]>,
    /// The untapped lands each player controlled as this turn began (Power
    /// Surge), counted before anything untaps.
    pub untapped_lands_at_start: [u16; 4],
    /// Attackers are being tapped as they're declared (CR 508.1f): "if it
    /// isn't being declared as an attacker" (Verity Circle).
    pub declaring_attackers: bool,
    /// The block event being emitted is the first of its declaration
    /// ("Whenever one or more creatures block", Tide of War).
    pub first_block_event: bool,
    /// The coins that came up heads in the last "Flip five coins."
    /// (`CountExpr::CoinsHeads`).
    pub coins_heads: u8,
    /// Additional steps added directly after the current step (CR
    /// 500.10), in the order they come.
    pub extra_steps: Vec<Step>,
    /// An additional beginning phase of only an upkeep step is under way
    /// ("additional upkeep steps after this phase"): the phase ends with
    /// that step.
    pub upkeep_phase: bool,
    pub result: Option<GameResult>,
    pub log: Vec<Event>,
    pub logging: bool,
    pub cache: DerivedCache,
    /// While a priority listing asks whether a card can be cast as one of
    /// its faces (a split half, an Adventure, a modal double-faced card's
    /// back): that card and face. Target legality judges the card, as a
    /// source, by the face's characteristics: the spell it would be (CR
    /// 709.3b, 715.3, 601.2a).
    pub casting_face: std::cell::Cell<Option<(ObjId, CardRef)>>,
    /// The card whose targets are being judged for a cast of it, while it
    /// isn't on the stack yet: as a source, it is the spell it would be and
    /// not an ability's (`source_is_spell`).
    pub judged_spell: std::cell::Cell<Option<ObjId>>,
    /// The player whose library's top card a priority listing is judging
    /// for a cast: what reads the revealed top card finds none, as while
    /// the cast is paid for (CR 401.5, 601.2a; `judge_top_gone`).
    pub top_leaving: std::cell::Cell<Option<PlayerId>>,
    /// Each player's untapped mana sources, keyed by (`cversion`,
    /// `tap_epoch`, turn): priority listings ask for them again and again
    /// with nothing changed.
    pub mana_cache: std::cell::RefCell<[(u64, u32, u32, ManaSources); 2]>,
    /// Bumped on every tap and untap (which leave `cversion` alone) of a
    /// permanent the first or second player controls, that player's: a
    /// tap changes only its controller's mana sources.
    pub tap_epoch: [u32; 2],
    /// The last decision's option list, emptied, for the next priority
    /// listing to fill (`Engine::step`); not part of the game.
    pub(crate) spare_options: Vec<crate::decision::Choice>,
}

impl GameState {
    pub fn num_players(&self) -> usize {
        self.players.len()
    }

    pub fn player(&self, p: PlayerId) -> &PlayerState {
        &self.players[p.index()]
    }

    pub fn player_mut(&mut self, p: PlayerId) -> &mut PlayerState {
        &mut self.players[p.index()]
    }

    /// The next player in turn order (CR 101.4).
    pub fn next_player(&self, p: PlayerId) -> PlayerId {
        PlayerId(u8::try_from((p.index() + 1) % self.num_players()).unwrap_or(0))
    }

    /// The single opponent in a two-player game.
    pub fn opponent(&self, p: PlayerId) -> PlayerId {
        self.next_player(p)
    }

    /// How many times `id` was declared as an attacker this turn.
    pub(crate) fn times_attacked(&self, id: ObjId) -> usize {
        self.attackers_this_turn
            .iter()
            .filter(|a| **a == id)
            .count()
    }

    /// Whether `id`, the `i`th of `attackers_this_turn`, is there earlier
    /// too: declared as an attacker in an earlier combat of the turn, and
    /// one creature for "attacked with two or more creatures this turn".
    #[inline]
    pub(crate) fn attacked_before(&self, i: usize, id: ObjId) -> bool {
        self.combats_this_turn > 1 && self.attackers_this_turn[..i].contains(&id)
    }

    /// A battle's protector (CR 310.9): a Siege's is its controller's
    /// opponent (CR 310.12a), another battle's its controller (CR
    /// 310.9a). With two players the choice is forced, and a change of
    /// control re-chooses it the same way (CR 310.11), so it is derived.
    pub fn protector(&self, id: ObjId) -> Option<PlayerId> {
        let o = self.objects.get(id)?;
        // Copiable values, not finished characteristics: a static
        // ability's condition asks this from inside the layer pass ("as
        // long as defending player controls ...", attacking a
        // planeswalker), and no effect makes a permanent a battle or a
        // Siege.
        let c = self.base_characteristics(o);
        if !c.is_battle() {
            return None;
        }
        Some(if c.has_subtype(crate::card::Subtype::SIEGE) {
            self.opponent(o.controller)
        } else {
            o.controller
        })
    }

    /// The turn log's count of one kind of event for `p` (`TurnLog::tally`).
    pub fn tallied(&self, kind: crate::card::TurnEvent, p: PlayerId) -> u32 {
        self.turn_log.tally[kind as usize][p.index().min(3)]
    }

    /// Whether `source` is a spell `you` cast this turn, or the permanent
    /// such a spell became, matching (`TurnCount::other` of spells cast):
    /// a spell as its cast was recorded, a permanent by its card's printed
    /// values with the types `you`'s spells are given (`add_zone_types_for`).
    /// A spell still being cast isn't among the spells cast yet (CR 601.2i),
    /// so there is nothing of its own to leave out while its costs are
    /// worked out (Thrasta, Tempest's Roar).
    fn own_cast(
        &self,
        you: PlayerId,
        source: ObjId,
        matches: impl Fn(&Characteristics, u32) -> bool,
    ) -> bool {
        if let Some(i) = self.cast_this_turn.iter().rposition(|r| r.spell == source) {
            let seen = self.cast_seen(i);
            return seen.caster == you && matches(&seen.chars, seen.mana_value);
        }
        self.objects
            .get(source)
            .or_else(|| self.lki.get(&source).map(|l| &l.object))
            .is_some_and(|o| {
                o.cast.cast_from().is_some()
                    && o.controller == you
                    && o.zone == Zone::Battlefield
                    && o.timestamp >= self.turn_started_at
                    && { matches(&self.spell_chars(o.def, you), self.mana_value(o)) }
            })
    }

    /// The spells cast this turn, in order, each as it last existed on the
    /// stack (CR 601.2i, 608.2h): its finished characteristics there (the
    /// type Leyline of Transformation gave it) and mana value (a spell cast
    /// transformed has its front face's, CR 712.8c; X counts, CR 202.3e).
    /// What every reader of spells cast this turn judges.
    pub fn casts_this_turn(&self) -> impl DoubleEndedIterator<Item = CastSeen> + '_ {
        (0..self.cast_this_turn.len()).map(|i| self.cast_seen(i))
    }

    /// `casts_this_turn`'s `i`th spell.
    pub fn cast_seen(&self, i: usize) -> CastSeen {
        let r = self.cast_this_turn[i];
        if !self.cast_as.is_empty()
            && let Some((_, chars, mv)) = self.cast_as.iter().find(|(j, ..)| usize::from(*j) == i)
        {
            return CastSeen {
                caster: r.caster,
                def: r.def,
                chars: *chars,
                mana_value: *mv,
            };
        }
        CastSeen {
            caster: r.caster,
            def: r.def,
            chars: self.printed(r.def),
            mana_value: self.pool.get(r.def).mana_cost.mana_value(),
        }
    }

    /// Whether `p`, casting `spell`, cast another spell with the same name
    /// earlier this turn.
    pub fn cast_its_name_before(&self, p: PlayerId, spell: ObjId) -> bool {
        let Some(at) = self.cast_this_turn.iter().rposition(|r| r.spell == spell) else {
            return false;
        };
        let name = self.cast_seen(at).chars.name;
        (0..at).any(|i| {
            let s = self.cast_seen(i);
            s.caster == p && self.pool.shares_name(s.chars.name, name)
        })
    }

    /// Records the spell `spell` of `cast_this_turn` as it is on the stack
    /// with characteristics `chars` (as it is cast, and again as it leaves
    /// the stack: CR 608.2h, the spell as it last existed there), in
    /// `cast_as` only where that differs from its card's printed values.
    pub fn note_cast_as(&mut self, spell: ObjId, chars: Characteristics) {
        let Some(i) = self.cast_this_turn.iter().rposition(|r| r.spell == spell) else {
            return;
        };
        let def = self.cast_this_turn[i].def;
        let mv = self.spell_mana_value(spell);
        let at = u16::try_from(i).unwrap_or(u16::MAX);
        let same = chars == self.printed(def) && mv == self.pool.get(def).mana_cost.mana_value();
        match (self.cast_as.iter().position(|(j, ..)| *j == at), same) {
            (Some(k), true) => {
                self.cast_as.remove(k);
            }
            (Some(k), false) => self.cast_as[k] = (at, chars, mv),
            (None, false) => self.cast_as.push((at, chars, mv)),
            (None, true) => {}
        }
    }

    /// What X adds to the mana value of `id` as a spell on the stack (CR
    /// 202.3e); 0 for anything else.
    pub fn stack_x_mana(&self, id: ObjId) -> u32 {
        if self.x_values.is_empty() {
            return 0;
        }
        match self.objects.get(id) {
            Some(o) if o.zone == Zone::Stack && o.ability.is_none() => {
                self.spell_mana_value(id).saturating_sub(self.mana_value(o))
            }
            _ => 0,
        }
    }

    /// A spell's mana value on the stack: `mana_value`, with X as chosen
    /// (CR 202.3e).
    pub fn spell_mana_value(&self, spell: ObjId) -> u32 {
        let Some(o) = self.objects.get(spell) else {
            return 0;
        };
        let mut mv = self.mana_value(o);
        let cost = &self.pool.get(o.def).mana_cost;
        if o.zone == Zone::Stack && cost.has_x() {
            let xs = cost
                .symbols()
                .iter()
                .filter(|s| **s == crate::mana::ManaSymbol::X)
                .count();
            mv += u32::try_from(xs).unwrap_or(1) * self.x_of(spell);
        }
        mv
    }

    /// The mana value of an object as it is, or as it last existed (CR
    /// 608.2h): of a spell, with X as chosen for it, also once it has left
    /// the stack (CR 202.3e). `None` for an object never known.
    pub fn mana_value_or_lki(&self, id: ObjId) -> Option<u32> {
        if self.objects.contains_key(id) {
            return Some(self.spell_mana_value(id));
        }
        self.lki.get(&id).map(|l| {
            let mut mv = self.mana_value(&l.object);
            let cost = &self.pool.get(l.object.def).mana_cost;
            if l.object.zone == Zone::Stack && cost.has_x() {
                mv += cost.mana_value_x(l.x) - cost.mana_value();
            }
            mv
        })
    }

    /// A filtered turn count (`TurnCount::filter`) of `p`'s events, or with
    /// none every player's, from the turn's list of the objects involved:
    /// attackers judged as they are or as they last existed, permanents as
    /// they entered, dead creatures as they last existed (CR 700.4), and
    /// spells as they were cast. The layer system judges attackers with
    /// the characteristics it has so far instead (`layers::attackers`).
    pub fn listed(
        &self,
        c: &crate::card::TurnCount,
        f: &crate::card::ObjFilter,
        p: Option<PlayerId>,
        you: PlayerId,
        source: ObjId,
    ) -> u32 {
        use crate::card::TurnEvent;
        let whose = |controller: PlayerId| p.is_none_or(|p| controller == p);
        let n = match c.kind {
            TurnEvent::Attacked | TurnEvent::CombatAttacked => self
                .attackers_this_turn
                .iter()
                .enumerate()
                // A creature that attacked in two combats counts once.
                .filter(|(i, id)| !self.attacked_before(*i, **id))
                .map(|(_, id)| id)
                // "attacked this combat": declared in the current combat,
                // still attacking or removed from combat since.
                .filter(|id| {
                    c.kind == TurnEvent::Attacked
                        || self
                            .combat
                            .as_ref()
                            .is_some_and(|cb| cb.attacker(**id).is_some() || cb.left.contains(*id))
                })
                .filter(|id| {
                    let (controller, ch) = match self.objects.get(**id) {
                        Some(o) => (o.controller, self.characteristics(**id)),
                        None => match self.lki.get(id) {
                            Some(l) => (l.object.controller, Some(l.characteristics)),
                            None => return false,
                        },
                    };
                    whose(controller)
                        && ch.is_some_and(|ch| f.matches(**id, controller, &ch, None, Some(you)))
                })
                .count(),
            // `Relation::Other` in the filter excludes the source.
            TurnEvent::Entered => self
                .entered_as
                .iter()
                .filter(|(controller, id, ch)| {
                    whose(*controller) && f.matches(*id, *controller, ch, Some(source), Some(you))
                })
                .count(),
            TurnEvent::Died => self
                .died_this_turn
                .iter()
                .filter(|(id, controller, ch, token)| {
                    whose(*controller)
                        && f.matches(*id, *controller, ch, None, Some(you))
                        // "for each creature put into your graveyard from
                        // the battlefield this turn" (Fresh Meat): owned
                        // by `you`, whoever controlled it (CR 404.1).
                        && (!f.status.you_own
                            || self.lki.get(id).map(|l| l.object.owner) == Some(you))
                        // "for each nontoken creature that died this turn"
                        // (Gadrak, the Crown-Scourge).
                        && f.status.token.is_none_or(|t| t == *token)
                })
                .count(),
            TurnEvent::Sacrificed => self
                .sacrificed_this_turn
                .iter()
                .filter(|(id, who, ch)| whose(*who) && f.matches(*id, *who, ch, None, Some(you)))
                .count(),
            TurnEvent::Cast => {
                // "a spell with mana value 4 or greater": the mana value
                // `matches_characteristics` leaves to the caller, the
                // spell's as it was on the stack (`casts_this_turn`).
                let matches = |c: &Characteristics, mv: u32| {
                    f.matches_characteristics(c)
                        && f.mana_value
                            .is_none_or(|(cmp, n)| cmp.holds(mv, u32::from(n)))
                };
                let n = self
                    .casts_this_turn()
                    .filter(|s| whose(s.caster) && matches(&s.chars, s.mana_value))
                    .count();
                // "Another": the source's own cast (as a spell, or as the
                // permanent it became) is not counted.
                n.saturating_sub(usize::from(c.other && self.own_cast(you, source, matches)))
            }
            _ => 0,
        };
        u32::try_from(n).unwrap_or(u32::MAX)
    }

    /// A turn count (`TurnCount`) of `p`'s events alone, for `you` about
    /// `source`.
    fn turn_count_of(
        &self,
        c: &crate::card::TurnCount,
        p: PlayerId,
        you: PlayerId,
        source: ObjId,
    ) -> u32 {
        if let Some(f) = &c.filter {
            return self.listed(c, f, Some(p), you, source);
        }
        if !c.types.is_empty() {
            let had = self.turn_log.types[c.kind as usize][p.index().min(3)];
            return u32::from(had.intersects(c.types));
        }
        let n = self.tallied(c.kind, p);
        // "Another": the source's own event this turn is not counted.
        let own = c.other
            && match c.kind {
                crate::card::TurnEvent::CreatureEntered => {
                    self.creatures_entered.contains(&(p, source))
                }
                crate::card::TurnEvent::Cast => self.own_cast(p, source, |_, _| true),
                _ => false,
            };
        n.saturating_sub(u32::from(own))
    }

    /// What a turn count (`TurnCount`) counts, for `you` about `source`:
    /// your events, the opponents who had one or more, or every player's.
    pub fn turn_count(&self, c: &crate::card::TurnCount, you: PlayerId, source: ObjId) -> u32 {
        use crate::card::TurnWho;
        match c.who {
            TurnWho::You => self.turn_count_of(c, you, you, source),
            TurnWho::Opponent => {
                let n = self
                    .players_in_game()
                    .filter(|p| *p != you && self.turn_count_of(c, *p, you, source) > 0)
                    .count();
                u32::try_from(n).unwrap_or(u32::MAX)
            }
            TurnWho::Anyone if c.filter.is_some() => {
                let f = c.filter.as_deref().expect("a filter");
                self.listed(c, f, None, you, source)
            }
            TurnWho::Anyone if !c.types.is_empty() => {
                let had = self.turn_log.types[c.kind as usize]
                    .iter()
                    .fold(crate::card::TypeSet::EMPTY, |a, t| a.union(*t));
                u32::from(had.intersects(c.types))
            }
            TurnWho::Anyone => {
                let n = self.turn_log.tally[c.kind as usize]
                    .iter()
                    .fold(0u32, |a, n| a.saturating_add(*n));
                // "for each other spell cast this turn" (Storm Entity): not
                // the source's own cast.
                let own = c.other
                    && c.kind == crate::card::TurnEvent::Cast
                    && self.own_cast(you, source, |_, _| true);
                n.saturating_sub(u32::from(own))
            }
            TurnWho::Opponents => self
                .players_in_game()
                .filter(|p| *p != you)
                .fold(0u32, |a, p| {
                    a.saturating_add(self.turn_count_of(c, p, you, source))
                }),
        }
    }

    /// Whether a turn count compared with `n` holds for `you` about
    /// `source` (`StaticCondition::Happened`): for `TurnWho::Opponent`,
    /// for any one opponent.
    pub fn turn_count_holds(
        &self,
        c: &crate::card::TurnCount,
        cmp: crate::card::Cmp,
        n: u32,
        you: PlayerId,
        source: ObjId,
    ) -> bool {
        match c.who {
            crate::card::TurnWho::Opponent => self
                .players_in_game()
                .any(|p| p != you && cmp.holds(self.turn_count_of(c, p, you, source), n)),
            _ => cmp.holds(self.turn_count(c, you, source), n),
        }
    }

    /// The names an object has (CR 201.2, 709.5): a Room permanent's are
    /// its unlocked doors' (none with both locked), a Room card elsewhere
    /// has both halves' names, anything else its definition's name.
    pub fn room_names(&self, id: ObjId) -> smallvec::SmallVec<[&str; 2]> {
        let Some(o) = self.objects.get(id) else {
            return smallvec::SmallVec::new();
        };
        let def = self.pool.get(o.def);
        let Some(doors) = def.doors.as_deref() else {
            return smallvec::smallvec![def.name.as_str()];
        };
        let open = if o.zone == Zone::Battlefield {
            doors.unlocked(o.def)
        } else {
            [true, true]
        };
        [doors.left, doors.right]
            .into_iter()
            .zip(open)
            .filter(|(_, u)| *u)
            .map(|(d, _)| self.pool.get(d).name.as_str())
            .collect()
    }

    /// The different names among unlocked doors of Rooms `p` controls
    /// (Promising Stairs).
    /// "you own a card named Hedron Alignment in exile, in your hand, in
    /// your graveyard, and on the battlefield": `p` owns a card (not a
    /// token) with `source`'s printed name in each zone; a face-down
    /// exiled card has no name.
    pub fn owns_named_everywhere(&self, p: PlayerId, source: ObjId) -> bool {
        let Some(s) = self.objects.get(source) else {
            return false;
        };
        let name = &self.pool.get(s.def).name;
        let named = |id: &ObjId| {
            let o = &self.objects[*id];
            o.kind != ObjKind::Token && o.owner == p && self.name_of(*id) == name.as_str()
        };
        let pl = self.player(p);
        pl.exile
            .iter()
            .any(|id| !self.objects[*id].exiled_face_down() && named(id))
            && pl.hand.iter().any(named)
            && pl.graveyard.iter().any(named)
            && self.battlefield.iter().any(named)
    }

    pub fn unlocked_door_names(&self, p: PlayerId) -> usize {
        if self.room_count == 0 {
            return 0;
        }
        let mut names: Vec<&str> = Vec::new();
        for id in &self.battlefield {
            let o = &self.objects[*id];
            if o.controller != p || self.pool.get(o.def).doors.is_none() {
                continue;
            }
            for n in self.room_names(*id) {
                if !names.contains(&n) {
                    names.push(n);
                }
            }
        }
        names.len()
    }

    /// Unlocked doors among Rooms `p` controls (CR 709.5j).
    pub fn unlocked_doors(&self, p: PlayerId) -> u32 {
        if self.room_count == 0 {
            return 0;
        }
        self.battlefield
            .iter()
            .filter_map(|id| {
                let o = &self.objects[*id];
                (o.controller == p).then_some(())?;
                let doors = self.pool.get(o.def).doors.as_deref()?;
                Some(u32::from(doors.unlocked(o.def)[0]) + u32::from(doors.unlocked(o.def)[1]))
            })
            .sum()
    }

    pub fn obj(&self, id: ObjId) -> Option<&GameObject> {
        self.objects.get(id)
    }

    pub fn def_of(&self, id: ObjId) -> Option<&CardDef> {
        self.objects.get(id).map(|o| self.pool.get(o.def))
    }

    pub fn name_of(&self, id: ObjId) -> &str {
        let Some(o) = self.objects.get(id) else {
            return "?";
        };
        // "... named Legitimate Businessperson" (`Modification::SetName`).
        if self.renamed
            && o.zone == Zone::Battlefield
            && let Some(n) = self.characteristics(id).map(|c| c.name)
            && n != self.pool.def_name(o.def)
        {
            // A face-down permanent has none (CR 708.2a): what it is
            // shown as.
            if n != crate::card::NameId::NONE {
                return self.pool.name_text(n);
            }
        }
        // An ability of a copy that kept its own name is listed under it
        // (CR 707.9b).
        if let Some(a) = o.ability
            && let Some(source) = self
                .objects
                .get(a.source)
                .filter(|o| o.zone == Zone::Battlefield)
                .or_else(|| self.lki.get(&a.source).map(|l| &l.object))
            && source.except.is_some()
            && source.def == o.def
        {
            return self.obj_name(source);
        }
        self.obj_name(o)
    }

    /// The name `id` has now, or last had (CR 201.2, 608.2h): a copy's own
    /// if it kept it (CR 707.9b), or the one an effect gave it. Compare it
    /// with `CardPool::shares_name`; `NameId::NONE` for an object without
    /// a name.
    pub fn current_name(&self, id: ObjId) -> crate::card::NameId {
        self.characteristics_or_lki(id)
            .map_or(crate::card::NameId::NONE, |c| c.name)
    }

    /// The name of an object with characteristics `c`, for "with the same
    /// name": `None` for an object without one, as a face-down object is
    /// (CR 708.2) unless an effect names it.
    pub fn name_key(&self, c: &Characteristics) -> Option<crate::card::NameId> {
        (c.name != crate::card::NameId::NONE).then_some(c.name)
    }

    /// An object's name: its definition's, or, for a copy whose exception
    /// keeps its own name ("except his name is Absorbing Man", CR 707.9b),
    /// the name of the card whose copy effect made it.
    pub fn obj_name(&self, o: &GameObject) -> &str {
        for x in self.excepts(o.except) {
            let xd = self.pool.get(x);
            if xd.copy_except.as_ref().is_some_and(|c| c.own_name) {
                return xd.name.as_str();
            }
        }
        self.pool.get(o.def).name.as_str()
    }

    /// The definitions whose copy exceptions `except` stands for
    /// (`GameObject::except`), the latest copy effect's first.
    #[inline]
    pub fn excepts(&self, except: Option<CardRef>) -> impl Iterator<Item = CardRef> + '_ {
        let mut next = except;
        std::iter::from_fn(move || {
            let x = next.take()?;
            if x.0 & EXCEPT_PAIR == 0 {
                return Some(x);
            }
            let (own, under) = self.except_pairs[(x.0 & !EXCEPT_PAIR) as usize];
            next = Some(under);
            Some(own)
        })
    }

    /// Whether any of `except`'s copy exceptions is as `test` says.
    pub(crate) fn any_except(
        &self,
        except: Option<CardRef>,
        test: impl Fn(&crate::card::CopyExcept) -> bool,
    ) -> bool {
        self.excepts(except)
            .any(|x| self.pool.get(x).copy_except.as_ref().is_some_and(&test))
    }

    /// The `except` of a copy made with `own`'s exceptions of an object
    /// with `copied`'s: both, `own`'s applied last (CR 707.3, 707.9b).
    pub(crate) fn except_over(
        &mut self,
        own: Option<CardRef>,
        copied: Option<CardRef>,
    ) -> Option<CardRef> {
        let (Some(own), Some(under)) = (own, copied) else {
            return own.or(copied);
        };
        // The same exceptions again change nothing, unless they add an
        // ability: the copy then has it twice.
        if self.excepts(copied).next() == Some(own)
            && self.pool.get(own).except_ability_ids.is_empty()
        {
            return copied;
        }
        let pair = (own, under);
        let i = self.except_pairs.iter().position(|e| *e == pair);
        let i = i.unwrap_or_else(|| {
            self.except_pairs.push(pair);
            self.except_pairs.len() - 1
        });
        Some(CardRef(
            EXCEPT_PAIR | u32::try_from(i).expect("few copy exceptions"),
        ))
    }

    pub fn tick(&mut self) -> Timestamp {
        let t = self.next_timestamp;
        self.next_timestamp += 1;
        t
    }

    pub fn bump(&mut self) {
        self.version += 1;
    }

    /// Combat status changed: refresh characteristics only if a static
    /// ability on the battlefield looks at attacking or blocking. A
    /// toughness may be among them (Gaea's Liege), so state-based actions
    /// look again (CR 704.3).
    pub fn combat_bump(&mut self) {
        self.version += 1;
        if self
            .battlefield
            .iter()
            .any(|id| self.pool.get(self.objects[*id].def).combat_static)
        {
            self.cversion += 1;
            self.sba_dirty = true;
        }
    }

    /// A change that can alter derived characteristics (see `cversion`).
    pub fn cbump(&mut self) {
        self.version += 1;
        self.cversion += 1;
        self.sba_dirty = true;
    }

    /// A change to something off the board that a static ability may read
    /// (the turn, a graveyard, a link to an exiled card): characteristics
    /// change with it only if the layer pass that filled the cache read
    /// something off the board (`layers::read_off_board`). A pass that
    /// read only the board (the permanents, the emblems and the stored
    /// effects, every change to which is a `cbump`) would give the same
    /// answer again, so the cache stays. The lists of mana sources, which
    /// read more than characteristics, are still worked out again.
    ///
    /// Unlike `cbump` it leaves `sba_dirty` alone: a caller whose change
    /// can alter a toughness, a type or what an Aura may enchant pairs it
    /// with `sba_touch`.
    pub fn off_board_bump(&mut self) {
        self.version += 1;
        let current = matches!(&*self.cache.0.borrow(),
            Some((v, _)) if *v & !verify::VERIFY_KEY == self.cversion);
        if current && self.cache.7.get() && self.top_static_sources == 0 {
            for e in &mut self.tap_epoch {
                *e = e.wrapping_add(1);
            }
        } else {
            self.cversion += 1;
        }
    }

    /// A change a state-based action may act on that does not alter
    /// characteristics (damage, life, a draw from an empty library).
    pub fn sba_touch(&mut self) {
        self.sba_dirty = true;
    }

    /// The counters of `kind` on the permanent that created `token` (CR
    /// 607.2), 0 once it has left.
    pub fn maker_counters(&self, token: ObjId, kind: crate::card::CounterKind) -> u32 {
        self.token_makers
            .iter()
            .find(|(t, _)| *t == token)
            .and_then(|(_, maker)| self.objects.get(*maker))
            .filter(|o| o.zone == Zone::Battlefield)
            .map_or(0, |o| o.counters(kind))
    }

    /// Remember that `maker` created `token`, if the token's text names it.
    pub(crate) fn note_maker(&mut self, token: ObjId, maker: ObjId) {
        if self
            .objects
            .get(token)
            .is_some_and(|o| self.names_maker(o.def))
        {
            self.token_makers.push((token, maker));
            self.cbump();
        }
    }

    /// `to` is now a copy of `of`: if that is a token whose text names its
    /// maker, so does the copy's.
    pub(crate) fn copy_maker(&mut self, of: ObjId, to: ObjId) {
        if let Some((_, maker)) = self.token_makers.iter().find(|(t, _)| *t == of).copied() {
            self.token_makers.retain(|(t, _)| *t != to);
            self.token_makers.push((to, maker));
            self.cbump();
        }
    }

    fn names_maker(&self, def: CardRef) -> bool {
        self.pool.get(def).ability_ids.iter().any(|a| {
            matches!(self.pool.ability(*a), crate::card::AbilityDef::Static(s)
            if s.parts.iter().any(|p| matches!(p, crate::card::Modification::CdaPt {
                count: crate::card::CountExpr::MakerCounters(_),
                ..
            })))
        })
    }

    /// X of a spell on the stack (CR 107.3), or as it last existed there
    /// once it has left (CR 608.2h); 0 if none was chosen.
    pub fn x_of(&self, spell: ObjId) -> u32 {
        match self.x_values.iter().find(|(id, _)| *id == spell) {
            Some((_, x)) => *x,
            None if self.objects.contains_key(spell) => 0,
            None => self.lki.get(&spell).map_or(0, |l| l.x),
        }
    }

    /// The division a stack object announced (CR 601.2d); empty if none.
    pub fn division_of(&self, id: ObjId) -> Vec<u32> {
        if self.divisions.is_empty() {
            return Vec::new();
        }
        self.divisions
            .iter()
            .find(|(s, _)| *s == id)
            .map(|(_, d)| d.clone())
            .unwrap_or_default()
    }

    /// Record an event: triggered abilities that watch it trigger (CR 603.2),
    /// then it is logged.
    pub fn emit(&mut self, event: Event) {
        if let Some(held) = &mut self.held_enters
            && matches!(
                event,
                Event::ZoneChange {
                    to: Zone::Battlefield,
                    ..
                }
            )
        {
            held.push(event);
            return;
        }
        self.settle_entering_control(std::slice::from_ref(&event));
        self.emit_now(event);
    }

    /// A permanent's static ability applies from the moment it enters (CR
    /// 611.3b), so an Aura that gives control of what it enchants has given
    /// it before anything triggers on its entering (CR 603.6a; Hypnotic
    /// Siren).
    fn settle_entering_control(&mut self, events: &[Event]) {
        if self.control_sources > 0
            && events.iter().any(|e| {
                matches!(e, Event::ZoneChange { new, to: Zone::Battlefield, .. }
                if self.objects.get(*new).is_some_and(|o| {
                    o.zone == Zone::Battlefield && self.flags_of(o).has_control_static()
                }))
            })
        {
            self.sync_control();
        }
    }

    /// The next thing the same instruction does is an event of its own:
    /// what entered before it has entered, and "whenever one or more ..."
    /// triggers for each (cards manifested one at a time, CR 701.40e).
    pub(crate) fn next_event(&mut self) {
        if !self.held_keep {
            self.release_enters();
        }
        self.batch_from = self.next_timestamp;
    }

    /// The held enters-the-battlefield events happen now
    /// (`GameState::held_enters`); holding goes on if it was on.
    pub fn release_enters(&mut self) {
        let Some(held) = self.held_enters.as_mut() else {
            return;
        };
        if held.is_empty() {
            return;
        }
        let events = std::mem::take(held);
        self.entering_life.clear();
        if events.len() > 1 && self.pool.timestamps_matter {
            self.order_entered(&events);
        }
        self.settle_entering_control(&events);
        if events.len() > 1 {
            self.entered_at_once = events
                .iter()
                .filter_map(|e| match e {
                    Event::ZoneChange { new, .. } => Some(*new),
                    _ => None,
                })
                .collect();
            if self.pool.worlds {
                self.worlds_at_once.clone_from(&self.entered_at_once);
            }
        }
        for e in events {
            self.emit_now(e);
        }
        self.entered_at_once.clear();
    }

    /// The most common color among all permanents and those tied for it
    /// (Barrin's Unmaking): none if no permanent has a color.
    #[must_use]
    pub fn most_common_colors(&self) -> crate::mana::ColorSet {
        let mut n = [0u32; 5];
        for id in &self.battlefield {
            if let Some(c) = self.characteristics(*id) {
                for (k, color) in crate::mana::Color::ALL.iter().enumerate() {
                    n[k] += u32::from(c.colors.contains(*color));
                }
            }
        }
        let most = n.iter().copied().max().unwrap_or(0).max(1);
        crate::mana::ColorSet::of(
            crate::mana::Color::ALL
                .iter()
                .enumerate()
                .filter(|(k, _)| n[*k] == most)
                .map(|(_, c)| *c),
        )
    }

    /// Whether `event` puts a face-down permanent whose card has a
    /// triggered ability into a graveyard, where it is that card ("When
    /// Kozilek is put into a graveyard from anywhere", CR 603.6c).
    pub(crate) fn face_down_card_triggers(&self, event: &Event) -> bool {
        matches!(event, Event::ZoneChange { new, def, to: Zone::Graveyard, .. }
            if self.pool.is_face_down(*def)
                && self.objects.get(*new).is_some_and(|o| self.pool.get(o.def).has_triggers()))
    }

    fn emit_now(&mut self, event: Event) {
        // CR 702.131b, 702.195a: the tenth permanent gives the city's
        // blessing as it enters, before what that triggers is judged
        // (Bifur, Melodic Rider's rulings).
        if self.mark_sources > 0
            && matches!(
                event,
                Event::ZoneChange {
                    to: Zone::Battlefield,
                    ..
                }
            )
        {
            self.count_designations();
        }
        // Cheap test first: nothing on the battlefield (or just leaving it)
        // can have a triggered ability on most boards.
        let may_trigger = event.watch_bit() != 0
            && (self.trigger_sources > 0
                || self.graveyard_trigger_cards > 0
                || self.exile_works_cards > 0
                || self.lookback.is_some()
                || self.trigger_grants_exist())
            || ((!self.delayed_triggers.is_empty()
                || self.suspended_count > 0
                || self.refining)
                && matches!(event, Event::StepBegin { .. }))
            // "Whenever a creature blocks this turn": a delayed trigger
            // may watch any event (rare: only while one waits).
            || (!self.delayed_triggers.is_empty() && event.watch_bit() != 0)
            // An emblem's triggered abilities (CR 114.4); emblems are rare.
            || (!self.emblems.is_empty() && event.watch_bit() != 0)
            || matches!(&event, Event::ZoneChange { def, .. } if self.pool.get(*def).has_triggers())
            || self.face_down_card_triggers(&event)
            // "When you cycle this card": the card itself watches.
            || matches!(&event, Event::Cycled { def, .. } if self.pool.get(*def).has_triggers())
            // "When you cast this spell": the spell itself watches.
            || matches!(&event, Event::Cast { def, .. } if self.pool.get(*def).may_watch(&event));
        if may_trigger {
            self.detect_triggers(&event);
        }
        // The monarch's, the initiative's, speed's, and the Ring's own
        // triggered abilities, once any of them exists.
        if self.desig.live {
            self.designation_triggers(&event);
        }
        if self.logging {
            self.log.push(event);
        }
    }

    /// The object `id` is now, following zone changes (CR 400.7), if it
    /// still exists.
    pub fn current_object(&self, mut id: ObjId) -> Option<ObjId> {
        for _ in 0..8 {
            if self.objects.contains_key(id) {
                return Some(id);
            }
            id = self.lki.get(&id)?.moved_to?;
        }
        None
    }

    /// The counters on `id`, as it last existed if it has left (CR 608.2h).
    fn counters_or_had(&self, id: ObjId, kind: crate::card::CounterKind) -> u32 {
        self.objects
            .get(id)
            .or_else(|| self.lki.get(&id).map(|l| &l.object))
            .map_or(0, |o| o.counters(kind))
    }

    /// Whether the card `id` was has, since it first moved, been moved
    /// on out of a graveyard or exile (CR 400.7): a creature that died
    /// and was returned, not a card exiled from the graveyard as a cost.
    pub fn left_graveyard_since(&self, id: ObjId) -> bool {
        let Some(mut at) = self.lki.get(&id).and_then(|l| l.moved_to) else {
            return false;
        };
        for _ in 0..8 {
            if self.objects.contains_key(at) {
                return false;
            }
            let Some(l) = self.lki.get(&at) else {
                return false;
            };
            if matches!(l.object.zone, Zone::Graveyard | Zone::Exile) {
                return true;
            }
            let Some(next) = l.moved_to else {
                return false;
            };
            at = next;
        }
        false
    }

    /// Like `current_object`, but a move out of a graveyard or exile
    /// breaks the trail (CR 400.7): "exile this, then return it" finds the
    /// exiled card and "when this dies, return it" the card in the
    /// graveyard, but not that card once it has moved again.
    pub fn current_object_from_battlefield(&self, mut id: ObjId) -> Option<ObjId> {
        for _ in 0..8 {
            if self.objects.contains_key(id) {
                return Some(id);
            }
            let l = self.lki.get(&id)?;
            if matches!(l.object.zone, Zone::Graveyard | Zone::Exile) {
                return None;
            }
            id = l.moved_to?;
        }
        None
    }

    /// CR 701.27g: a double-faced permanent on the battlefield with its
    /// back face up ("transformed permanent"). Not a modal one played by
    /// its back face: "modal double-faced permanents can't enter
    /// transformed, even if they enter with their back faces up"
    /// (Corruption of Towashi's ruling, 2023-04-14).
    pub fn is_transformed(&self, id: ObjId, o: &GameObject) -> bool {
        o.zone == Zone::Battlefield && {
            let d = self.pool.get(o.card);
            d.layout == crate::card::Layout::Transform
                && match self.face_status(id) {
                    // A copy of something else, its own card's back up.
                    Some(s) if s.copy => s.back_up,
                    _ => d.faces.first() == Some(&self.pool.unchanged_text(o.def)),
                }
        }
    }

    /// The status `id` keeps beside its definition, if it has any.
    pub fn face_status(&self, id: ObjId) -> Option<&FaceStatus> {
        self.face_statuses.iter().find(|s| s.obj == id)
    }

    /// What the face-down permanent `id` would be face up (CR 708.8,
    /// 708.10): the card it is, or what it copies.
    pub fn face_up_def(&self, id: ObjId) -> crate::card::CardRef {
        let v = self.face_up_values(id);
        self.shown_half(id, v.def)
    }

    /// The copiable values the face-down permanent `id` has once it is
    /// turned face up, but for its flipped status.
    pub fn face_up_values(&self, id: ObjId) -> Copiable {
        self.face_status(id)
            .and_then(|s| s.under)
            .unwrap_or_else(|| {
                let card = self.objects[id].card;
                Copiable {
                    // CR 709.5d: a Room put there with neither half cast has
                    // neither unlocked.
                    def: match self.pool.get(card).doors.as_deref() {
                        Some(d) if d.root == card => d.none,
                        _ => card,
                    },
                    except: None,
                    sized: TokenSize::PRINTED,
                }
            })
    }

    /// `def` as the permanent `id` shows it: a flip card's flipped half if
    /// `id` is flipped, whatever made it that card (CR 110.5c, 707.3).
    pub fn shown_half(&self, id: ObjId, def: crate::card::CardRef) -> crate::card::CardRef {
        let whole = self.pool.unchanged_text(def);
        if self.pool.flip_card(whole).is_some() {
            return def;
        }
        let d = self.pool.get(whole);
        match d.faces.first() {
            Some(half)
                if d.layout == crate::card::Layout::Flip
                    && self.face_status(id).is_some_and(|s| s.flipped) =>
            {
                *half
            }
            _ => def,
        }
    }

    /// `f` with "with the same name as another creature you control"
    /// (`ObjFilter::name_like` relative to the source) filled in with the
    /// names those permanents have now (CR 201.2a). None, nothing matches.
    pub(crate) fn with_names_of_others(
        &self,
        f: &crate::card::ObjFilter,
        source: ObjId,
        you: PlayerId,
    ) -> crate::card::ObjFilter {
        let mut g = f.clone();
        if let Some(alt) = &f.or {
            g.or = Some(Box::new(self.with_names_of_others(alt, source, you)));
        }
        let Some(like) = g
            .name_like
            .take_if(|l| l.relation == crate::card::Relation::Other)
        else {
            return g;
        };
        let mut names = self.battlefield.iter().filter_map(|x| {
            let c = self.characteristics(*x)?;
            (like.matches(*x, self.objects[*x].controller, &c, Some(source), Some(you))
                && self.status_ok(&like, *x))
            .then(|| self.name_key(&c))
            .flatten()
            .filter(|n| !self.pool.name_text(*n).is_empty())
        });
        g.set_named(
            Some((names.next().unwrap_or(crate::card::NameId::NONE), true)),
            &self.pool,
        );
        for n in names {
            g.named_kin.push(n);
            g.named_kin.extend_from_slice(self.pool.name_kin(n));
        }
        g
    }

    /// Name of an object, including one that has left the game.
    pub fn name_of_or_lki(&self, id: ObjId) -> &str {
        let def = self
            .objects
            .get(id)
            .map(|o| o.def)
            .or_else(|| self.lki.get(&id).map(|l| l.object.def));
        def.map_or("?", |d| self.pool.get(d).name.as_str())
    }

    /// Targets a stack object needs: a spell's cast targets (of its chosen
    /// mode) or an ability's.
    pub fn targets_of(&self, id: ObjId) -> &[TargetSpec] {
        // CR 702.47a: a spliced spell has the spliced cards' targets too.
        if !self.splices.is_empty()
            && let Some(s) = self.splices.iter().find(|s| s.spell == id)
        {
            return &s.targets;
        }
        self.objects
            .get(id)
            .map_or(&[], |o| targets_in(&self.pool, o))
    }

    /// What the targets of `id`, on the stack, may be changed to
    /// (`new_target_specs`), those of text spliced onto it among them (CR
    /// 702.47c).
    pub(crate) fn new_targets_of(&self, id: ObjId) -> Vec<TargetSpec> {
        if self.splices.iter().any(|s| s.spell == id) {
            return self.targets_of(id).to_vec();
        }
        self.objects
            .get(id)
            .map_or_else(Vec::new, |o| new_target_specs(&self.pool, o))
    }

    /// The modes a stack object chooses among: a modal spell's, or a modal
    /// triggered ability's.
    pub fn modes_of(&self, id: ObjId) -> Option<&[crate::card::Mode]> {
        let o = self.objects.get(id)?;
        if let Some(a) = o.ability {
            return match self.pool.ability(a.ability).effects() {
                [crate::card::Effect::Modes(modes)] => Some(modes),
                _ => None,
            };
        }
        self.pool.get(o.def).modes()
    }

    /// Whether mode `mode` of `id` is the entwined set of every mode (CR
    /// 702.42a): the last mode, a combined one. A "choose one" spell with
    /// entwine has its two modes and then both; a "choose two" spell has
    /// its pairs and then every mode (Kaya's Guile).
    pub fn is_entwined_mode(&self, id: ObjId, mode: u8) -> bool {
        self.modes_of(id).is_some_and(|m| {
            usize::from(mode) + 1 == m.len() && m[usize::from(mode)].split.is_some()
        })
    }

    /// Whether mode `i` of `source`'s ability can't be chosen again: a
    /// "choose one that hasn't been chosen [this turn]" mode already
    /// chosen (`Mode::once`).
    pub fn mode_used(
        &self,
        source: ObjId,
        ability: crate::card::AbilityId,
        i: usize,
        m: &crate::card::Mode,
    ) -> bool {
        m.once != crate::card::ModeOnce::Any
            && self
                .modes_chosen
                .iter()
                .any(|e| e.0 == source && e.1 == ability && usize::from(e.2) == i)
    }

    /// How many modes were chosen for stack object `id` (CR 700.2: "the
    /// number of times you chose a mode for that spell"): the parts of its
    /// chosen set, a mode chosen more than once counted each time; 0 for an
    /// object with no modes, or with the empty set ("choose up to ...").
    pub fn modes_chosen_of(&self, id: ObjId) -> usize {
        let Some(o) = self.objects.get(id) else {
            return 0;
        };
        let Some(m) = self
            .modes_of(id)
            .and_then(|ms| ms.get(usize::from(o.cast.mode())))
        else {
            return 0;
        };
        if m.effects.is_empty() && m.targets.is_empty() {
            return 0;
        }
        1 + usize::from(m.split.is_some()) + usize::from(m.split2.is_some()) + m.more.len()
    }

    /// For the chosen "both" mode (CR 700.2): from which effect, and
    /// which target, the second mode's part starts.
    pub fn mode_split_of(&self, id: ObjId) -> Option<(usize, usize)> {
        let o = self.objects.get(id)?;
        let m = self.modes_of(id)?.get(usize::from(o.cast.mode()))?;
        m.split.map(|(e, t)| (usize::from(e), usize::from(t)))
    }

    /// `mode_split_of`, with a spree mode's third part too (CR
    /// 702.172a): where each part after the first starts.
    pub fn mode_splits_of(&self, id: ObjId) -> SmallVec<[(usize, usize); 2]> {
        let mut out = SmallVec::new();
        let Some(o) = self.objects.get(id) else {
            return out;
        };
        let Some(m) = self
            .modes_of(id)
            .and_then(|ms| ms.get(usize::from(o.cast.mode())))
        else {
            // A fused split spell: the right half's part (CR 702.102d).
            if let Some((e, t)) = self.pool.get(o.def).fused {
                out.push((usize::from(e), usize::from(t)));
            }
            return out;
        };
        for (e, t) in m
            .split
            .into_iter()
            .chain(m.split2)
            .chain(m.more.iter().copied())
        {
            out.push((usize::from(e), usize::from(t)));
        }
        out
    }

    /// Effects a stack object applies on resolution.
    pub fn effects_of(&self, id: ObjId) -> &[crate::card::Effect] {
        self.objects
            .get(id)
            .map_or(&[], |o| effects_in(&self.pool, o))
    }

    /// The precomputed flags of an object's definition, including what a
    /// copy effect's exceptions add (CR 707.9b).
    /// Whether `o` counts as legendary for the legend rule's count: its
    /// definition is, or a copy exception makes it so ("except it's
    /// legendary", CR 707.9b).
    pub fn legend_of(&self, o: &GameObject) -> bool {
        self.pool.get(o.def).is_legendary() || self.any_except(o.except, |c| c.legendary)
    }

    pub fn flags_of(&self, o: &GameObject) -> crate::card::DefFlags {
        let f = self.pool.get(o.def).flags();
        let f = self
            .excepts(o.except)
            .fold(f, |f, x| f.union(self.pool.get(x).except_flags));
        if o.marks & OBJ_MERGED != 0 {
            return f.union(self.merged_flags_of(o));
        }
        f
    }

    /// A merged permanent's (or a copy of one's) components' flags (CR
    /// 702.140e): `o` found by its place in `objects`; nothing for an
    /// object no longer there (see `merged_flags`).
    #[cold]
    #[inline(never)]
    fn merged_flags_of(&self, o: &GameObject) -> crate::card::DefFlags {
        self.merged
            .iter()
            .find(|m| self.objects.get(m.perm).is_some_and(|x| std::ptr::eq(x, o)))
            .map_or_else(crate::card::DefFlags::default, |m| m.flags)
    }

    /// The rules marks (ascend, daybound) of permanent `o`: its
    /// definition's, and those of a merged permanent's components (CR
    /// 702.140e).
    pub(crate) fn marks_of(&self, o: &GameObject) -> crate::card::Marks {
        let marks = self.pool.get(o.def).marks;
        if o.marks & OBJ_MERGED == 0 {
            return marks;
        }
        self.merged
            .iter()
            .find(|m| self.objects.get(m.perm).is_some_and(|x| std::ptr::eq(x, o)))
            .filter(|m| m.top == o.def)
            .map_or(marks, |m| {
                m.defs
                    .iter()
                    .fold(marks, |k, d| k.union(self.pool.get(*d).marks))
            })
    }

    /// `merged_flags_of` by id: an object just taken out of `objects` as
    /// it moves (its entry not yet gone).
    pub fn merged_flags(&self, id: ObjId) -> crate::card::DefFlags {
        self.merged
            .iter()
            .find(|m| m.perm == id)
            .map_or_else(crate::card::DefFlags::default, |m| m.flags)
    }

    /// Whether an object's triggered abilities (printed or added by a copy
    /// exception) could see `event`, by event kind.
    pub fn may_watch(&self, def: CardRef, except: Option<CardRef>, event: &Event) -> bool {
        self.may_watch_bit(def, except, event.watch_bit())
    }

    /// The permanents whose definitions have a triggered ability
    /// (`DefFlags::watches`), in battlefield order. Trigger detection reads
    /// these, not the whole battlefield, for each event: making thousands
    /// of tokens beside thousands of creatures was quadratic otherwise.
    /// The list is rebuilt after `count_sources` sees such a permanent
    /// arrive, leave or change definition; debug builds check it.
    pub(crate) fn watching_permanents(&self) -> std::cell::Ref<'_, [ObjId]> {
        let watching = |id: &ObjId| self.flags_of(&self.objects[*id]).watches();
        {
            let mut list = self.cache.8.borrow_mut();
            if !list.0 {
                list.1.clear();
                list.1
                    .extend(self.battlefield.iter().copied().filter(watching));
                list.0 = true;
            }
        }
        let list = self.cache.8.borrow();
        debug_assert!(
            list.1
                .iter()
                .eq(self.battlefield.iter().filter(|id| watching(id))),
            "the list of permanents with triggered abilities is out of date"
        );
        std::cell::Ref::map(list, |l| l.1.as_slice())
    }

    /// A permanent with a triggered ability arrived, left or changed
    /// (`watching_permanents`).
    pub(crate) fn watching_changed(&self) {
        self.cache.8.borrow_mut().0 = false;
    }

    /// `may_watch` for an event's `Event::watch_bit`, worked out once.
    #[inline]
    pub fn may_watch_bit(&self, def: CardRef, except: Option<CardRef>, bit: u32) -> bool {
        self.pool.get(def).may_watch_bit(bit, false)
            || self
                .excepts(except)
                .any(|x| self.pool.get(x).may_watch_bit(bit, true))
    }

    /// Whether a "can't" effect of this kind is in force (CR 614.17).
    pub fn rule_in_force(&self, kind: RuleKind) -> bool {
        let both = matches!(kind, RuleKind::NoDraw | RuleKind::NoLifeGain);
        self.rules.iter().any(|r| r.kind == kind)
            || self.static_in_play(StaticKinds::RULE)
                && self.player_statics().any(|(_, k)| {
                    k == crate::card::PlayerStaticKind::Rule(kind)
                        || both
                            && k == crate::card::PlayerStaticKind::Rule(RuleKind::NoDrawOrLifeGain)
                })
    }

    /// Whether a player-level "can't" for `players` (relative to its
    /// source `src`, controlled by `who`) applies to `p`.
    pub(crate) fn rule_players_include(
        &self,
        players: crate::card::RulePlayers,
        who: PlayerId,
        src: ObjId,
        p: PlayerId,
    ) -> bool {
        match players {
            crate::card::RulePlayers::Each => true,
            crate::card::RulePlayers::You => who == p,
            crate::card::RulePlayers::Opponents => who != p,
            crate::card::RulePlayers::Enchanted => self.attached_player_of(src) == Some(p),
            crate::card::RulePlayers::AttackedYou => {
                who != p && self.attacked_this_turn.contains(&(p, who))
            }
        }
    }

    /// Whether the permanent `id`, as it is or last was, came under `p`'s
    /// control this turn, `p`'s own: it entered under it or they gained
    /// control of it (Erg Raiders's ruling).
    pub fn came_under_control_this_turn(&self, id: ObjId, p: PlayerId) -> bool {
        let mut changes = self.control_changes.iter().filter(|c| c.0 == id).peekable();
        match changes.peek().copied() {
            Some(&(_, first, old, _)) => (first == p && !old) || changes.any(|c| c.3 == p),
            None => self
                .objects
                .get(id)
                .or_else(|| self.lki.get(&id).map(|l| &l.object))
                .is_some_and(|o| o.controller == p && !o.controlled_since_turn_start),
        }
    }

    /// Whether `p` can't gain life (CR 119.7): "Players can't gain
    /// life.", "Your opponents can't gain life [this turn].", "Enchanted
    /// player can't gain life."
    pub fn cant_gain_life(&self, p: PlayerId) -> bool {
        self.rule_in_force(RuleKind::NoLifeGain)
            || !self.player_rules.is_empty()
                && (self.player_rule(p, PlayerRuleKind::CantGainLife)
                    || self.player_rule(p, PlayerRuleKind::CantGainLifeForGame)
                    || self.player_rule(p, PlayerRuleKind::GainsNoLife))
            || self.player_static_sources > 0
                && self.player_statics_of().any(|(who, kind, src)| {
                    matches!(kind, crate::card::PlayerStaticKind::CantGainLife(ps)
                        if self.rule_players_include(ps, who, src, p))
                })
    }

    /// Whether `p` can't draw a card now (CR 121.1): "Players can't draw
    /// cards.", or a "can't draw more than one card each turn" once they
    /// have drawn one.
    pub fn cant_draw(&self, p: PlayerId) -> bool {
        self.cant_draw_all(p, 1)
    }

    /// Whether `p` can't draw all of `n` cards now, so can't choose to
    /// (CR 121.3; "if the draws are optional, the player can't choose to
    /// draw, even if they could draw one card this way", Narset, Parter of
    /// Veils' ruling). An empty library doesn't matter.
    pub fn cant_draw_all(&self, p: PlayerId, n: u32) -> bool {
        self.rule_in_force(RuleKind::NoDraw)
            || self.player_static_sources > 0
                && self
                    .tallied(crate::card::TurnEvent::Drew, p)
                    .saturating_add(n.max(1))
                    > 1
                && self.player_statics_of().any(|(who, kind, src)| {
                    matches!(kind, crate::card::PlayerStaticKind::DrawLimit(ps)
                        if self.rule_players_include(ps, who, src, p))
                })
    }

    /// The permanent whose static ability skips `p`'s `step` (CR 500.11): "Skip
    /// your draw step.", "Players skip their upkeep steps."
    pub fn step_skipped_by(&self, p: PlayerId, step: crate::turn::Step) -> Option<ObjId> {
        if !self.static_in_play(StaticKinds::SKIP_STEP) {
            return None;
        }
        self.player_statics_of()
            .find(|(who, kind, src)| {
                matches!(kind, crate::card::PlayerStaticKind::SkipStep { players, step: s }
                    if *s == step && self.rule_players_include(*players, *who, *src, p))
            })
            .map(|(_, _, src)| src)
    }

    /// Whether `p` may cast no more spells this turn: "Each player can't
    /// cast more than one spell each turn." once they have cast one, or
    /// "Your opponents can't cast spells during your turn." (CR 101.2).
    pub fn cast_forbidden(&self, p: PlayerId) -> bool {
        !self.player_rules.is_empty()
            && (self.player_rule(p, PlayerRuleKind::CantCastSpells)
                || self.player_rule(p, PlayerRuleKind::CantCastOrLoyalty))
            // CR 702.50a: "For the rest of the game, you can't cast spells."
            || !self.epics.is_empty() && self.epics.iter().any(|e| e.controller == p)
            || !self.cast_caps.is_empty()
                && self
                    .cast_caps
                    .iter()
                    .any(|(q, n)| *q == p && self.tallied(crate::card::TurnEvent::Cast, p) >= *n)
            || self.player_static_sources > 0
                && (self.cant_cast_spells(p)
                    || self.static_in_play(StaticKinds::CAST_LIMIT)
                        && self.cast_limited(p))
    }

    /// `cast_forbidden`, by a static ability that counts spells or attacks.
    #[cold]
    #[inline(never)]
    fn cast_limited(&self, p: PlayerId) -> bool {
        self.tallied(crate::card::TurnEvent::Cast, p) >= 1
                        && self.player_statics_of().any(|(who, kind, src)| {
                            matches!(kind, crate::card::PlayerStaticKind::CastLimit(ps)
                            if self.rule_players_include(ps, who, src, p))
                        })
                    // Fires of Invention: on its controller's own turn, two
                    // spells at most.
                    || self.player_statics_of().any(|(who, kind, _)| {
                        who == p
                            && kind == crate::card::PlayerStaticKind::OwnTurnTwoSpells
                            && (self.active_player != p
                                || self.tallied(crate::card::TurnEvent::Cast, p) >= 2)
                    })
                    // Angelic Arbiter.
                    || self.tallied(crate::card::TurnEvent::Attacked, p) >= 1
                        && self.player_statics_of().any(|(who, kind, _)| {
                            who != p && kind == crate::card::PlayerStaticKind::AttackersCantCast
                        })
    }

    /// Who makes `p`'s choices and decisions now (CR 723.5): the player
    /// controlling them this turn (the latest such effect, CR 723.1a), or
    /// `p`.
    pub fn decider(&self, p: PlayerId) -> PlayerId {
        if self.player_control.is_empty() {
            return p;
        }
        // CR 506.1: the combat phase's steps.
        let combat = matches!(
            self.step,
            Step::BeginningOfCombat
                | Step::DeclareAttackers
                | Step::DeclareBlockers
                | Step::FirstStrikeDamage
                | Step::CombatDamage
                | Step::EndOfCombat
        );
        self.player_control
            .iter()
            .rev()
            .find(|c| {
                c.controlled == p
                    && c.turn == Some(self.turn_number)
                    && (!c.combat_only || combat && c.combat == self.combats_this_turn)
            })
            .map_or(p, |c| c.controller)
    }

    /// CR 723.4: whether another player makes `p`'s choices now, so
    /// `p`'s cards outside the game (the sideboard) are hidden from the
    /// one choosing: "If an effect instructs that player to choose a card
    /// from outside the game, you can't have that player choose any card"
    /// (Mindslaver's rulings). One emptiness check in nearly every game.
    pub fn outside_hidden(&self, p: PlayerId) -> bool {
        !self.player_control.is_empty() && self.decider(p) != p
    }

    /// 'The "legend rule" doesn't apply to Spiders you control.' (CR
    /// 704.5j): permanent `id` matches such an ability's filter.
    pub fn legend_rule_exempt(&self, id: ObjId) -> bool {
        self.static_in_play(StaticKinds::NO_LEGEND_RULE) && {
            let Some(o) = self.objects.get(id) else {
                return false;
            };
            self.player_statics_of().any(|(who, kind, src)| {
                let crate::card::PlayerStaticKind::NoLegendRuleFor { filter } = kind else {
                    return false;
                };
                self.characteristics(id).is_some_and(|c| {
                    self.pool
                        .filter(filter)
                        .matches(id, o.controller, &c, Some(src), Some(who))
                })
            })
        }
    }

    pub fn legend_rule_off(&self, p: PlayerId) -> bool {
        !self.player_rules.is_empty() && self.player_rule(p, PlayerRuleKind::NoLegendRule)
            || self.static_in_play(StaticKinds::NO_LEGEND_RULE)
                && self.player_statics().any(|(who, kind)| {
                    matches!(kind, crate::card::PlayerStaticKind::NoLegendRule { yours }
                        if !yours || who == p)
                })
    }

    /// Whether `p` can't play cards from their hand, and whether they
    /// can't cast spells from anywhere else (`PlayerStaticKind::PlayFrom`).
    pub fn play_from_bans(&self, p: PlayerId) -> (bool, bool) {
        let (mut hand, mut other) = (false, false);
        if self.player_static_sources > 0 {
            for (who, kind, src) in self.player_statics_of() {
                if let crate::card::PlayerStaticKind::PlayFrom { players, hand: h } = kind
                    && self.rule_players_include(players, who, src, p)
                {
                    if h {
                        hand = true;
                    } else {
                        other = true;
                    }
                }
            }
        }
        (hand, other)
    }

    /// Whether card `id` is in `p`'s own hand, "your hand": a card `p` may
    /// play from another player's (Sen Triplets, Silent-Blade Oni) is
    /// "anywhere other than your hand".
    pub(crate) fn in_own_hand(&self, id: ObjId, p: PlayerId) -> bool {
        self.objects
            .get(id)
            .is_some_and(|o| o.zone == Zone::Hand && o.owner == p)
    }

    /// Whether `p` can't cast card `id` from the zone it's in
    /// (`play_from_bans`).
    pub fn play_from_banned(&self, id: ObjId, p: PlayerId) -> bool {
        self.player_static_sources > 0 && self.objects.contains_key(id) && {
            let (hand, other) = self.play_from_bans(p);
            if self.in_own_hand(id, p) { hand } else { other }
        }
    }

    /// Whether `p` can't play lands: "You can't play lands." (CR 305.1).
    pub fn lands_banned(&self, p: PlayerId) -> bool {
        self.static_in_play(StaticKinds::LANDS_BANNED)
            && self.player_statics_of().any(|(who, kind, src)| match kind {
                crate::card::PlayerStaticKind::CantPlayLands(ps) => {
                    self.rule_players_include(ps, who, src, p)
                }
                crate::card::PlayerStaticKind::NoMoreThanYou => {
                    p != who && self.controls_more(p, who, crate::card::CardType::Land)
                }
                _ => false,
            })
    }

    /// Whether `p` controls more permanents of type `t` than `than`.
    fn controls_more(&self, p: PlayerId, than: PlayerId, t: crate::card::CardType) -> bool {
        let n = |q| {
            self.permanents_of(q)
                .filter(|id| {
                    self.characteristics(*id)
                        .is_some_and(|c| c.types.contains(t))
                })
                .count()
        };
        n(p) > n(than)
    }

    /// Whether face-down permanent `id` can't be turned face up now (CR
    /// 702.37e): an Aura's "As long as enchanted creature is face down, it
    /// can't be turned face up.", or "Permanents your opponents control
    /// can't be turned face up during your turn."
    pub fn face_up_banned(&self, id: ObjId) -> bool {
        self.player_static_sources > 0 && {
            let ctl = self.objects.get(id).map(|o| o.controller);
            self.player_statics_of().any(|(who, kind, src)| match kind {
                crate::card::PlayerStaticKind::FaceUpBan(crate::card::FaceUpBan::Enchanted) => {
                    self.objects.get(src).and_then(|s| s.attached_to) == Some(id)
                }
                crate::card::PlayerStaticKind::FaceUpBan(
                    crate::card::FaceUpBan::OpponentsYourTurn,
                ) => self.active_player == who && ctl.is_some_and(|c| c != who),
                _ => false,
            })
        }
    }

    /// The state an attack ban's filter asks of `attacker`, for the ban's
    /// controller `who`: "Each creature that's enchanted by an Aura you
    /// control can't attack you" (Eriette of the Charmed Apple).
    fn attack_ban_status_ok(
        &self,
        f: &crate::card::ObjFilter,
        attacker: ObjId,
        who: PlayerId,
    ) -> bool {
        if !f.needs_state() {
            return true;
        }
        if !f.status.aura_yours {
            return self.status_ok(f, attacker);
        }
        let mut g = f.clone();
        g.status.aura_yours = false;
        g.status.enchanted = None;
        self.status_ok(&g, attacker) && self.enchanted_by_aura_of(attacker, who)
    }

    /// Whether an Aura `p` controls is attached to `id` (CR 303.4).
    pub fn enchanted_by_aura_of(&self, id: ObjId, p: PlayerId) -> bool {
        self.battlefield.iter().any(|a| {
            self.objects[*a].attached_to == Some(id)
                && self.objects[*a].controller == p
                && self
                    .characteristics(*a)
                    .is_some_and(|c| c.has_subtype(crate::card::Subtype::AURA))
        })
    }

    /// Whether `attacker` can't attack `at` (a player or a planeswalker):
    /// "Creatures with flying can't attack you [or planeswalkers you
    /// control]." (CR 508.1c).
    pub fn attack_banned(&self, attacker: ObjId, at: Target) -> bool {
        // "can't attack its owner": only under another's control.
        if let Target::Player(p) = at
            && self
                .objects
                .get(attacker)
                .is_some_and(|o| o.owner == p && o.controller != p)
            && self.characteristics(attacker).is_some_and(|c| {
                c.abilities.iter().any(|a| {
                    matches!(
                        self.pool.ability(*a),
                        crate::card::AbilityDef::CantAttackOwner
                    )
                })
            })
        {
            return true;
        }
        // "Each opponent who cast a spell this turn can't attack with
        // creatures." (Angelic Arbiter).
        if self.player_static_sources > 0
            && let Some(a) = self.objects.get(attacker)
            && self.tallied(crate::card::TurnEvent::Cast, a.controller) >= 1
            && self.player_statics_of().any(|(who, kind, _)| {
                who != a.controller && kind == crate::card::PlayerStaticKind::CastersCantAttack
            })
        {
            return true;
        }
        // "Until your next turn, creatures can't attack you."
        if !self.attack_you_bans.is_empty()
            && let Target::Player(p) = at
            && self.attack_you_bans.contains(&p)
        {
            return true;
        }
        if (!self.attack_bans.is_empty() || !self.attack_bans_until.is_empty())
            && let Some(a) = self.objects.get(attacker)
        {
            // "They can't attack this turn" (Peace in Our Time): the pair
            // (p, p) bans every attack, a battle's too.
            if self.attack_bans.contains(&(a.controller, a.controller)) {
                return true;
            }
            let protected = match at {
                Target::Player(p) => Some(p),
                Target::Object(pw) => self
                    .objects
                    .get(pw)
                    .filter(|_| {
                        self.characteristics(pw)
                            .is_some_and(|c| c.is_planeswalker())
                    })
                    .map(|o| o.controller),
            };
            if protected.is_some_and(|q| {
                let pair = (a.controller, q);
                self.attack_bans.contains(&pair) || self.attack_bans_until.contains(&pair)
            }) {
                return true;
            }
        }
        self.player_static_sources > 0 && {
            let Some(a) = self.objects.get(attacker) else {
                return false;
            };
            let Some(c) = self.characteristics(attacker) else {
                return false;
            };
            self.player_statics_of().any(|(who, kind, src)| {
                let crate::card::PlayerStaticKind::CantAttackYou {
                    attackers,
                    planeswalkers,
                    block_only: false,
                    anyone,
                    ..
                } = kind
                else {
                    return false;
                };
                let protected = anyone
                    || match at {
                        Target::Player(p) => p == who,
                        Target::Object(pw) => {
                            planeswalkers
                                && self.objects.get(pw).is_some_and(|o| o.controller == who)
                                && self
                                    .characteristics(pw)
                                    .is_some_and(|pc| pc.is_planeswalker())
                        }
                    };
                // "Creatures of the chosen color without flying can't
                // attack you." (Teferi's Moat): the color the source chose.
                let f = self.pool.filter(attackers);
                // "Creatures with power greater than the number of cards
                // in your hand can't attack." (Ensnaring Bridge): the count
                // is the source's controller's, as the attack is declared.
                let f = &*if f.status.bound.is_some() {
                    self.source_filter(f, Some(src), None)
                } else {
                    self.with_source_chosen_filter(f, src)
                };
                protected
                    && f.matches(attacker, a.controller, &c, Some(src), Some(who))
                    && self.attack_ban_status_ok(f, attacker, who)
            })
        }
    }

    /// Whether `blocker` can't block `attacker` by a player's static
    /// ability: "Creatures with flying can't attack you or block creatures
    /// you control." (Storm, Windrider; CR 509.1b).
    pub fn block_banned(&self, blocker: ObjId, attacker: ObjId) -> bool {
        self.player_static_sources > 0 && {
            let (Some(b), Some(a)) = (self.objects.get(blocker), self.objects.get(attacker)) else {
                return false;
            };
            let Some(c) = self.characteristics(blocker) else {
                return false;
            };
            self.player_statics_of().any(|(who, kind, src)| {
                let crate::card::PlayerStaticKind::CantAttackYou {
                    attackers,
                    block_yours: true,
                    ..
                } = kind
                else {
                    return false;
                };
                let f = self.pool.filter(attackers);
                // "Creatures with power less than this creature's power"
                // (Champion of Lambholt): filled in from the source.
                let f = &*if f.same.is_some() || f.status.bound.is_some() {
                    self.source_filter(f, Some(src), None)
                } else {
                    std::borrow::Cow::Borrowed(f)
                };
                a.controller == who
                    && f.matches(blocker, b.controller, &c, Some(src), Some(who))
                    && self.attack_ban_status_ok(f, blocker, who)
            })
        }
    }

    /// Whether no more than one creature can attack (with `block`, block)
    /// each combat (`PlayerStaticKind::CombatantLimit`, Silent Arbiter); `usize::MAX`
    /// without one.
    pub fn combatant_limit(&self, block: bool) -> usize {
        self.combatant_limit_of(|_, b, you| b == block && !you)
    }

    /// How many times `source` dealt combat damage to a player this turn.
    pub fn combat_hits(&self, source: ObjId) -> usize {
        self.combat_hits_this_turn
            .iter()
            .filter(|s| **s == source)
            .count()
    }

    /// The most creatures that can attack the defending player
    /// (`CombatantLimit` with `you`, Crawlspace: not those attacking their
    /// planeswalkers or battles).
    pub fn attack_player_limit(&self, defender: PlayerId) -> usize {
        self.combatant_limit_of(|p, _, you| you && p == defender)
    }

    fn combatant_limit_of(&self, about: impl Fn(PlayerId, bool, bool) -> bool) -> usize {
        if self.player_static_sources == 0 {
            return usize::MAX;
        }
        self.player_statics()
            .filter_map(|(p, kind)| match kind {
                crate::card::PlayerStaticKind::CombatantLimit { block, most, you }
                    if about(p, block, you) =>
                {
                    Some(usize::from(most))
                }
                _ => None,
            })
            .min()
            .unwrap_or(usize::MAX)
    }

    /// Whether no more than one creature can attack the planeswalker `pw`
    /// each combat (`PlayerStaticKind::OneAttackerPerPlaneswalker`, Tomik,
    /// Orzhov Lawmage).
    pub fn one_attacker_limit(&self, pw: ObjId) -> bool {
        self.player_static_sources > 0
            && self.objects.get(pw).is_some_and(|o| {
                self.characteristics(pw)
                    .is_some_and(|c| c.is_planeswalker())
                    && self.player_statics_of().any(|(who, kind, src)| {
                        (who == o.controller
                            && kind == crate::card::PlayerStaticKind::OneAttackerPerPlaneswalker)
                            // "No more than one creature can attack The
                            // Eternal Wanderer each combat."
                            || (src == pw
                                && kind == crate::card::PlayerStaticKind::OneAttackerOnThis)
                    })
            })
    }

    /// Whether a "can't" effect of this kind applies to `p` this turn.
    pub fn player_rule(&self, p: PlayerId, kind: PlayerRuleKind) -> bool {
        self.player_rules.iter().any(|r| {
            r.player == p
                && r.kind == kind
                && r.source.is_none_or(|s| {
                    self.objects
                        .get(s)
                        .is_some_and(|o| o.zone == Zone::Battlefield)
                })
        })
    }

    /// Whether permanent `id` has lost the abilities printed on it (CR
    /// 613.1f: Humility, Dress Down, Turn to Frog; CR 305.7: Blood Moon):
    /// then its static abilities that act outside the layers, on players
    /// and costs, do nothing. Mana abilities it may have kept ("loses all
    /// abilities except mana abilities") don't count. Never inside a layer
    /// pass, which can't ask for its own result.
    pub(crate) fn abilities_lost(&self, id: ObjId) -> bool {
        use crate::card::AbilityDef as A;
        if crate::layers::in_pass() {
            return false;
        }
        let Some(o) = self.objects.get(id) else {
            return false;
        };
        if o.zone != Zone::Battlefield {
            return false;
        }
        let chars = self.battlefield_chars();
        let Some(c) = chars.get(id, o) else {
            return false;
        };
        let printed = self.own_abilities(id);
        !printed.is_empty()
            && !printed.iter().any(|a| {
                c.abilities.contains(a)
                    && !match self.pool.ability(*a) {
                        A::TapForMana(_)
                        | A::SacForMana(_)
                        | A::RestrictedMana { .. }
                        | A::ManaTrigger { .. } => true,
                        A::Activated(ab) => ab.is_mana_ability(),
                        _ => false,
                    }
            })
    }

    /// `abilities_lost`, for an ability kept off
    /// `Characteristics::abilities` (disguise, ascend, daybound): noted by
    /// the layers, for a permanent may have lost all it shows there and
    /// gained the same again.
    pub(crate) fn printed_abilities_lost(&self, id: ObjId) -> bool {
        self.objects
            .get(id)
            .is_some_and(|o| o.zone == Zone::Battlefield)
            && self
                .characteristics(id)
                .is_some_and(|c| c.supertypes.printed_lost())
    }

    /// The `Marks` of the permanent `id` as it is now: those of its
    /// definition (and a merged permanent's other cards), none once it has lost its abilities (CR 613.1f:
    /// Humility; CR 305.7: Blood Moon). Cheap where there are none.
    pub(crate) fn marks_in_force(&self, id: ObjId) -> crate::card::Marks {
        let none = crate::card::Marks::NONE;
        let m = self.objects.get(id).map_or(none, |o| self.marks_of(o));
        if m.is_empty() || self.printed_abilities_lost(id) {
            none
        } else {
            m
        }
    }

    /// The abilities of the permanent (or emblem) `id` by its definition,
    /// with a merged permanent's from under its top card (CR 702.140e),
    /// whatever effects take or give.
    #[inline]
    pub(crate) fn own_abilities(&self, id: ObjId) -> &crate::card::AbilitySet {
        let o = &self.objects[id];
        if o.marks & OBJ_MERGED != 0
            && let Some(m) = self.merged.iter().find(|m| m.perm == id)
            && m.top == o.def
        {
            return &m.abilities;
        }
        &self.pool.get(o.def).ability_ids
    }

    /// Whether the permanent (or emblem) `id` may have a static ability
    /// that gives a player-level one.
    fn may_grant_player_static(&self, id: ObjId) -> bool {
        let o = &self.objects[id];
        o.marks & OBJ_MERGED != 0 || self.pool.get(o.def).grants_player_static
    }

    /// The abilities printed on permanent (or emblem) `id`, none once it
    /// has lost them (`abilities_lost`): what a scan for one kind of static
    /// ability reads.
    pub(crate) fn printed_in_force(&self, id: ObjId) -> &crate::card::AbilitySet {
        if self.abilities_lost(id) {
            &crate::card::NO_ABILITIES
        } else {
            self.own_abilities(id)
        }
    }

    /// The player-level static abilities in force: each with its
    /// source's controller (CR 611.3a: a condition is judged for them).
    pub(crate) fn player_statics(
        &self,
    ) -> impl Iterator<Item = (PlayerId, crate::card::PlayerStaticKind)> + '_ {
        self.player_statics_of().map(|(p, k, _)| (p, k))
    }

    /// `player_statics` with each ability's source.
    pub(crate) fn player_statics_of(
        &self,
    ) -> impl Iterator<Item = (PlayerId, crate::card::PlayerStaticKind, ObjId)> + '_ {
        let ids = self.player_static_ids();
        // Only while an effect has granted one, or a permanent (or emblem)
        // whose static grants one is here: the scan reads every
        // permanent's characteristics.
        let granted = self.granted_player_statics > 0
            || (self.pool.static_player_grants
                && ids.iter().any(|id| self.may_grant_player_static(*id)));
        ids.into_iter()
            .flat_map(move |id| {
                let o = &self.objects[id];
                self.own_abilities(id)
                    .iter()
                    .filter_map(move |a| match self.pool.ability(*a) {
                        crate::card::AbilityDef::PlayerStatic { kind, condition }
                            if condition.is_none_or(|c| {
                                self.condition_now(self.pool.condition(c), o.controller, id)
                            }) =>
                        {
                            Some((o.controller, *kind, id))
                        }
                        _ => None,
                    })
            })
            .chain(
                granted
                    .then(|| self.granted_player_statics_of())
                    .into_iter()
                    .flatten(),
            )
    }

    /// The battlefield permanents and emblems whose definitions have a
    /// player-level static ability (or grant one) and haven't lost it
    /// (`abilities_lost`), worked out once per
    /// `cversion` (which every change to the battlefield, the emblems, or
    /// a permanent's definition bumps): `player_statics_of` is asked once
    /// per permanent in some loops ("activate as though it had haste",
    /// "can't activate"), and a scan of a battlefield of a thousand tokens
    /// each time made those loops quadratic.
    fn player_static_ids(&self) -> SmallVec<[ObjId; 4]> {
        // A layer pass can't ask which have lost their abilities: its
        // answer isn't kept.
        if crate::layers::in_pass() {
            return self.player_static_ids_fresh();
        }
        let key = self.cversion + 1;
        let fresh = || self.player_static_ids_fresh();
        {
            let cached = self.cache.4.borrow();
            if cached.0 == key {
                #[cfg(debug_assertions)]
                if self.debug_cache_sample() {
                    assert_eq!(
                        cached.1,
                        fresh(),
                        "stale player-static sources: a battlefield change did not cbump"
                    );
                }
                return cached.1.clone();
            }
        }
        let ids = fresh();
        *self.cache.4.borrow_mut() = (key, ids.clone());
        ids
    }

    /// `player_static_ids`, scanned now.
    fn player_static_ids_fresh(&self) -> SmallVec<[ObjId; 4]> {
        self.battlefield
            .iter()
            .chain(self.emblems.iter())
            .filter(|id| self.flags_of(&self.objects[**id]).has_player_static())
            .copied()
            .filter(|id| !self.abilities_lost(*id))
            .collect()
    }

    /// "Your devotion ... is increased by one." (Altar of the Pantheon):
    /// how many such statics `controller_of` says `p` controls. Read from
    /// the printed definitions only, so a layer pass can ask it: only copy,
    /// control and text-changing effects come before devotion (CR 700.5a),
    /// so one whose abilities are lost still counts (the Altar's ruling).
    pub(crate) fn devotion_bonus(
        &self,
        p: PlayerId,
        controller_of: impl Fn(ObjId) -> PlayerId,
    ) -> u32 {
        if self.player_static_sources == 0 {
            return 0;
        }
        let n = self
            .battlefield
            .iter()
            .chain(&self.emblems)
            .copied()
            .filter(|id| {
                self.flags_of(&self.objects[*id]).has_player_static() && controller_of(*id) == p
            })
            .map(|id| {
                self.own_abilities(id)
                    .iter()
                    .filter(|a| {
                        matches!(
                            self.pool.ability(**a),
                            crate::card::AbilityDef::PlayerStatic {
                                kind: crate::card::PlayerStaticKind::DevotionPlusOne,
                                ..
                            }
                        )
                    })
                    .count()
            })
            .sum::<usize>();
        u32::try_from(n).unwrap_or(u32::MAX)
    }

    /// The player-level static abilities effects granted to permanents
    /// (CR 613.1f: an ability gained in layer 6; one printed on the
    /// permanent is `player_statics_of`'s own).
    #[cold]
    #[inline(never)]
    fn granted_player_statics_of(
        &self,
    ) -> SmallVec<[(PlayerId, crate::card::PlayerStaticKind, ObjId); 2]> {
        let mut out = SmallVec::new();
        for &id in &self.battlefield {
            let Some(c) = self.characteristics(id) else {
                continue;
            };
            let o = &self.objects[id];
            let printed = self.own_abilities(id);
            for a in &c.abilities {
                if printed.contains(a) {
                    continue;
                }
                if let crate::card::AbilityDef::PlayerStatic { kind, condition } =
                    self.pool.ability(*a)
                    && condition.is_none_or(|c| {
                        self.condition_now(self.pool.condition(c), o.controller, id)
                    })
                {
                    out.push((o.controller, *kind, id));
                }
            }
        }
        out
    }

    /// Whether `caster`, choosing targets for a spell they cast or an
    /// ability they activate, must choose a Flagbearer if able: an
    /// opponent has the Flagbearer rule (`PlayerStaticKind::Flagbearer`).
    /// Whether `p` may activate abilities of creatures they control as
    /// though those creatures had haste (`PlayerStaticKind::
    /// ActivateAsHaste`, CR 302.6).
    pub fn activates_as_haste(&self, p: PlayerId) -> bool {
        self.static_in_play(StaticKinds::AS_HASTE)
            && self.player_statics().any(|(who, kind)| {
                who == p && kind == crate::card::PlayerStaticKind::ActivateAsHaste
            })
    }

    pub fn flagbearer_rule(&self, caster: PlayerId) -> bool {
        self.player_static_sources > 0
            && self.player_statics().any(|(who, kind)| {
                who != caster && kind == crate::card::PlayerStaticKind::Flagbearer
            })
    }

    /// Whether a spell or ability `caster` controls from `source` may
    /// target permanent `id` despite "can't be the target of spells or
    /// abilities your opponents control" and "can't be the target of
    /// spells" (`TargetBan`), from an effect or an Aura's static ability.
    /// Free while no such effect or player static is around.
    fn target_ban_ok(&self, id: ObjId, caster: PlayerId, source: Option<ObjId>) -> bool {
        use crate::card::TargetBan;
        if self.untargetable.is_empty()
            && self.untargetable_groups.is_empty()
            && self.player_static_sources == 0
            && self.player_rules.is_empty()
        {
            return true;
        }
        let spell = || self.source_is_spell(source);
        // "creatures you control can't be the targets of blue or black
        // spells this turn" (Autumn's Veil).
        if !self.player_rules.is_empty()
            && self.player_rules.iter().any(|r| {
                let crate::card::PlayerRuleKind::CreaturesUntargetableBySpells(colors) = r.kind
                else {
                    return false;
                };
                self.objects
                    .get(id)
                    .is_some_and(|o| o.zone == Zone::Battlefield && o.controller == r.player)
                    && self
                        .characteristics(id)
                        .is_some_and(|c| c.types.contains(crate::card::CardType::Creature))
                    && spell()
                    && source
                        .and_then(|s| self.source_characteristics(s))
                        .is_some_and(|c| c.colors.intersects(colors))
            })
        {
            return false;
        }
        let banned = |who: PlayerId, ban: TargetBan| match ban {
            TargetBan::Opponents => who != caster,
            TargetBan::Spells => spell(),
            TargetBan::OpponentSpellsColored(colors) => {
                who != caster
                    && spell()
                    && source
                        .and_then(|s| self.source_characteristics(s))
                        .is_some_and(|c| c.colors.iter().any(|x| colors.contains(x)))
            }
        };
        if self
            .untargetable
            .iter()
            .any(|(o, who, ban)| *o == id && banned(*who, *ban))
        {
            return false;
        }
        if self
            .untargetable_groups
            .iter()
            .any(|(f, src, who, ban)| banned(*who, *ban) && self.fits_now(f, *src, *who, id))
        {
            return false;
        }
        self.player_static_sources == 0
            || !self.player_statics_of().any(|(who, kind, src)| {
                matches!(kind, crate::card::PlayerStaticKind::EnchantedUntargetable(ban)
                    if self.objects.get(src).and_then(|s| s.attached_to) == Some(id)
                        && banned(who, ban))
            })
    }

    /// CR 307.1: whether `p` could cast a sorcery now: a main phase of
    /// their own turn, the stack empty (`on_stack`: or holding nothing but
    /// that spell, for a question asked while it is being cast).
    pub fn sorcery_time(&self, p: PlayerId, on_stack: Option<ObjId>) -> bool {
        p == self.active_player
            && self.step.is_main()
            && self.stack.iter().all(|s| Some(*s) == on_stack)
    }

    /// Whether `p` may play another land now (CR 305.2): one a turn, plus
    /// additional plays from effects and static abilities.
    pub fn may_play_another_land(&self, p: PlayerId) -> bool {
        let ps = self.player(p);
        let played = ps.lands_played_this_turn;
        if played < 1 {
            return true;
        }
        let mut allowed = 1 + ps.extra_land_plays;
        if played < allowed {
            return true;
        }
        if self.player_static_sources > 0 {
            for (who, kind) in self.player_statics() {
                if let crate::card::PlayerStaticKind::ExtraLands { n, each_player } = kind
                    && (each_player || who == p)
                {
                    allowed += n;
                }
            }
        }
        played < allowed
    }

    /// Whether `caster`'s spells and abilities may target player `p`
    /// ("You have hexproof", "You have shroud": CR 702.11c, 702.18c).
    /// Keywords a player gained from an effect ("You gain shroud until
    /// end of turn") also count, and protection from a color keeps
    /// spells and abilities from sources of that color from targeting
    /// them (CR 702.16b).
    pub fn player_targetable(&self, p: PlayerId, caster: PlayerId, source: Option<ObjId>) -> bool {
        if !self.player_grants.is_empty() {
            let ks = self.player_keywords(p);
            if ks.contains(Keyword::Shroud)
                || ks.contains(Keyword::Hexproof)
                    && caster != p
                    && !self.exposed_to(p, caster, false, true)
                || source.is_some_and(|s| self.player_protected_from(p, s))
                || (caster != p && source.is_some_and(|s| self.player_hexproof_from(p, caster, s)))
            {
                return false;
            }
        }
        if source.is_some_and(|s| self.chosen_protected(p, s)) {
            return false;
        }
        self.player_static_sources == 0
            || !self.player_statics().any(|(who, kind)| {
                who == p
                    && match kind {
                        crate::card::PlayerStaticKind::Shroud => true,
                        crate::card::PlayerStaticKind::Hexproof => {
                            caster != p && !self.exposed_to(p, caster, false, true)
                        }
                        crate::card::PlayerStaticKind::ProtectionFromOpponents => caster != p,
                        _ => false,
                    }
            })
    }

    /// How much less `p`'s unlock costs cost ("Unlock costs you pay cost
    /// {1} less.", CR 709.5e).
    pub fn unlock_reduction(&self, p: PlayerId) -> u32 {
        if self.player_static_sources == 0 {
            return 0;
        }
        self.player_statics()
            .filter(|(who, _)| *who == p)
            .map(|(_, kind)| match kind {
                crate::card::PlayerStaticKind::UnlockCost { by } => u32::from(by),
                _ => 0,
            })
            .sum()
    }

    /// The cost `p` pays to unlock a door whose half costs `cost`, after
    /// "Unlock costs you pay cost {1} less" (generic mana only).
    pub fn unlock_cost(
        &self,
        p: PlayerId,
        cost: &crate::mana::ManaCost,
    ) -> crate::mana::ManaRequirement {
        let mut req = cost.requirements(0);
        let by = self.unlock_reduction(p);
        req.generic = req.generic.saturating_sub(by);
        self.special_cost(p, req)
    }

    /// "You may play lands from your graveyard." applies to `p`.
    pub fn lands_from_graveyard(&self, p: PlayerId) -> bool {
        self.player_static_sources > 0
            && self.player_statics().any(|(who, kind)| {
                who == p && kind == crate::card::PlayerStaticKind::LandsFromGraveyard
            })
    }

    /// The damage that is lethal to creature `id` with characteristics `c`
    /// (CR 120.6, 704.5g): its toughness, or with "Lethal damage dealt to
    /// creatures you control is determined by their power rather than
    /// their toughness." (Zilortha) its power, at least 1 (a creature
    /// with 0 power isn't destroyed without damage marked on it). The
    /// damage already marked isn't subtracted.
    pub fn lethal_damage(&self, id: ObjId, c: &Characteristics) -> u32 {
        let by_power = self.player_static_sources > 0
            && self.objects.get(id).is_some_and(|o| {
                self.has_player_static(o.controller, crate::card::PlayerStaticKind::LethalByPower)
            });
        if by_power {
            u32::try_from(c.power().max(1)).unwrap_or(1)
        } else {
            u32::try_from(c.toughness().max(0)).unwrap_or(0)
        }
    }

    /// Whether a static ability of a permanent `p` controls gives them
    /// `kind` (a kind without data: "The top card of your library has
    /// plot.").
    pub fn has_player_static(&self, p: PlayerId, kind: crate::card::PlayerStaticKind) -> bool {
        self.static_in_play(StaticKinds::of(kind))
            && self.player_statics().any(|(who, k)| who == p && k == kind)
    }

    /// The mana `p` doesn't lose as steps and phases end by static
    /// abilities (CR 500.4), as bits: `1 << Color as u8` for each color
    /// ("You don't lose unspent red mana ..."), bit 5 colorless, all six
    /// for "Players don't lose unspent mana ..." (Upwelling, any
    /// controller's).
    pub fn kept_mana(&self, p: PlayerId) -> u8 {
        use crate::card::PlayerStaticKind as K;
        if self.player_static_sources == 0 {
            return 0;
        }
        let mut bits = 0u8;
        for (who, kind) in self.player_statics() {
            match kind {
                K::PlayersKeepMana => bits = 0x3f,
                K::KeepRedMana if who == p => bits |= 1 << (crate::mana::Color::Red as u8),
                K::KeepGreenMana if who == p => bits |= 1 << (crate::mana::Color::Green as u8),
                _ => {}
            }
        }
        bits
    }

    /// Whether some player has both "If you would lose unspent mana, that
    /// mana becomes red instead." and "... becomes colorless instead."
    /// (Ozai beside Horizon Stone).
    fn lost_mana_choice(&self) -> bool {
        use crate::card::PlayerStaticKind as K;
        let becomes = |k: K| {
            matches!(
                k,
                K::LostManaBecomesRed | K::LostManaBecomesColorless | K::LostManaBecomesBlack
            )
        };
        self.player_statics().any(|(p, k)| {
            becomes(k)
                && self
                    .player_statics()
                    .any(|(q, other)| q == p && other != k && becomes(other))
        })
    }

    /// Whether player `p` has protection from player `q` ("You have
    /// protection from each of your opponents.", CR 702.16j): from each
    /// object `q` controls.
    pub fn protected_from_player(&self, p: PlayerId, q: PlayerId) -> bool {
        p != q
            && self.player_static_sources > 0
            && self.player_statics().any(|(who, kind)| {
                who == p && kind == crate::card::PlayerStaticKind::ProtectionFromOpponents
            })
    }

    /// Whether player `p` can't be enchanted by `aura`, which `controller`
    /// controls, for protection (CR 702.16c): from that player, from a
    /// color of the Aura, or from its chosen name or card type.
    pub fn player_shielded_from_aura(
        &self,
        p: PlayerId,
        aura: ObjId,
        controller: PlayerId,
    ) -> bool {
        self.protected_from_player(p, controller)
            || self.player_protected_from(p, aura)
            || self.chosen_protected(p, aura)
    }

    /// Whether a static ability gives player `p` protection from `source`
    /// by its own source's choice ("You have protection from the chosen
    /// card name.", Runed Halo; "... the chosen card type.", Serra's
    /// Emissary; CR 702.16b-e): `source` as it is, or as it last existed.
    pub fn chosen_protected(&self, p: PlayerId, source: ObjId) -> bool {
        self.player_static_sources > 0
            && self.player_statics_of().any(|(who, kind, from)| {
                who == p
                    && matches!(
                        kind,
                        crate::card::PlayerStaticKind::ProtectionFromChosen { .. }
                    )
                    && self.objects.get(from).is_some_and(|f| {
                        matches!(f.chosen, Chosen::CardType(_) | Chosen::Card(_))
                            && self.matches_chosen(f.chosen, source, p)
                    })
            })
    }

    /// Whether `source` (as it is, or as it last existed) has the name or
    /// card type `chosen`.
    fn matches_chosen(&self, chosen: Chosen, source: ObjId, p: PlayerId) -> bool {
        let filter = crate::card::ObjFilter {
            chosen: true,
            ..crate::card::ObjFilter::default()
        }
        .with_chosen(chosen, &self.pool);
        let ctl = self
            .objects
            .get(source)
            .map(|o| o.controller)
            .or_else(|| self.lki.get(&source).map(|l| l.object.controller));
        let c = self
            .characteristics(source)
            .or_else(|| self.lki.get(&source).map(|l| l.characteristics));
        c.zip(ctl)
            .is_some_and(|(c, ctl)| filter.matches(source, ctl, &c, None, Some(p)))
    }

    /// The keywords player `p` has gained from effects (`PlayerGrant`).
    pub fn player_keywords(&self, p: PlayerId) -> crate::card::KeywordSet {
        self.player_grants
            .iter()
            .filter(|g| g.player == p)
            .fold(crate::card::KeywordSet::NONE, |a, g| a.union(g.keywords))
    }

    /// Whether player `p` has hexproof from a quality of `source`, a spell
    /// or ability `caster` (an opponent) controls (CR 702.11d): as it is,
    /// or as it last existed.
    fn player_hexproof_from(&self, p: PlayerId, caster: PlayerId, source: ObjId) -> bool {
        self.player_grants.iter().any(|g| {
            g.player == p
                && g.hexproof_from.is_some_and(|a| {
                    let crate::card::AbilityDef::HexproofFrom(f) = self.pool.ability(a) else {
                        return false;
                    };
                    !self.exposed_to(p, caster, false, true)
                        && self
                            .characteristics_or_lki(source)
                            .is_some_and(|c| f.matches_characteristics(&c))
                })
        })
    }

    /// Whether player `p` has protection from a color of `source` (CR
    /// 702.16): as it is, or as it last existed.
    pub fn player_protected_from(&self, p: PlayerId, source: ObjId) -> bool {
        if self.player_grants.is_empty() {
            return false;
        }
        if self.player_grants.iter().any(|g| {
            g.player == p
                && g.protection.is_some_and(|a| {
                    let crate::card::AbilityDef::Protection(f) = self.pool.ability(a) else {
                        return false;
                    };
                    let ctl = self
                        .objects
                        .get(source)
                        .map(|o| o.controller)
                        .or_else(|| self.lki.get(&source).map(|l| l.object.controller));
                    let c = self
                        .characteristics(source)
                        .or_else(|| self.lki.get(&source).map(|l| l.characteristics));
                    c.zip(ctl)
                        .is_some_and(|(c, ctl)| f.matches(source, ctl, &c, None, Some(p)))
                })
        }) {
            return true;
        }
        let ks = self.player_keywords(p);
        if !ks.intersects(crate::card::KeywordSet::PROTECTION) {
            return false;
        }
        let colors = self
            .characteristics(source)
            .map(|c| c.colors)
            .or_else(|| self.lki.get(&source).map(|l| l.characteristics.colors));
        colors.is_some_and(|cs| {
            crate::mana::Color::ALL
                .into_iter()
                .any(|c| cs.contains(c) && ks.contains(Keyword::protection_from(c)))
        })
    }

    /// Whether `p` doesn't lose the game for having 0 or less life ("You
    /// don't lose the game for having 0 or less life.", CR 704.5a).
    pub fn no_zero_life_loss(&self, p: PlayerId) -> bool {
        self.player_static_sources > 0
            && self.player_statics().any(|(who, kind)| {
                who == p && kind == crate::card::PlayerStaticKind::NoZeroLifeLoss
            })
    }

    /// Whether creatures `p` controls are exposed by an opponent's
    /// `PlayerStaticKind::ExposeOpponentsCreatures` (Nowhere to Run):
    /// targeted as though they didn't have hexproof, their ward abilities
    /// not triggering.
    pub fn creatures_exposed(&self, p: PlayerId) -> bool {
        self.player_static_sources > 0
            && self.player_statics().any(|(who, kind)| {
                who != p && kind == crate::card::PlayerStaticKind::ExposeOpponentsCreatures
            })
    }

    /// Whether `caster`'s spells and abilities ignore the hexproof of a
    /// creature (`creature`), another permanent, or (`player`) a player
    /// that `owner_side` controls or is, by `caster`'s own
    /// `PlayerStaticKind::ExposeToYou` (Glaring Spotlight, Kaya, Bane of
    /// the Dead).
    pub fn exposed_to(
        &self,
        owner_side: PlayerId,
        caster: PlayerId,
        creature: bool,
        player: bool,
    ) -> bool {
        self.player_static_sources > 0
            && owner_side != caster
            && self.player_statics().any(|(who, kind)| {
                who == caster
                    && matches!(kind, crate::card::PlayerStaticKind::ExposeToYou { permanents }
                        if permanents || (creature && !player))
            })
            || !self.player_rules.is_empty()
                && owner_side != caster
                && (creature || player)
                && self.player_rule(caster, crate::card::PlayerRuleKind::ExposeToYou)
    }

    /// Whether `id` may be sacrificed: not if it has "This token can't be
    /// sacrificed." (CR 701.21).
    pub fn can_be_sacrificed(&self, id: ObjId) -> bool {
        self.cant_sac_sources == 0
            || !self.characteristics(id).is_some_and(|c| {
                c.abilities.iter().any(|a| {
                    matches!(
                        self.pool.ability(*a),
                        crate::card::AbilityDef::CantBeSacrificed
                    )
                })
            })
    }

    /// Whether planeswalkers `p` controls stay on the battlefield with 0
    /// loyalty ("Planeswalkers you control aren't put into their owners'
    /// graveyards for having 0 loyalty.", CR 704.5i).
    pub fn keeps_zero_loyalty(&self, p: PlayerId) -> bool {
        self.player_static_sources > 0
            && self.player_statics().any(|(who, kind)| {
                who == p && kind == crate::card::PlayerStaticKind::KeepZeroLoyalty
            })
    }

    /// Whether `p` can't lose the game, and their opponents can't win it
    /// ("You can't lose the game and your opponents can't win the game.").
    /// "Your opponents can't lose the game." (Abyssal Persecutor) of
    /// another player counts too, and "You can't lose the game this turn"
    /// (Angel's Grace).
    pub fn cant_lose(&self, p: PlayerId) -> bool {
        self.player_static_sources > 0
            && self.player_statics().any(|(who, kind)| {
                who == p
                    && matches!(
                        kind,
                        crate::card::PlayerStaticKind::CantLose
                            | crate::card::PlayerStaticKind::CantLoseOnly
                    )
                    || who != p && kind == crate::card::PlayerStaticKind::CantWin
            })
            || !self.player_rules.is_empty() && self.player_rule(p, PlayerRuleKind::CantLose)
    }

    /// Whether `p`'s opponents can't win the game: `cant_lose` by anything
    /// but a "You can't lose the game." of its own.
    pub fn opponents_cant_win(&self, p: PlayerId) -> bool {
        self.player_static_sources > 0
            && self.player_statics().any(|(who, kind)| {
                who == p && kind == crate::card::PlayerStaticKind::CantLose
                    || who != p && kind == crate::card::PlayerStaticKind::CantWin
            })
            || !self.player_rules.is_empty() && self.player_rule(p, PlayerRuleKind::CantLose)
    }

    /// The least life damage may leave `p` at ("damage that would reduce
    /// your life total to less than 1 reduces it to 1 instead", CR
    /// 614.1a): the highest floor in force, if any.
    pub fn life_floor(&self, p: PlayerId) -> Option<i32> {
        let rule = (!self.player_rules.is_empty()
            && self.player_rule(p, PlayerRuleKind::LifeFloorOne))
        .then_some(1);
        let stat = self
            .static_in_play(StaticKinds::LIFE_FLOOR)
            .then(|| {
                self.player_statics()
                    .filter_map(|(who, kind)| match kind {
                        crate::card::PlayerStaticKind::LifeFloor { n, .. } if who == p => {
                            Some(i32::from(n))
                        }
                        _ => None,
                    })
                    .max()
            })
            .flatten();
        rule.max(stat)
    }

    /// Whether damage can't take the last loyalty counter off `id`
    /// (`PlayerStaticKind::LoyaltyFloor`, Deification).
    pub(crate) fn keeps_loyalty(&self, id: ObjId) -> bool {
        self.static_in_play(StaticKinds::LIFE_FLOOR)
            && self.objects.get(id).is_some_and(|o| {
                self.characteristics(id).is_some_and(|c| {
                    c.is_planeswalker()
                        && self.player_statics_of().any(|(p, k, source)| {
                            k == crate::card::PlayerStaticKind::LoyaltyFloor
                                && p == o.controller
                                && matches!(
                                    self.objects.get(source).map(|s| s.chosen),
                                    Some(Chosen::Subtype(t)) if c.has_subtype(t)
                                )
                        })
                })
            })
    }

    /// The number `id` noted as it entered (`CountExpr::NotedNumber`), as it
    /// is or last was.
    pub fn noted_number(&self, id: ObjId) -> u32 {
        let o = self
            .objects
            .get(id)
            .or_else(|| self.lki.get(&id).map(|l| &l.object));
        match o.map(|o| o.chosen) {
            Some(Chosen::NotedLife(b)) => u32::try_from(i16::from_le_bytes(b)).unwrap_or(0),
            _ => 0,
        }
    }

    /// Whether `p`'s life total can't change ("Your life total can't
    /// change.", CR 119.7-119.8): no life gained or lost, none paid but 0.
    pub fn life_cant_change(&self, p: PlayerId) -> bool {
        self.player_static_sources > 0
            && self.has_player_static(p, crate::card::PlayerStaticKind::LifeCantChange)
            || !self.player_rules.is_empty()
                && (self.player_rule(p, PlayerRuleKind::LifeCantChange)
                    || self.player_rule(p, PlayerRuleKind::LifeCantChangeUntilYourTurn))
    }

    /// Whether a static ability says "Players can't pay life to cast
    /// spells or to activate abilities that aren't mana abilities."
    /// (Karn's Sylex; its rulings: 0 life may still be paid, and life paid
    /// as a spell or ability resolves isn't affected).
    pub fn cost_life_banned(&self) -> bool {
        self.static_in_play(StaticKinds::COST_BAN)
            && self.player_statics().any(|(_, k)| {
                matches!(
                    k,
                    crate::card::PlayerStaticKind::CantPayLifeForCosts
                        | crate::card::PlayerStaticKind::CantPayLifeOrSacrifice { .. }
                )
            })
    }

    /// Whether no life can be paid for a mana ability's cost either
    /// ("Players can't pay life ... to cast spells or activate
    /// abilities.", Yasharn, Implacable Earth).
    pub fn mana_cost_life_banned(&self) -> bool {
        self.static_in_play(StaticKinds::COST_BAN)
            && self.player_statics().any(|(_, k)| {
                matches!(
                    k,
                    crate::card::PlayerStaticKind::CantPayLifeOrSacrifice { .. }
                )
            })
    }

    /// Whether permanent `id` can't be sacrificed to pay a cost ("Players
    /// can't ... sacrifice nonland permanents to cast spells or activate
    /// abilities.", Yasharn; "... sacrifice creatures ...", Angel of
    /// Jubilation).
    pub fn cost_sac_banned(&self, id: ObjId) -> bool {
        self.static_in_play(StaticKinds::COST_BAN)
            && self.player_statics().any(|(_, k)| match k {
                crate::card::PlayerStaticKind::CantPayLifeOrSacrifice { creatures } => {
                    self.characteristics(id).is_some_and(|c| {
                        if creatures {
                            c.is_creature()
                        } else {
                            !c.types.contains(crate::card::CardType::Land)
                        }
                    })
                }
                _ => false,
            })
    }

    /// The most life `p` can pay toward the cost of casting a spell
    /// (CR 601.2h): as `payable_life`, or none above 0 while
    /// `cost_life_banned`.
    pub fn payable_cost_life(&self, p: PlayerId) -> i32 {
        if self.cost_life_banned() {
            self.player(p).life.min(0)
        } else {
            self.payable_life(p)
        }
    }

    /// The most life `p` can pay toward the cost of activating `ab`
    /// (CR 602.2b): a mana ability's as `payable_life`, another's as
    /// `payable_cost_life`.
    pub fn payable_ability_life(&self, p: PlayerId, ab: &crate::card::ActivatedAbility) -> i32 {
        if ab.is_mana_ability() {
            if self.mana_cost_life_banned() {
                self.player(p).life.min(0)
            } else {
                self.payable_life(p)
            }
        } else {
            self.payable_cost_life(p)
        }
    }

    /// Whether an object with characteristics `c` has protection from the
    /// permanent `source` by the counters on it ("protection from
    /// permanents with corruption counters on them", Geyadrone Dihada), as
    /// it is or as it last existed on the battlefield.
    fn counter_protected(&self, c: &Characteristics, source: ObjId) -> bool {
        c.abilities.iter().any(|a| {
            let crate::card::AbilityDef::Protection(f) = self.pool.ability(*a) else {
                return false;
            };
            let Some(q) = f.status.counter else {
                return false;
            };
            self.object_or_lki(source)
                .is_some_and(|o| o.zone == Zone::Battlefield && o.counters_match(q))
                && self
                    .characteristics_or_lki(source)
                    .is_some_and(|s| f.matches_characteristics(&s))
        })
    }

    /// Whether an object with characteristics `c` has protection from
    /// `source` as a permanent that was cast this turn ("protection from
    /// ... permanents that were cast this turn", Emrakul, the World Anew):
    /// a permanent on the battlefield that was cast and entered this turn.
    pub fn cast_this_turn_protected(&self, c: &Characteristics, source: ObjId) -> bool {
        if c.has(Keyword::ProtectionFromFilter) && self.counter_protected(c, source) {
            return true;
        }
        c.has(Keyword::ProtectionFromSpellsAndCast)
            && self.entered_this_turn.iter().any(|(_, id)| *id == source)
            // As it is, or as it last existed on the battlefield (a dies
            // trigger's source, CR 113.7a).
            && self
                .objects
                .get(source)
                .filter(|o| o.zone == Zone::Battlefield)
                .or_else(|| {
                    self.lki
                        .get(&source)
                        .map(|l| &l.object)
                        .filter(|o| o.zone == Zone::Battlefield)
                })
                .is_some_and(|o| o.cast.cast_from().is_some())
    }

    /// The most life `p` can pay (CR 119.4): their life total, or none
    /// above 0 while it can't change (CR 119.8: "You can't pay any amount
    /// of life except 0.").
    pub fn payable_life(&self, p: PlayerId) -> i32 {
        let life = self.player(p).life;
        if self.life_cant_change(p) {
            life.min(0)
        } else {
            life
        }
    }

    /// Whether a chosen-name ban in force ("Spells with the chosen name
    /// can't be cast.", "Activated abilities of sources with the chosen name
    /// can't be activated ...") of a kind `bans` accepts (given with its
    /// source's controller) is on a name `name` shares.
    fn name_banned(
        &self,
        name: impl Fn() -> crate::card::NameId,
        bans: impl Fn(crate::card::NameBan, PlayerId) -> bool,
    ) -> bool {
        use crate::card::{AbilityDef, PlayerStaticKind};
        let mut asked = None;
        self.player_static_ids().iter().any(|id| {
            let o = &self.objects[*id];
            let Some(chosen) = o.chosen.card_ref() else {
                return false;
            };
            // The name first: most often it is another.
            let banned = self.pool.def_name(chosen);
            if o.zone != Zone::Battlefield
                || !self
                    .pool
                    .shares_name(banned, *asked.get_or_insert_with(&name))
            {
                return false;
            }
            self.own_abilities(*id).iter().any(|a| {
                matches!(
                    self.pool.ability(*a),
                    AbilityDef::PlayerStatic { kind: PlayerStaticKind::ChosenName(ban), .. }
                        if bans(*ban, o.controller)
                )
                    // A permanent that has lost the ability bans nothing (CR
                    // 613.1f; a land made a basic type, CR 305.7).
                    && self
                        .characteristics(*id)
                        .is_some_and(|c| c.abilities.contains(a))
            })
        })
    }

    /// Whether a spell with `def`'s name can't be cast (CR 201.3: "The
    /// chosen card name can't be cast.").
    /// With `p` the caster: a resolved "until your next turn" ban
    /// (`GameState::name_rules`) too.
    pub fn name_cant_be_cast(&self, def: crate::card::CardRef, p: PlayerId) -> bool {
        let name = self.pool.def_name(def);
        (self.player_static_sources > 0
            && (self.static_in_play(StaticKinds::CHOSEN_NAME)
                && self.name_banned(
                    || name,
                    |ban, ctl| {
                        ban == crate::card::NameBan::Cast
                            || (ban == crate::card::NameBan::CastOpponents && ctl != p)
                    },
                )
                || self.static_in_play(StaticKinds::EXILED_NAME)
                    && self.player_statics_of().any(|(who, kind, src)| {
                        // "Your opponents can't cast spells with the same name as
                        // the exiled card." (CR 607.2a): a card exiled face down
                        // has no name (CR 406.3a).
                        matches!(kind, crate::card::PlayerStaticKind::ExiledName { players, .. }
                    if self.rule_players_include(players, who, src, p))
                            && self.exiled_with(src).any(|c| {
                                let o = &self.objects[c];
                                !o.exiled_face_down() && self.pool.defs_share_name(o.def, def)
                            })
                    })))
            || self.name_rules.iter().any(|r| {
                (!r.opponents || r.until != p)
                    && r.only.is_none_or(|o| o == p)
                    && if r.named == crate::card::NameId::NONE {
                        self.pool.defs_share_name(r.name, def)
                    } else {
                        self.pool.shares_name(r.named, name)
                    }
            })
    }

    /// Whether a land with `def`'s name can't be played: "lands with the
    /// chosen name can't be played" (Conjurer's Ban, `NameRule::lands`).
    pub fn name_cant_be_played(&self, def: crate::card::CardRef, p: PlayerId) -> bool {
        self.name_rules.iter().any(|r| {
            r.lands && (!r.opponents || r.until != p) && self.pool.defs_share_name(r.name, def)
        })
    }

    /// Whether a spell `def` (a card or a face of one) can't be cast:
    /// "Noncreature spells with mana value equal
    /// to the chosen number can't be cast." (`PlayerStaticKind::CantCast`,
    /// CR 601.2), judged from `def`'s printed characteristics.
    /// "You can't cast noncreature spells." (`CantCastBy`) for its
    /// players: `p` is the player who would cast it.
    ///
    /// A spell with {X} in its cost has X in its mana value on the stack
    /// (CR 202.3e), and the ban is judged once X is chosen (CR 601.2e): it
    /// can't be cast only if no X escapes the ban (`spell_cant_be_cast_x`
    /// bounds the X offered). Cast a way that makes X 0 (`x_zero`; CR
    /// 107.3b), only that X counts.
    pub fn spell_cant_be_cast(&self, def: crate::card::CardRef, p: PlayerId, x_zero: bool) -> bool {
        let cost = &self.pool.get(def).mana_cost;
        if cost.has_x() && !x_zero {
            // Enough X to step past any printed mana value a ban names.
            return (0..=X_BAN_PROBE).all(|x| self.spell_cant_be_cast_x(def, p, x));
        }
        self.spell_cant_be_cast_x(def, p, 0)
    }

    /// `spell_cant_be_cast` with X chosen as `x`: the mana value is the
    /// printed one plus `x` for each {X} (CR 202.3e).
    pub fn spell_cant_be_cast_x(&self, def: crate::card::CardRef, p: PlayerId, x: u32) -> bool {
        let cost = &self.pool.get(def).mana_cost;
        let xs = u32::try_from(
            cost.symbols()
                .iter()
                .filter(|s| **s == crate::mana::ManaSymbol::X)
                .count(),
        )
        .unwrap_or(0);
        // The front face's for a disturbed spell (CR 202.3b).
        let mv = self.pool.mana_value_cost(self.pool.get(def)).mana_value();
        let mv = mv.saturating_add(x.saturating_mul(xs));
        !self.cast_bans.is_empty() && self.cast_banned(def, p, mv)
            || self.player_static_sources > 0
                && self.player_statics_of().any(|(who, kind, src)| {
                    let spells = match kind {
                        crate::card::PlayerStaticKind::CantCast { spells } => spells,
                        crate::card::PlayerStaticKind::CantCastBy { players, spells }
                            if self.rule_players_include(players, who, src, p) =>
                        {
                            spells
                        }
                        // "with mana value greater than the number of lands
                        // that player controls" (Lavinia, Azorius
                        // Renegade): X as 0 here, bounded as it is chosen
                        // (`lands_x_cap`).
                        crate::card::PlayerStaticKind::CantCastAboveLands { players, spells }
                            if self.rule_players_include(players, who, src, p) =>
                        {
                            return self.spell_matches(spells, def, p, src, mv)
                                && mv > self.lands_controlled(p);
                        }
                        crate::card::PlayerStaticKind::LastSpellColors => {
                            let c = self.spell_chars(def, p);
                            return self.casts_this_turn().next_back().is_some_and(|s| {
                                c.colors.iter().any(|k| s.chars.colors.contains(k))
                            });
                        }
                        crate::card::PlayerStaticKind::NoMoreThanYou => {
                            use crate::card::CardType as T;
                            let c = self.spell_chars(def, p);
                            return p != who
                                && [T::Creature, T::Artifact, T::Enchantment]
                                    .into_iter()
                                    .any(|t| c.types.contains(t) && self.controls_more(p, who, t));
                        }
                        // A second matching spell this turn.
                        crate::card::PlayerStaticKind::CastLimitOf { players, spells }
                            if self.rule_players_include(players, who, src, p) =>
                        {
                            return self.spell_matches(spells, def, p, src, mv)
                                && self.casts_this_turn().any(|s| {
                                    s.caster == p
                                        && self.chars_match(spells, &s.chars, s.mana_value, src)
                                });
                        }
                        _ => return false,
                    };
                    self.spell_matches(spells, def, p, src, mv)
                })
    }

    /// How many cards from the top of a library `searcher` may search, if
    /// fewer than all: "If an opponent would search a library, that player
    /// searches the top four cards of that library instead." (Aven
    /// Mindcensor). With several, the fewest.
    pub fn search_limit(&self, searcher: PlayerId) -> usize {
        if self.player_static_sources == 0 && self.rules.is_empty() {
            return usize::MAX;
        }
        // "Players can't search libraries." (Mindlock Orb, Shadow of
        // Doubt; Leonin Arbiter unless paid for): nothing is found, by
        // whatever effect searches.
        if self.search_banned(searcher) || self.rule_in_force(RuleKind::NoSearch) {
            return 0;
        }
        self.player_statics_of()
            .filter_map(|(who, kind, src)| match kind {
                crate::card::PlayerStaticKind::SearchTop { players, n }
                    if self.rule_players_include(players, who, src, searcher) =>
                {
                    Some(usize::from(n))
                }
                _ => None,
            })
            .min()
            .unwrap_or(usize::MAX)
    }

    /// Whether `p` can't search libraries: a "Players can't search
    /// libraries." source (Leonin Arbiter) they haven't paid to ignore
    /// this turn.
    pub fn search_banned(&self, p: PlayerId) -> bool {
        self.player_static_sources > 0
            && self.pool.search_bans
            && self.player_statics_of().any(|(_, kind, src)| {
                matches!(kind, crate::card::PlayerStaticKind::NoSearch { .. })
                    && !self.search_ban_ignored.contains(&(p, src))
            })
    }

    /// The search bans `p` may pay to ignore now (Leonin Arbiter): each
    /// source with its cost, not yet paid for this turn.
    pub fn search_bans_payable(&self, p: PlayerId) -> Vec<(ObjId, u8)> {
        if self.player_static_sources == 0 || !self.pool.search_bans {
            return Vec::new();
        }
        self.player_statics_of()
            .filter_map(|(_, kind, src)| match kind {
                crate::card::PlayerStaticKind::NoSearch { pay }
                    if !self.search_ban_ignored.contains(&(p, src)) =>
                {
                    Some((src, pay))
                }
                _ => None,
            })
            .collect()
    }

    /// Whether a spell or ability `controller` controls can't have them
    /// search their own library (Ashiok, Dream Render).
    pub fn self_search_banned(&self, controller: PlayerId) -> bool {
        self.player_static_sources > 0
            && self.player_statics_of().any(|(who, kind, src)| {
                matches!(kind, crate::card::PlayerStaticKind::NoSelfSearch(players)
                    if self.rule_players_include(players, who, src, controller))
            })
    }

    /// How many cards from the top of `lib`'s library `searcher` may search
    /// by the resolving spell or ability: `search_limit`, and none of their
    /// own by one they control under `self_search_banned`. With 0 they
    /// can't search it, and haven't (Leonin Arbiter's, Ashiok's rulings).
    pub fn search_cap(&self, searcher: PlayerId, lib: PlayerId) -> usize {
        if searcher == lib
            && self
                .this_way
                .as_ref()
                .is_some_and(|w| w.controller == Some(searcher))
            && self.self_search_banned(searcher)
        {
            return 0;
        }
        self.search_limit(searcher)
    }

    /// The number of lands `p` controls (Lavinia, Azorius Renegade).
    pub fn lands_controlled(&self, p: PlayerId) -> u32 {
        let n = self
            .battlefield
            .iter()
            .filter(|&&id| self.objects[id].controller == p)
            .filter(|&&id| self.characteristics(id).is_some_and(|c| c.is_land()))
            .count();
        u32::try_from(n).unwrap_or(u32::MAX)
    }

    /// The greatest X `p` may choose for the spell `def` under "can't cast
    /// noncreature spells with mana value greater than the number of lands
    /// that player controls" (Lavinia, Azorius Renegade; CR 202.3e, 601.2b:
    /// X counts on the stack), if such a ban applies to it.
    pub fn lands_x_cap(&self, def: crate::card::CardRef, p: PlayerId) -> Option<u32> {
        if self.player_static_sources == 0 {
            return None;
        }
        let cost = &self.pool.get(def).mana_cost;
        if !cost.has_x() {
            return None;
        }
        let mut cap: Option<u32> = None;
        for (who, kind, src) in self.player_statics_of() {
            if let crate::card::PlayerStaticKind::CantCastAboveLands { players, spells } = kind
                && self.rule_players_include(players, who, src, p)
                && self.spell_matches(spells, def, p, src, cost.mana_value())
            {
                let xs = cost
                    .symbols()
                    .iter()
                    .filter(|s| **s == crate::mana::ManaSymbol::X)
                    .count();
                let xs = u32::try_from(xs).unwrap_or(1).max(1);
                let c = self.lands_controlled(p).saturating_sub(cost.mana_value()) / xs;
                cap = Some(cap.map_or(c, |k| k.min(c)));
            }
        }
        cap
    }

    /// Whether an `Effect::CastBan` in force now forbids `p` casting the
    /// spell `def` (`spell_chars`), with mana value `mv`.
    fn cast_banned(&self, def: crate::card::CardRef, p: PlayerId, mv: u32) -> bool {
        let c = self.spell_chars(def, p);
        self.cast_bans.iter().any(|b| {
            b.player == p
                && b.starts
                    .is_none_or(|t| self.active_player == p && self.turn_number > t)
                && {
                    let side = |g: &crate::card::ObjFilter| {
                        g.matches_characteristics(&c)
                            && g.mana_value
                                .is_none_or(|(cmp, n)| cmp.holds(mv, u32::from(n)))
                    };
                    let mut alt = Some(&b.spells);
                    let mut hit = false;
                    while let Some(g) = alt {
                        let mut one = g.clone();
                        one.or = None;
                        if side(&one) {
                            hit = true;
                            break;
                        }
                        alt = g.or.as_deref();
                    }
                    hit
                }
        })
    }

    /// The characteristics `def` will have as a spell of `p`'s: its printed
    /// ones, with the colors and types that spells are given (Painter's
    /// Servant, Encroaching Mycosynth; CR 105.3, 601.3e).
    pub(crate) fn spell_chars(&self, def: crate::card::CardRef, p: PlayerId) -> Characteristics {
        let mut c = self.printed_elsewhere(def);
        self.add_zone_types_for(p, &mut c);
        c
    }

    /// `printed_matches` for `def` cast by `p` (`spell_chars`).
    fn spell_matches(
        &self,
        spells: u16,
        def: crate::card::CardRef,
        p: PlayerId,
        src: ObjId,
        mv: u32,
    ) -> bool {
        self.chars_match(spells, &self.spell_chars(def, p), mv, src)
    }

    /// Whether card `def`'s characteristics off the battlefield match the pooled
    /// filter `spells`, with source `src`'s choices filled in (a ban's
    /// filter: the mana value from the printed cost, X as 0 off the stack,
    /// CR 202.3e; the filter's other alternatives whole).
    fn printed_matches(&self, spells: u16, def: crate::card::CardRef, src: ObjId, mv: u32) -> bool {
        self.chars_match(spells, &self.printed_elsewhere(def), mv, src)
    }

    /// `printed_matches` for characteristics `c` with mana value `mv` (a
    /// spell cast this turn, `casts_this_turn`).
    fn chars_match(&self, spells: u16, c: &Characteristics, mv: u32, src: ObjId) -> bool {
        let f = self.with_source_chosen_filter(self.pool.filter(spells), src);
        // "Noncreature spells with {X} in their mana costs can't be cast."
        // (Gaddock Teeg): the card's own qualities too.
        let side = |g: &crate::card::ObjFilter| {
            g.matches_characteristics(c)
                && g.mana_value
                    .is_none_or(|(cmp, n)| cmp.holds(mv, u32::from(n)))
                && Self::card_quals_ok(&g.status, self.pool.get(c.def))
        };
        let mut alt = Some(&*f);
        while let Some(g) = alt {
            let mut one = g.clone();
            one.or = None;
            if side(&one) {
                return true;
            }
            alt = g.or.as_deref();
        }
        false
    }

    /// Whether a permission's spell filter `f` covers the card `card` of
    /// `owner`'s cast as `def`, with the characteristics `c` and mana value
    /// `mv`: what `ObjFilter::matches` sees, and the mana value and the
    /// card's own qualities ("that has cycling", Abandoned Sarcophagus),
    /// which it leaves to the state. Each alternative is judged whole.
    #[allow(clippy::too_many_arguments)] // the card, and whose permission
    pub(crate) fn card_covered(
        f: &crate::card::ObjFilter,
        card: ObjId,
        owner: PlayerId,
        c: &Characteristics,
        mv: u32,
        def: &crate::card::CardDef,
        source: Option<ObjId>,
        you: PlayerId,
    ) -> bool {
        let side = |g: &crate::card::ObjFilter| {
            g.mana_value
                .is_none_or(|(cmp, n)| cmp.holds(mv, u32::from(n)))
                && Self::card_quals_ok(&g.status, def)
                && g.matches(card, owner, c, source, Some(you))
        };
        if f.or.is_none() {
            return side(f);
        }
        std::iter::successors(Some(f), |g| g.or.as_deref()).any(|g| {
            let mut one = g.clone();
            one.or = None;
            side(&one)
        })
    }

    /// Whether card `id` can't enter the battlefield from its zone:
    /// "Creature cards in graveyards and libraries can't enter the
    /// battlefield." (`PlayerStaticKind::CantEnterFrom`). Judged by the card
    /// as it is there: what it would enter as (a copy) doesn't matter.
    pub fn enter_banned(&self, id: ObjId) -> bool {
        let Some(o) = self.objects.get(id) else {
            return false;
        };
        let zone = o.zone;
        // `def` is already the copy's when it enters as one. A card that
        // enters face down does so as a creature (CR 701.40a).
        let def = if self.pool.is_face_down(o.def) {
            o.def
        } else {
            o.card
        };
        matches!(zone, Zone::Graveyard | Zone::Library)
            && self.player_static_sources > 0
            && self.player_statics_of().any(|(_, kind, src)| {
                matches!(kind, crate::card::PlayerStaticKind::CantEnterFrom { cards, zones }
                    if zones.has(zone)
                        && self.printed_matches(cards, def, src, self.pool.get(def).mana_cost.mana_value()))
            })
    }

    /// Whether card `id` can't be cast from the zone it's in: "Players
    /// can't cast spells from graveyards or libraries."
    /// (`PlayerStaticKind::CantCastFrom`).
    /// Whether `p` can't cast `id` from where it is: "Until your next turn,
    /// your opponents can't cast spells from anywhere other than their
    /// hands." (`hand_only_casts`).
    pub fn cast_from_hand_only(&self, id: ObjId, p: PlayerId) -> bool {
        !self.hand_only_casts.is_empty()
            && self.objects.contains_key(id)
            && !self.in_own_hand(id, p)
            && self.hand_only_casts.iter().any(|q| *q != p)
    }

    pub fn cast_from_banned(&self, id: ObjId) -> bool {
        self.objects
            .get(id)
            .is_some_and(|o| self.cast_from_banned_as(id, o.def))
    }

    /// `cast_from_banned`, the spell having the characteristics of `def`,
    /// the face being cast (CR 715.3a-b: an Adventure cast from exile is
    /// an instant or sorcery spell; 712.11c).
    pub fn cast_from_banned_as(&self, id: ObjId, def: crate::card::CardRef) -> bool {
        let Some(o) = self.objects.get(id) else {
            return false;
        };
        let zone = o.zone;
        matches!(zone, Zone::Graveyard | Zone::Library | Zone::Exile)
            && self.player_static_sources > 0
            && self.player_statics_of().any(|(_, kind, src)| {
                matches!(kind, crate::card::PlayerStaticKind::CantCastFrom { spells, zones, .. }
                    if zones.has(zone)
                        && self.printed_matches(spells, def, src, self.pool.mana_value_cost(self.pool.get(def)).mana_value()))
            })
    }

    /// What `source` chose, as it is or last existed; when it has no choice
    /// of its own, `watch_chosen`'s.
    pub(crate) fn source_choice(&self, source: ObjId) -> Chosen {
        let own = self
            .objects
            .get(source)
            .map(|o| o.chosen)
            .or_else(|| self.lki.get(&source).map(|l| l.object.chosen))
            .unwrap_or_default();
        match self.watch_chosen {
            Some((s, c)) if s == source && own == Chosen::None => c,
            _ => own,
        }
    }

    /// `f` with the choice `src` made as it entered filled in ("the chosen
    /// number"); other filters as they are.
    fn with_source_chosen_filter<'f>(
        &self,
        f: &'f crate::card::ObjFilter,
        src: ObjId,
    ) -> std::borrow::Cow<'f, crate::card::ObjFilter> {
        if !f.chosen {
            return std::borrow::Cow::Borrowed(f);
        }
        let chosen = self.objects.get(src).map(|o| o.chosen).unwrap_or_default();
        std::borrow::Cow::Owned(f.with_chosen(chosen, &self.pool))
    }

    /// Whether an activated ability (`mana`: a mana ability) of `source`
    /// can't be activated by a chosen-name ban (Pithing Needle).
    pub fn name_cant_activate(&self, source: ObjId, mana: bool) -> bool {
        self.static_in_play(StaticKinds::CHOSEN_NAME) && {
            // The name it has now, not its definition's (CR 201.2). A Room
            // with both doors unlocked has both names (CR 709.5).
            self.name_banned(
                || self.current_name(source),
                |ban, _| match ban {
                    crate::card::NameBan::ActivateNonMana => !mana,
                    crate::card::NameBan::Activate => true,
                    crate::card::NameBan::Cast | crate::card::NameBan::CastOpponents => false,
                },
            )
        }
    }

    /// Whether `p` can't cast spells now: an opponent's "Your opponents
    /// can't cast spells during your turn." during that opponent's turn.
    pub fn cant_cast_spells(&self, p: PlayerId) -> bool {
        self.static_in_play(StaticKinds::SILENCE)
            && self.player_statics_of().any(|(who, kind, src)| match kind {
                crate::card::PlayerStaticKind::Silence {
                    players, during, ..
                } => {
                    self.silence_now(during, who, p, src)
                        && self.rule_players_include(players, who, src, p)
                }
                _ => false,
            })
    }

    /// Whether a `Silence` static of a source `who` controls applies now
    /// ("During combat", "During your turn").
    fn silence_now(
        &self,
        during: crate::card::SilenceWhen,
        who: PlayerId,
        p: PlayerId,
        src: ObjId,
    ) -> bool {
        match during {
            crate::card::SilenceWhen::Attacking => self.defending_player_of(src) == Some(p),
            crate::card::SilenceWhen::YourTurn => self.active_player == who,
            crate::card::SilenceWhen::NotOwnTurn => self.active_player != p,
            // CR 307.1: a main phase of their own turn, the stack empty.
            crate::card::SilenceWhen::NotSorcery => {
                self.active_player != p
                    || !self.stack.is_empty()
                    || !matches!(
                        self.step,
                        crate::turn::Step::PrecombatMain | crate::turn::Step::PostcombatMain
                    )
            }
            // CR 506.1: the combat phase's steps.
            crate::card::SilenceWhen::Combat => matches!(
                self.step,
                crate::turn::Step::BeginningOfCombat
                    | crate::turn::Step::DeclareAttackers
                    | crate::turn::Step::DeclareBlockers
                    | crate::turn::Step::FirstStrikeDamage
                    | crate::turn::Step::CombatDamage
                    | crate::turn::Step::EndOfCombat
            ),
        }
    }

    /// Whether `id` is a planeswalker now: "planeswalkers' loyalty
    /// abilities" aren't those of a permanent that is none (CR 606.2,
    /// Luxior, Giada's Gift).
    pub fn is_planeswalker(&self, id: ObjId) -> bool {
        self.characteristics(id)
            .is_some_and(|c| c.types.contains(CardType::Planeswalker))
    }

    /// `activation_silenced` for a mana ability.
    pub fn mana_silenced(&self, p: PlayerId, source: ObjId) -> bool {
        self.activation_silenced(p, source, true, false)
    }

    /// Whether `p` can't activate an activated ability (`mana`: a mana
    /// ability; `loyalty`: a loyalty ability) of `source` now: "During
    /// combat, players can't ... activate abilities that aren't mana
    /// abilities.", "During your turn, your opponents can't ... activate
    /// abilities of artifacts, creatures, or enchantments." (CR 101.2),
    /// "Enchanted player can't activate abilities that aren't mana
    /// abilities or loyalty abilities."
    pub fn activation_silenced(
        &self,
        p: PlayerId,
        source: ObjId,
        mana: bool,
        loyalty: bool,
    ) -> bool {
        self.static_in_play(StaticKinds::SILENCE)
            && self.player_statics_of().any(|(who, kind, src)| match kind {
                crate::card::PlayerStaticKind::OnlyManaLoyalty(players) => {
                    !mana && !loyalty && self.rule_players_include(players, who, src, p)
                }
                // "Players can't activate planeswalkers' loyalty
                // abilities." (The Immortal Sun).
                crate::card::PlayerStaticKind::NoLoyaltyAbilities => {
                    loyalty && self.is_planeswalker(source)
                }
                // "Players can't ... activate abilities of cards in
                // graveyards." (Ashes of the Abhorrent).
                crate::card::PlayerStaticKind::CantCastFrom {
                    zones,
                    activate: true,
                    ..
                } => self.objects.get(source).is_some_and(|o| zones.has(o.zone)),
                crate::card::PlayerStaticKind::Silence {
                    players,
                    during,
                    activate,
                } => {
                    (match activate {
                        crate::card::ActivateBan::None => false,
                        crate::card::ActivateBan::NonMana => !mana,
                        crate::card::ActivateBan::ArtifactsCreaturesEnchantments => {
                            self.objects
                                .get(source)
                                .is_some_and(|o| o.zone == Zone::Battlefield)
                                && self.characteristics(source).is_some_and(|c| {
                                    c.types.contains(CardType::Creature)
                                        || c.types.contains(CardType::Artifact)
                                        || c.types.contains(CardType::Enchantment)
                                })
                        }
                    }) && self.silence_now(during, who, p, src)
                        && self.rule_players_include(players, who, src, p)
                }
                _ => false,
            })
    }

    /// Note a permanent that could become a legend, or another one, with
    /// nothing entering (`legends_shift`): one not plainly its card, or
    /// with another face to turn to.
    pub(crate) fn note_legend_shift(&mut self, id: ObjId) {
        use crate::card::Layout;
        if self.legends_shift || !self.legends {
            return;
        }
        let Some(o) = self.objects.get(id) else {
            return;
        };
        self.legends_shift = (o.def != o.card
            || matches!(
                self.pool.get(o.def).layout,
                Layout::Transform | Layout::ModalDfc | Layout::Flip
            ))
            && (self.may_be_legendary(o.def)
                || self.may_be_legendary(o.card)
                || self
                    .face_status(id)
                    .and_then(|s| s.under)
                    .is_some_and(|u| self.may_be_legendary(u.def)));
    }

    /// Whether a definition, one of its faces, or one of its Room door
    /// states is legendary.
    pub(crate) fn may_be_legendary(&self, r: crate::card::CardRef) -> bool {
        let d = self.pool.get(r);
        d.is_legendary()
            || d.faces.iter().any(|f| self.pool.get(*f).is_legendary())
            || d.doors.as_ref().is_some_and(|x| {
                [x.root, x.left, x.right, x.both, x.none]
                    .into_iter()
                    .any(|s| self.pool.get(s).is_legendary())
            })
    }

    /// With two or more replacement effects in play, whether two of them
    /// could apply to one event, so that its player chooses the order (CR
    /// 616.1): two whose events are of one kind (`replaces_kind`). A
    /// battlefield "as this enters" effect applies only to its own permanent
    /// entering and is not counted (`DefFlags::has_replacements`); the
    /// entering permanent's own are judged where it enters.
    #[cold]
    #[inline(never)]
    fn replacements_may_meet(&self) -> bool {
        let mut seen = 0u16;
        let mut meets = |r: &crate::card::Replaces| {
            let k = replaces_kind(r);
            let met = seen & k != 0;
            seen |= k;
            met
        };
        if self.replacements.iter().any(|e| meets(&e.ability.replaces)) {
            return true;
        }
        // A permanent may have a replacement ability granted to it (as
        // `replace::candidates` looks).
        let granted = self.grant_sources > 0;
        for id in &self.battlefield {
            let o = &self.objects[*id];
            if !granted && !self.flags_of(o).has_replacements() {
                continue;
            }
            let Some(c) = self.characteristics(*id) else {
                continue;
            };
            for a in &c.abilities {
                if let crate::card::AbilityDef::Replacement(r) = self.pool.ability(*a)
                    && meets(&r.replaces)
                {
                    return true;
                }
            }
        }
        // An emblem's (Ajani Steadfast's).
        for id in &self.emblems {
            for a in &self.pool.get(self.objects[*id].def).ability_ids {
                if let crate::card::AbilityDef::Replacement(r) = self.pool.ability(*a)
                    && meets(&r.replaces)
                {
                    return true;
                }
            }
        }
        false
    }

    /// Whether a shield counter on a permanent (CR 122.1c) and another
    /// replacement effect could apply to one event: a permanent has a
    /// shield counter, and some replacement effect replaces damage or
    /// destruction (or is of a kind `replaces_kind` does not sort). Asked
    /// only after a shield counter has been put on a permanent this game.
    #[cold]
    #[inline(never)]
    fn shield_may_meet(&self) -> bool {
        if !self
            .battlefield
            .iter()
            .any(|id| self.objects[*id].counters(CounterKind::Shield) > 0)
        {
            return false;
        }
        // `replaces_kind`'s bits for damage and for destruction.
        let meets = |r: &crate::card::Replaces| replaces_kind(r) & (1 | 1 << 7) != 0;
        if self.replacements.iter().any(|e| meets(&e.ability.replaces)) {
            return true;
        }
        let granted = self.grant_sources > 0;
        self.battlefield.iter().any(|id| {
            let o = &self.objects[*id];
            (granted || self.flags_of(o).has_replacements())
                && self.characteristics(*id).is_some_and(|c| {
                    c.abilities.iter().any(|a| {
                        matches!(self.pool.ability(*a),
                            crate::card::AbilityDef::Replacement(r) if meets(&r.replaces))
                    })
                })
        })
    }

    /// Whether the exile an object brings by itself (`own_exile`) and
    /// another replacement of its move to a graveyard could meet, their
    /// controller choosing (CR 616.1): some effect in play replaces such
    /// moves with anything but a plain exile, and an object has its own, or
    /// something may resolve that gives it one.
    fn own_exile_may_meet(&self, action: Option<&crate::decision::Choice>) -> bool {
        use crate::card::{AbilityDef, Replacement, ReplacementAbility};
        // `replaces_kind`'s bit for a move to a graveyard.
        let other = |r: &ReplacementAbility| {
            replaces_kind(&r.replaces) & (1 << 4) != 0
                && !(r.replacement == Replacement::Instead(Zone::Exile) && r.then.is_empty())
        };
        let granted = self.grant_sources > 0;
        let met = self.replacements.iter().any(|e| other(&e.ability))
            || (self.replacement_sources > 0
                && self.battlefield.iter().any(|id| {
                    (granted || self.flags_of(&self.objects[*id]).has_replacements())
                        && self.characteristics(*id).is_some_and(|c| {
                            c.abilities.iter().any(|a| {
                                matches!(self.pool.ability(*a),
                                    AbilityDef::Replacement(r) if other(r))
                            })
                        })
                }));
        met && ((!self.stack.is_empty() && !self.stack_stays(action))
            || self.objects.values().any(|o| self.own_exile(o))
            || self.effects.iter().any(|e| {
                e.parts.iter().any(|m| {
                    matches!(m, crate::card::Modification::AddKeywords(ks)
                        if ks.contains(crate::card::Keyword::ExiledOnLeave))
                })
            }))
    }

    /// Whether `o` is exiled instead if it would be put into a graveyard,
    /// by its own card ("If this would be put into a graveyard from
    /// anywhere, exile it instead.", a disturbed card's back face, CR
    /// 702.146), by a finality counter (CR 122.1h), or because it was
    /// unearthed or returned so (CR 702.84a). Not whether it has lost the
    /// card's ability (`graveyard_exile_lost`), nor whether it has gained
    /// one (`gained_exile_on_leave`).
    pub(crate) fn own_exile(&self, o: &GameObject) -> bool {
        self.has_graveyard_exile(o)
            || (o.zone == Zone::Battlefield
                && (o.counters(CounterKind::Finality) > 0 || o.exile_on_leave()))
    }

    /// Whether an action with nothing new entering could meet the legend
    /// rule (CR 704.5j): two permanents share the name of a legend, or could
    /// come to. Each counts under every legendary name it could have without
    /// a copy effect resolving: the one it has, those of its faces (it
    /// transforms, flips, or turns with day and night), its card's (it is
    /// turned face up, or was a copy), and what it was before a copy effect
    /// that ends. Whose they are doesn't matter (control may change), and a
    /// phased-out one may phase in. What enters, or becomes a copy as a
    /// spell or ability resolves, is judged by the stack and land-play
    /// checks of `may_need_mid_decision`. With `returning`, the cards in
    /// exile until something leaves the battlefield are judged as if they
    /// were on it.
    #[cold]
    #[inline(never)]
    fn legends_may_meet(&self, returning: bool) -> bool {
        let mut names: SmallVec<[&str; 8]> = SmallVec::new();
        let phased = self.phased_out.iter().map(|x| x.id);
        let linked = self.linked_exiles.iter().filter(|_| returning);
        let linked = linked.map(|le| le.card);
        for id in self.battlefield.iter().copied().chain(phased).chain(linked) {
            let Some(o) = self.objects.get(id) else {
                continue;
            };
            let first = names.len();
            let mut met = false;
            let mut add = |name| {
                met |= names[..first].contains(&name);
                if !names[first..].contains(&name) {
                    names.push(name);
                }
            };
            if self.legend_of(o) {
                add(self.obj_name(o));
            }
            // Plainly its card, with one face: that name only.
            if o.def != o.card
                || !self.pool.get(o.def).faces.is_empty()
                || !self.temp_copies.is_empty()
            {
                let ended = self.temp_copies.iter().filter(|t| t.obj == id);
                let was = ended.map(|t| (t.def, t.except));
                for (def, except) in [(o.def, o.except), (o.card, None)].into_iter().chain(was) {
                    // "except it's legendary" goes for either face.
                    let made = self.any_except(except, |c| c.legendary);
                    let d = self.pool.get(def);
                    let faces = d.faces.iter().map(|f| self.pool.get(*f));
                    for d in std::iter::once(d).chain(faces) {
                        if made || d.is_legendary() {
                            add(d.name.as_str());
                        }
                    }
                }
            }
            if met {
                return true;
            }
        }
        false
    }

    /// Whether a permanent whose card has an "As this transforms" ability
    /// that asks something (`CardPool::transforms_ask`) could transform
    /// during `action`: one on the battlefield, one phased out, which may
    /// phase in on the wrong face (CR 702.145f), or a component of a merged
    /// permanent (CR 730.2i). One that isn't there yet can enter and turn
    /// over at once only as something resolves.
    #[cold]
    #[inline(never)]
    fn transforming_may_ask(&self, action: Option<&crate::decision::Choice>) -> bool {
        let phased = self.phased_out.iter().map(|x| &x.id);
        let merged = self.merged.iter().flat_map(|m| m.cards.iter());
        (!self.stack.is_empty() && !self.stack_stays(action))
            || self
                .battlefield
                .iter()
                .chain(phased)
                .chain(merged)
                .filter_map(|id| self.objects.get(*id))
                .any(|o| {
                    let card = self.pool.get(o.card);
                    card.asks_as_it_transforms()
                        || card
                            .faces
                            .iter()
                            .any(|f| self.pool.get(*f).asks_as_it_transforms())
                })
    }

    /// Whether a card exiled "until this leaves the battlefield" (CR
    /// 610.3), or until another permanent does (Calix, Destiny's Hand),
    /// could ask a question as it returns with nothing on the
    /// stack: a replacement could meet it, or the card chooses as it
    /// enters ("as this enters, choose", read ahead, entering as a copy),
    /// or it is legendary (CR 704.5j, against a legend in play or another
    /// returning with it).
    #[cold]
    #[inline(never)]
    fn linked_return_may_ask(
        &self,
        replacers: usize,
        action: Option<&crate::decision::Choice>,
    ) -> bool {
        // A card returning to its owner's hand (Kitesail Freebooter) asks
        // nothing: no replacement effect applies to a move to a hand
        // (`GameState::applies` knows moves to a graveyard or the
        // battlefield only).
        self.linked_exiles.iter().any(|le| {
            (le.until || le.host.is_some())
                && !le.to_hand
                && !le.to_graveyard
                && self.objects.get(le.card).is_some_and(|o| {
                    [o.def, o.card].into_iter().any(|r| {
                        let d = self.pool.get(r);
                        // Its own replacement and one in play: which
                        // applies first (CR 616.1). Two in play, or one
                        // that asks by itself, are judged apart.
                        (replacers >= 1
                            && (d.modifies_entering()
                                || d.compleated
                                || self.others_enter_may()))
                            || d.flags().has_enters_choice()
                            || d.read_ahead
                            // An Aura returning asks what it enchants (CR
                            // 303.4f).
                            || d.enchant().is_some()
                            // What its other abilities ask, they ask as
                            // they resolve, from the stack.
                            || (d.has_mid_choice() && d.modifies_entering())
                            // Its namesake must be there or return too, or
                            // enter from the stack.
                            || (d.is_legendary()
                                && ((!self.stack.is_empty() && !self.stack_stays(action))
                                    || self.legends_may_meet(true)))
                    })
                })
        })
    }

    /// Whether applying an action could ask a player a question in the
    /// middle of an event: which of several replacement effects applies
    /// first (CR 616.1; two or more effects must exist), or which legendary
    /// permanent to keep under the legend rule (CR 704.5j; two permanents
    /// that could be legends of one name, or something entering that could
    /// be one). The
    /// `Engine` snapshots the state before an action when this holds.
    #[allow(clippy::too_many_lines)] // one check per kind of question
    pub fn may_need_mid_decision(&self, action: Option<&crate::decision::Choice>) -> bool {
        if self.only_hands_priority_on(action) {
            return false;
        }
        let replacers = self.replacement_sources as usize + self.replacements.len();
        // A land play puts a permanent onto the battlefield with no spell
        // on the stack: a legendary land can meet its namesake (CR 704.5j)
        // and any land can meet a replacement effect as it enters.
        let land_play = match action {
            Some(crate::decision::Choice::PlayLand(id)) => self.objects.get(*id).is_some_and(|o| {
                let d = self.pool.get(o.def);
                (self.legendary_count >= 1 && d.is_legendary())
                    || (replacers >= 1 && d.modifies_entering())
                    || d.flags().has_enters_choice()
                    || d.flags().has_renames()
            }),
            // A modal double-faced card's land face (CR 712.12).
            Some(crate::decision::Choice::CastFace { card, face }) => self
                .objects
                .get(*card)
                .and_then(|o| self.pool.get(o.def).faces.get(usize::from(*face)))
                .is_some_and(|f| {
                    let d = self.pool.get(*f);
                    d.is_land()
                        && ((self.legendary_count >= 1 && d.is_legendary())
                            || (replacers >= 1 && d.modifies_entering())
                            || d.flags().has_enters_choice())
                }),
            // "As this creature enters or is turned face up, it becomes
            // your choice of ..." (Aquamorph Entity) asks as it turns up.
            Some(crate::decision::Choice::TurnFaceUp(id)) => self
                .objects
                .get(*id)
                .is_some_and(|o| self.pool.get(o.card).choose_face_up),
            // A mana ability resolves as it is activated and may ask for a
            // color (CR 605.3).
            // Or its cost takes several permanents of the player's choice
            // ("Sacrifice X Goats"), each asked as it is paid.
            Some(crate::decision::Choice::Activate { ability, .. }) => {
                self.pool.ability_asks(*ability)
                    || matches!(self.pool.ability(*ability),
                        crate::card::AbilityDef::Activated(a) if a.cost.picks_many())
            }
            _ => false,
        };
        land_play
            // Muldrotha asks however the card is cast: prototyped, for
            // impending, as a face.
            || (self.pool.each_type_grants
                && self.player_static_sources > 0
                && action
                    .and_then(crate::decision::Choice::card)
                    .is_some_and(|id| self.grave_type_may_ask(id)))
            // A card begun on the battlefield from the opening hand (CR
            // 103.6a) enters like any permanent: "As this enchantment
            // enters, choose a creature type" (Leyline of Transformation,
            // CR 614.12) asks then. Once per such card a game.
            || matches!(self.flow, Flow::OpeningHand { .. })
            // The cards a restart left in exile enter as the first turn
            // begins (CR 727.4), at whatever pregame action ends it.
            || self.restart_return.is_some()
            // A spell whose resolution ends once the spells it lets a
            // player cast have been cast may ask as it leaves the stack.
            || self
                .exile_casts
                .as_ref()
                .is_some_and(|e| e.unfinished.is_some())
            // A spell or ability that turns a face-down permanent face up
            // as it resolves: one that chooses as it turns up asks then.
            || (self.enters_choice_cards > 0
                && self.face_down_count > 0
                && !self.stack.is_empty()
                && !self.stack_stays(action))
            // A mana-boost trigger (CR 605.1b) resolves while mana is paid
            // and may ask for a color, during any payment.
            || self.mana_trigger_sources > 0
            || self.rare_mid_choices()
            // A player who pays by hand is asked during any payment.
            || self.pay_asks != 0
            || (self.altars && self.activated_sources > 0)
            // Unspent mana that would be lost becomes red or colorless,
            // the player's choice (CR 616.1), as a step ends.
            || (self.player_static_sources >= 2 && self.lost_mana_choice())
            || self.dredge_cards > 0
            || self.grave_order_cards > 0
            // "can't attack unless you sacrifice two Islands": which ones
            // is asked as the attackers are declared (CR 508.1h).
            // "You may exert this creature as it attacks" likewise (CR
            // 508.1g).
            || (self.attack_cost_cards + self.attack_option_cards > 0
                && matches!(
                    self.flow,
                    Flow::DeclareAttackers { .. } | Flow::AttackTargets { .. }
                ))
            // Which permanents tap for an attack or block tax is asked as
            // it is paid (CR 508.1h, 509.1g).
            || (self.attack_rule_sources > 0
                && matches!(
                    self.flow,
                    Flow::DeclareAttackers { .. }
                        | Flow::AttackTargets { .. }
                        | Flow::DeclareBlockers { .. }
                ))
            // Nephalia Academy asks as a discard happens.
            || self.discard_top_cards > 0
            // A cost of several permanents of the player's choice asks
            // for each as it is paid (CR 601.2h): a spell's, at whichever
            // action finishes casting it, or an ability's being activated
            // (its X or targets still to choose).
            || (self.pick_cost_cards > 0 && self.picked_cost_may_be_paid(action))
            || (!matches!(self.flow, Flow::Priority)
                && self
                    .stack
                    .last()
                    .and_then(|t| self.objects.get(*t))
                    .and_then(|o| o.ability)
                    .is_some_and(|a| {
                        matches!(self.pool.ability(a.ability),
                            crate::card::AbilityDef::Activated(ab) if ab.cost.picks_many())
                    }))
            || (self.own_graveyard_replacers > 0 && replacers >= 1)
            // "If that spell would be put into your graveyard, exile it
            // instead" and another replacement of the same move, the card's
            // own included, as the spell resolves or is countered.
            || ((self.own_graveyard_replacers > 0 || replacers >= 1)
                && !self.stack.is_empty()
                && !self.stack_stays(action)
                && self.stack.iter().any(|s| self.exiled_for_graveyard(*s)))
            || (replacers >= 1 && self.own_exile_may_meet(action))
            // "If you would draw a card, instead look at the top three
            // cards ...": any draw may ask (Tomorrow, Azami's Familiar).
            // "you may prevent X of that damage" (Battletide Alchemist):
            // an optional replacement asks as it would apply.
            // Only while a replacement effect that could ask is in play:
            // the pool having such a card is not enough, or every game
            // with any replacement effect copies the state before every
            // action.
            || ((self.pool.draw_effects || self.pool.may_replacements)
                && replacers >= 1
                && self.asking_replacement_in_play())
            // Kira Nerys: a creature entering attacking asks what it
            // attacks, during combat.
            || (self.pool.enters_attacking
                && replacers >= 1
                && self.combat.is_some()
                && self.asking_replacement_in_play())
            // "As this permanent transforms into Curse of Leeches, attach
            // it to a player.": whenever it may transform, the untap
            // step's change of day and night included.
            || (self.as_transforms_cards
                && self.pool.transforms_ask
                && self.transforming_may_ask(action))
            // What enters as a copy of a Clone that copied nothing (Mystic
            // Reflection, Infinite Reflection) may then copy something
            // itself (CR 616.1f), by whatever it enters.
            || (self.enters_choice_cards > 0
                && ((self.enter_as_host_cards && self.replacement_sources > 0)
                    || self.replacements.iter().any(|r| {
                        r.ability.replacement == crate::card::Replacement::EnterAsCopyOfChosen
                    })))
            // What Guile exiles may be played, and Cover of Winter's
            // prevention is divided.
            || (self.pool.one_off_statics
                && (self.player_static_sources > 0 || self.granted_player_statics > 0)
                && self.one_off_static_may_ask(action))
            // "flip two coins and ignore one" (Krark's Thumb) asks which
            // as a coin is flipped, by whatever resolves.
            || (self.pool.coin_ignorers
                && self.replacement_sources >= 1
                && !self.stack.is_empty()
                && !self.stack_stays(action)
                && self.asking_replacement_in_play())
            // "If damage is prevented this way, you may have Channel Harm
            // deal that much damage to target creature.": a spell's
            // stored prevention asks as whatever damage it meets is dealt.
            || (!self.replacements.is_empty()
                && self
                    .replacements
                    .iter()
                    .any(|r| r.ability.then.iter().any(crate::card::Effect::asks)))
            // A card exiled "until this leaves the battlefield" comes back
            // with no spell or ability on the stack, at whatever event
            // removes its exiler (combat damage, a sacrifice): if a card
            // in the game chooses as it enters, or a replacement or a
            // legend could meet it, any action may ask.
            // Only a card exiled "until" comes back by itself, and only
            // what that card is decides whether its entering asks (most
            // linked exiles in random games are other cards: checking
            // the whole game's counts snapshotted every action).
            || (!self.linked_exiles.is_empty() && self.linked_return_may_ask(replacers, action))
            // Two replacement effects that could apply to one event
            // (CR 616.1).
            || (replacers >= 2 && self.replacements_may_meet())
            // Which damage a limited shield takes is asked as more than it
            // can take is dealt at once (CR 615.7).
            || self.limited_shield_up()
            // A shield counter is one too (CR 122.1c), counted in neither.
            || (self.shield_counters && replacers >= 1 && self.shield_may_meet())
            || ((self.legendary_count >= 2 || self.legends_shift) && self.legends_may_meet(false))
            // An effect can make a permanent legendary or name it at any
            // time (CR 704.5j then asks which to keep).
            || self.renamed
            || self.token_copy_sources > 0
            // A spell that gained riot asks as it enters.
            || self.rare.as_ref().is_some_and(|r| !r.riots.is_empty())
            // What is on the stack asks only as it resolves: not during an
            // action that leaves it be (`stack_stays`).
            || (!self.stack.is_empty() && !self.stack_stays(action) && self.stack.iter().any(|id| {
                let o = &self.objects[*id];
                let d = self.pool.get(o.def);
                // A spell or ability that asks something as it resolves
                // ("you may", enter as a copy), a legendary spell that
                // could meet its namesake (CR 704.5j), or one that puts a
                // permanent onto the battlefield whose own "enters with"
                // replacement (CR 614.1c) could meet one already in play.
                // What an ability returns from exile or copies is not known
                // until it resolves, so it could also be a legend meeting
                // its namesake. A copy could become legendary, which
                // `has_mid_choice` covers. An ability is judged by itself:
                // a copy's exceptions can add one its definition does not
                // have.
                // With a card that chooses as it enters ("As this land
                // enters, choose a color", CR 614.12) in the game, so may
                // anything that puts a permanent onto the battlefield.
                // Nor is what enters at once, which may have static
                // abilities whose order is asked (CR 613.7m).
                let choosers = self.enters_choice_cards > 0 || self.pool.timestamps_matter;
                // The same goes for a legend anywhere in the game: two of a
                // name can enter together (Slimefoot and Squee returning
                // another), so none need be on the battlefield yet.
                let entering_asks = choosers || replacers >= 1 || self.legends;
                match o.ability {
                    Some(a) => {
                        self.pool.ability_asks(a.ability)
                            || (entering_asks && self.pool.ability_enters(a.ability))
                    }
                    None => {
                        d.has_mid_choice()
                            // Bought back, rebounding, or to be exiled as
                            // it resolves: which of two such effects
                            // applies is asked (CR 616.1).
                            || match self.own_ways(*id) {
                                0 => false,
                                w => replacers >= 1 || w.count_ones() >= 2,
                            }
                            // What a card spliced onto it asks (CR
                            // 702.47b).
                            || (!self.splices.is_empty()
                                && self.splices.iter().filter(|s| s.spell == *id).any(|s| {
                                    s.cards.iter().any(|(_, c)| {
                                        let d = self.pool.get(*c);
                                        d.has_mid_choice()
                                            || (entering_asks
                                                && d.ability_ids
                                                    .iter()
                                                    .any(|a| self.pool.ability_enters(*a)))
                                    })
                                }))
                            // "All nonland permanents are legendary."
                            // (Leyline of Singularity): the legend rule
                            // asks as it enters, before `renamed` is set.
                            || d.flags().has_renames()
                            || (self.legendary_count >= 1 && d.is_legendary())
                            || (replacers >= 1 && (d.modifies_entering() || d.compleated))
                            // "Other Spiders you control have riot."
                            // (Spider-Punk): another permanent's "you may"
                            // as this one enters.
                            || (replacers >= 1 && choosers && self.others_enter_may())
                            // A spell that makes a token copy or returns
                            // a card to the battlefield (Self-Reflection
                            // copying a legendary creature) is judged like
                            // an ability that does.
                            || (entering_asks
                                && d.ability_ids.iter().any(|a| self.pool.ability_enters(*a)))
                            // The cards spliced onto it (CR 702.47a) ask
                            // what they would ask by themselves.
                            || self.splices.iter().filter(|s| s.spell == *id).any(|s| {
                                s.cards.iter().any(|(_, card)| {
                                    let d = self.pool.get(*card);
                                    d.has_mid_choice()
                                        || (entering_asks
                                            && d.ability_ids
                                                .iter()
                                                .any(|a| self.pool.ability_enters(*a)))
                                })
                            })
                    }
                }
            }))
    }

    /// For `may_need_mid_decision`: whether `action` is a pass that gives
    /// the next player priority and does nothing else (the commonest
    /// action). Nothing resolves or is paid, and with no state-based
    /// action, trigger or offered cast waiting nothing else happens before
    /// that player decides.
    #[inline]
    fn only_hands_priority_on(&self, action: Option<&crate::decision::Choice>) -> bool {
        matches!(action, Some(crate::decision::Choice::Pass))
            && self.stack_stays(action)
            && !self.sba_dirty
            && self.pending_triggers.is_empty()
            && self.state_trigger_sources == 0
            && self.granted_state_triggers == 0
            && self.exile_casts.is_none()
            && self.rare.is_none()
            && self.restart.is_none()
            && !self.desig.live
    }

    /// For `may_need_mid_decision`, with cards in the game whose cost is
    /// several things of the player's choice (`pick_cost_cards`): whether
    /// `action` could be one that pays such a cost. An attack or block pays
    /// no spell's cost (what it does cost is judged apart), nor does
    /// damage dealt, a land played, or an ability activated with no spell
    /// being cast (the ability's own is judged apart). A card cast from the
    /// hand in the plain way, or a target chosen for a spell cast without
    /// an alternative cost, pays its own cost, to which only what is on the
    /// battlefield or spliced from the hand can add.
    #[cold]
    #[inline(never)]
    fn picked_cost_may_be_paid(&self, action: Option<&crate::decision::Choice>) -> bool {
        use crate::card::AbilityDef;
        use crate::decision::Choice;
        // Whether the spell's own cost is such a one; `None` if not known.
        // The front of a card with other faces may be cast for theirs.
        let own = |o: &GameObject| {
            let d = self.pool.get(o.def);
            d.faces.is_empty().then_some(d.pick_cost)
        };
        let own = match (&self.flow, action) {
            (_, None | Some(Choice::Pass))
            | (
                Flow::DeclareAttackers { .. }
                | Flow::AttackTargets { .. }
                | Flow::DeclareBlockers { .. }
                | Flow::AssignDamage { .. }
                | Flow::OrderTriggers { .. }
                | Flow::Mulligan { .. }
                | Flow::Bottoming { .. },
                _,
            )
            | (Flow::Priority, Some(Choice::PlayLand(_))) => {
                return false;
            }
            // Its own cost is judged apart, as below.
            (Flow::Priority, Some(Choice::Activate { .. })) => Some(false),
            (Flow::Priority, Some(Choice::Cast(id))) => self
                .objects
                .get(*id)
                .filter(|o| o.zone == Zone::Hand)
                .and_then(own),
            (Flow::Casting { spell, .. }, _) => match self.objects.get(*spell) {
                // An ability: its own cost is judged apart, but a mana
                // ability that pays for it may ask (Molt Tender).
                Some(o) if o.ability.is_some() => Some(false),
                Some(o) if o.alt == AltCast::None => own(o),
                _ => None,
            },
            _ => None,
        };
        let Some(own) = own else {
            return true;
        };
        own || self.grant_sources > 0
            || !self.emblems.is_empty()
            || !self.splices.is_empty()
            || self.exile_casts.is_some()
            || !self.grave_cast_spells.is_empty()
            || !self.grave_turn_grants.is_empty()
            || self.battlefield.iter().any(|id| {
                let o = &self.objects[*id];
                [o.def, o.card].into_iter().any(|r| {
                    let d = self.pool.get(r);
                    d.pick_cost && d.abilities.iter().any(AbilityDef::lends_picked_cost)
                })
            })
            || self.players.iter().any(|p| {
                p.hand.iter().any(|id| {
                    let d = self.pool.get(self.objects[*id].def);
                    d.pick_cost && d.splice.is_some()
                })
            })
    }

    /// For `may_need_mid_decision`: whether some replacement effect in
    /// play could ask a question as it applies, by itself. Looked for
    /// among the stored effects and the abilities of permanents and
    /// emblems, the sources `replacement_sources` and `replacements` count
    /// (as `replace::candidates` looks). Only the kinds `plain_replacement`
    /// lists are known not to ask; a card whose replacement works from a
    /// graveyard, or applies to itself wherever it is, counts as asking.
    #[cold]
    #[inline(never)]
    fn asking_replacement_in_play(&self) -> bool {
        use crate::card::AbilityDef;
        if self.graveyard_static_cards > 0
            || self.own_graveyard_replacers > 0
            || self
                .replacements
                .iter()
                .any(|e| !plain_replacement(&e.ability))
        {
            return true;
        }
        if self.replacement_sources == 0 {
            return false;
        }
        let asks = |a: &crate::card::AbilityId| matches!(self.pool.ability(*a), AbilityDef::Replacement(r) if !plain_replacement(r));
        // A permanent may have a replacement ability granted to it.
        let granted = self.grant_sources > 0;
        self.battlefield.iter().any(|id| {
            (granted || self.flags_of(&self.objects[*id]).has_replacements())
                && self
                    .characteristics(*id)
                    .is_some_and(|c| c.abilities.iter().any(asks))
        }) || self.emblems.iter().any(|id| {
            self.pool
                .get(self.objects[*id].def)
                .ability_ids
                .iter()
                .any(asks)
        })
    }

    /// For `rare_mid_choices`: whether two effects that change how many
    /// counters a player gets could be in play (two replacements, two
    /// player-level static abilities, or one of each; `replace::player_counters` asks
    /// their order).
    fn player_counter_mods_in_play(&self) -> bool {
        use crate::card::{AbilityDef, PlayerStaticKind, Replacement, Replaces};
        let static_mod = |k: PlayerStaticKind| {
            matches!(
                k,
                PlayerStaticKind::GetCountersPlusOne
                    | PlayerStaticKind::EnergyPlusOne
                    | PlayerStaticKind::PoisonOnce
            )
        };
        let mut n = usize::from(self.player_static_in_play(static_mod));
        // Two such static abilities (Melira and Winding Constrictor).
        if n > 0 && self.player_static_sources >= 2 {
            let own = |id: &ObjId| {
                self.own_abilities(*id)
                    .iter()
                    .filter(|a| {
                        matches!(self.pool.ability(**a),
                            AbilityDef::PlayerStatic { kind, .. } if static_mod(*kind))
                    })
                    .count()
            };
            n = n.max(self.player_static_ids().iter().map(own).sum());
        }
        let granted = self.grant_sources > 0;
        for id in &self.battlefield {
            let o = &self.objects[*id];
            if !granted && !self.flags_of(o).has_replacements() {
                continue;
            }
            let Some(c) = self.characteristics(*id) else {
                continue;
            };
            n += c
                .abilities
                .iter()
                .filter(|a| {
                    matches!(self.pool.ability(**a), AbilityDef::Replacement(r)
                        if matches!(r.replaces, Replaces::AnyCounters { .. })
                            && matches!(r.replacement, Replacement::Double | Replacement::HalfDown))
                })
                .count();
        }
        n >= 2
    }

    /// Whether a player-level static ability of a kind `is` accepts could
    /// be in force: what `player_statics_of` gives, whatever its
    /// conditions say now (an action may change that). With such
    /// abilities granted, any could be.
    pub(crate) fn player_static_in_play(
        &self,
        is: impl Fn(crate::card::PlayerStaticKind) -> bool,
    ) -> bool {
        if self.player_static_sources == 0 && self.granted_player_statics == 0 {
            return false;
        }
        let ids = self.player_static_ids();
        if self.granted_player_statics > 0
            || (self.pool.static_player_grants
                && ids.iter().any(|id| self.may_grant_player_static(*id)))
        {
            return true;
        }
        ids.iter().any(|id| {
            self.own_abilities(*id).iter().any(|a| {
                matches!(self.pool.ability(*a),
                        crate::card::AbilityDef::PlayerStatic { kind, .. } if is(*kind))
            })
        })
    }

    /// For `may_need_mid_decision`: whether `card`, cast from a graveyard
    /// by an "each permanent type" permission (Muldrotha), is a spell of
    /// several permanent types, asking which it counts as as the cast
    /// begins.
    #[cold]
    #[inline(never)]
    fn grave_type_may_ask(&self, card: ObjId) -> bool {
        use crate::card::{CardType, TypeSet};
        let several = |d: &crate::card::CardDef| {
            !d.is_land()
                && d.types_elsewhere()
                    .intersection(TypeSet::of([
                        CardType::Artifact,
                        CardType::Enchantment,
                        CardType::Planeswalker,
                        CardType::Battle,
                        CardType::Creature,
                    ]))
                    .len()
                    > 1
        };
        self.objects.get(card).is_some_and(|o| {
            let d = self.pool.get(o.def);
            o.zone == Zone::Graveyard
                && (several(d) || d.faces.iter().any(|f| several(self.pool.get(*f))))
        })
    }

    /// For `may_need_mid_decision`, questions any action may bring with a
    /// rare card in the game: a merged permanent's owner orders its cards
    /// as they go to a library or graveyard (CR 730.3); counters given to
    /// a player with two replacements of them (Vorinclex and Winding
    /// Constrictor) ask their order; what replaces a loss of the game
    /// (Lich's Mirror, Exquisite Archangel) asks which of two applies, and
    /// whether a creature dying in the same check does so first.
    fn rare_mid_choices(&self) -> bool {
        !self.merged.is_empty()
            // The order of its two cards (CR 712.21a).
            || !self.melded.is_empty()
            || (self.pool.player_counter_mods
                && ((self.replacement_sources >= 1 && self.player_static_sources >= 1)
                    || self.replacement_sources >= 2
                    || self.player_static_sources >= 2)
                && (self.player_counter_mods_in_play() || self.asking_replacement_in_play()))
            || (self.pool.loss_replacers
                && self.player_static_sources > 0
                && self.player_static_in_play(|k| {
                    matches!(
                        k,
                        crate::card::PlayerStaticKind::ShuffleInsteadOfLosing
                            | crate::card::PlayerStaticKind::ExileInsteadOfLosing
                    )
                }))
    }

    /// Whether a permanent on the battlefield has a "you may" replacement
    /// of other permanents entering ("Other Spiders you control have
    /// riot.", Spider-Punk). Only asked with an enters-choice card in the
    /// game and a replacement source on the battlefield.
    #[cold]
    #[inline(never)]
    fn others_enter_may(&self) -> bool {
        self.battlefield.iter().any(|id| {
            self.pool
                .get(self.objects[*id].def)
                .abilities
                .iter()
                .any(|a| {
                    a.enters_may()
                        && matches!(a, crate::card::AbilityDef::Replacement(r)
                        if matches!(r.replaces, crate::card::Replaces::OthersEnter { .. }))
                })
        })
    }

    /// Whether `action` leaves the stack as it is, nothing on it resolving:
    /// a pass that hands priority on (not the last of the players' passes
    /// in succession, CR 117.4), casting a spell or activating an ability
    /// (it goes on top, CR 601.2a, 602.2a; a mana ability resolves at once,
    /// and `may_need_mid_decision` judges it by itself), or choosing a
    /// target for one being cast (CR 601.2c).
    pub(crate) fn stack_stays(&self, action: Option<&crate::decision::Choice>) -> bool {
        use crate::decision::Choice;
        match action {
            Some(Choice::Pass) => {
                matches!(self.flow, Flow::Priority)
                    && usize::from(self.consecutive_passes) + 1 < self.players_in_game().count()
            }
            Some(
                Choice::Cast(_)
                | Choice::CastEvoke(_)
                | Choice::CastDash(_)
                | Choice::CastFree(_)
                | Choice::CastFreePrototyped(_)
                | Choice::CastPermitted(_)
                | Choice::CastFlashback(_)
                | Choice::CastEscaped(_)
                | Choice::CastOffered { .. }
                | Choice::CastWarp(_)
                | Choice::CastSneak(_)
                | Choice::CastAlt(_)
                | Choice::CastFaceAlt { .. }
                | Choice::CastFaceFree { .. }
                | Choice::CastBestow(_)
                | Choice::CastMutate(_)
                | Choice::CastOverload(_)
                | Choice::CastAwaken(_)
                | Choice::CastWebSlinging(_)
                | Choice::CastImpending(_)
                | Choice::CastDisturb(_)
                | Choice::Activate { .. },
            ) => matches!(self.flow, Flow::Priority),
            Some(Choice::Target(_)) => matches!(self.flow, Flow::Casting { .. }),
            _ => false,
        }
    }

    /// The cards in `p`'s graveyard: a token there until the next
    /// state-based check is not a card (CR 111.8, 704.5d).
    /// Cards in every player's exile ("there are seven or more cards in
    /// exile"); a token there is not a card (CR 111.8).
    pub fn cards_in_exile(&self) -> usize {
        self.players
            .iter()
            .flat_map(|p| p.exile.iter())
            .filter(|id| self.objects[**id].kind != ObjKind::Token)
            .count()
    }

    /// The cards in `p`'s hand. A token returned there isn't a card (CR
    /// 108.2b), though it is in the hand until state-based actions are next
    /// checked (CR 704.5d).
    pub fn cards_in_hand(&self, p: PlayerId) -> usize {
        let hand = &self.player(p).hand;
        if self.stray_tokens.is_empty() {
            return hand.len();
        }
        hand.iter()
            .filter(|id| self.objects[**id].kind != ObjKind::Token)
            .count()
    }

    pub fn cards_in_graveyard(&self, p: PlayerId) -> usize {
        self.player(p)
            .graveyard
            .iter()
            .filter(|id| self.objects[**id].kind != ObjKind::Token)
            .count()
    }

    /// Permanent types (CR 110.4a) among the cards in `p`'s graveyard.
    pub fn permanent_types_in_graveyard(&self, p: PlayerId) -> u32 {
        use crate::card::CardType;
        let permanent = crate::card::TypeSet::of([
            CardType::Artifact,
            CardType::Battle,
            CardType::Creature,
            CardType::Enchantment,
            CardType::Land,
            CardType::Planeswalker,
        ]);
        let mut types = crate::card::TypeSet::default();
        for g in &self.player(p).graveyard {
            let o = &self.objects[*g];
            if o.kind != ObjKind::Token {
                types = types.union(self.card_types(o));
            }
        }
        u32::try_from(permanent.iter().filter(|t| types.contains(*t)).count()).unwrap_or(u32::MAX)
    }

    /// Graveyards with at least `n` cards in them ("for each graveyard with
    /// seven or more cards in it").
    pub fn graveyards_with_at_least(&self, n: u32) -> u32 {
        u32::try_from(
            self.players_in_game()
                .filter(|p| self.cards_in_graveyard(*p) >= n as usize)
                .count(),
        )
        .unwrap_or(u32::MAX)
    }

    /// Federation: "the number of creature types among non-Borg creatures
    /// you control" (CR 205.3m), each type once; a changeling has every
    /// creature type the pool knows.
    fn creature_types_among(&self, group: &[(ObjId, Characteristics)]) -> u32 {
        if group
            .iter()
            .any(|(_, c)| crate::layers::creature_type_count(c) == u32::MAX)
        {
            let first = 5 + crate::card::NONCREATURE_SUBTYPES.len();
            let all = self.pool.subtype_count().saturating_sub(first);
            return u32::try_from(all).unwrap_or(u32::MAX);
        }
        let mut seen: SmallVec<[crate::card::Subtype; 16]> = SmallVec::new();
        for (_, c) in group {
            for s in &c.subtypes {
                if s.is_creature_type() && !seen.contains(s) {
                    seen.push(*s);
                }
            }
        }
        u32::try_from(seen.len()).unwrap_or(u32::MAX)
    }

    /// A count over a group of permanents with their characteristics
    /// (`CountExpr::ColorsAmong` and the like): colors, card types,
    /// counters, kinds of counters, different powers, or the most that
    /// share a creature type. 0 for any other count.
    pub fn group_count(
        &self,
        expr: &crate::card::CountExpr,
        group: &[(ObjId, Characteristics)],
    ) -> u32 {
        use crate::card::CountExpr;
        let n = match expr {
            CountExpr::ColorsAmong(_) => {
                let mut seen = crate::mana::ColorSet::default();
                for (_, c) in group {
                    for col in c.colors.iter() {
                        seen = seen.with(col);
                    }
                }
                seen.iter().count()
            }
            // Federation: "the number of creature types among non-Borg
            // creatures you control" (CR 205.3m), each type once.
            CountExpr::CreatureTypesAmong(_) => return self.creature_types_among(group),
            CountExpr::CardTypesAmong(_) => {
                return group
                    .iter()
                    .fold(crate::card::TypeSet::default(), |acc, (_, c)| {
                        acc.union(c.types)
                    })
                    .len();
            }
            CountExpr::CountersAmong(kind, _) => {
                return group
                    .iter()
                    .map(|(id, _)| self.objects[*id].counters(*kind))
                    .fold(0u32, u32::saturating_add);
            }
            CountExpr::CounterKindsAmong(_) => {
                let mut kinds: SmallVec<[CounterKind; 8]> = SmallVec::new();
                for (id, _) in group {
                    for (k, n) in &self.objects[*id].counters {
                        if *n > 0 && !kinds.contains(k) {
                            kinds.push(*k);
                        }
                    }
                }
                kinds.len()
            }
            CountExpr::DifferentPowers(_) => {
                let mut v: SmallVec<[i32; 16]> = group.iter().map(|(_, c)| c.power()).collect();
                v.sort_unstable();
                v.dedup();
                v.len()
            }
            // CR 702.73a: a changeling (or "all creature types") shares
            // each type; with no other types they share them all.
            CountExpr::SharingCreatureType(_) => {
                let all = Characteristics::every_creature_type;
                let every = group.iter().filter(|(_, c)| all(c)).count();
                let mut best = every;
                let mut seen: SmallVec<[crate::card::Subtype; 16]> = SmallVec::new();
                for (_, c) in group.iter().filter(|(_, c)| !all(c)) {
                    for s in &c.subtypes {
                        if s.is_creature_type() && !seen.contains(s) {
                            seen.push(*s);
                            let n = group
                                .iter()
                                .filter(|(_, d)| !all(d) && d.subtypes.contains(s))
                                .count();
                            best = best.max(n + every);
                        }
                    }
                }
                best
            }
            // CR 205.3j.
            CountExpr::PlaneswalkerTypesAmong(_) => {
                let mut seen: SmallVec<[crate::card::Subtype; 8]> = SmallVec::new();
                for (_, c) in group {
                    for s in &c.subtypes {
                        if s.is_planeswalker_type() && !seen.contains(s) {
                            seen.push(*s);
                        }
                    }
                }
                seen.len()
            }
            // "different color pairs among permanents ... that are exactly
            // two colors".
            CountExpr::ColorPairsAmong(_) => {
                let mut seen: SmallVec<[crate::mana::ColorSet; 10]> = SmallVec::new();
                for (_, c) in group {
                    if c.colors.count() == 2 && !seen.contains(&c.colors) {
                        seen.push(c.colors);
                    }
                }
                seen.len()
            }
            _ => 0,
        };
        u32::try_from(n).unwrap_or(u32::MAX)
    }

    /// Current characteristics of an object, computed through the layers
    /// (CR 613). Cached per `cversion`. Objects off the battlefield have
    /// their copiable values and the types statics give them there
    /// (`add_zone_types`), the only effect the engine applies elsewhere.
    pub fn characteristics(&self, id: ObjId) -> Option<Characteristics> {
        let obj = self.objects.get(id)?;
        if obj.zone != Zone::Battlefield {
            let mut c = self.base_characteristics(obj);
            self.add_spell_changes(id, obj, &mut c);
            // CR 604.3: a characteristic-defining ability functions in
            // every zone (Maro in a hand, Tarmogoyf in a library).
            if self.pool.get(obj.def).has_cda() {
                self.cda_off_battlefield(id, obj, &mut c);
            }
            return Some(c);
        }
        if self.damage_judging
            && let Some(c) = self.frozen_characteristics(id)
        {
            return Some(c);
        }
        // The hit path stays small: called about 4,000 times a game, its
        // register saves and stack frame were a fifth of its cost while the
        // miss path (a layer pass) was inline.
        let cache = self.cache.0.borrow();
        let Some((v, derived)) = cache.as_ref() else {
            drop(cache);
            return self.characteristics_miss(id, obj);
        };
        if *v != self.cversion
            || (self.top_static_sources > 0 && self.cache.2.get() != self.top_key())
        {
            drop(cache);
            return self.characteristics_miss(id, obj);
        }
        // `Printed` is only derived when no battlefield object has an
        // `except` (layers::compute_battlefield), so the printed values are
        // the copiable values here; skipping the check keeps this hot path
        // a plain copy.
        debug_assert!(
            !matches!(derived, Derived::Printed)
                || (obj.except.is_none() && obj.sized.is_printed())
        );
        let out = match derived {
            Derived::Printed => Some(self.printed(obj.def)),
            Derived::Battlefield(map) => map.get(&id).copied(),
        };
        drop(cache);
        #[cfg(debug_assertions)]
        self.check_cache_hit(id, obj, out);
        out
    }

    /// The permanent `id` as it was before the damage being dealt at once
    /// (`damage_frozen`).
    #[cold]
    #[inline(never)]
    fn frozen_characteristics(&self, id: ObjId) -> Option<Characteristics> {
        self.damage_frozen
            .iter()
            .find(|(x, _)| *x == id)
            .map(|(_, c)| *c)
    }

    /// The power and toughness the characteristic-defining ability of
    /// `obj`, off the battlefield, gives it (CR 604.3): worked out by a
    /// layer pass as far as layer 7a (`layers::off_battlefield_pt`), and
    /// kept for the state's `version`. Inside a layer pass a card off the
    /// battlefield keeps its printed values (a pass doesn't start another).
    #[cold]
    #[inline(never)]
    fn cda_off_battlefield(&self, id: ObjId, obj: &GameObject, c: &mut Characteristics) {
        let pool = &self.pool;
        let cda = c.abilities.iter().any(|a| {
            matches!(pool.ability(*a), crate::card::AbilityDef::Static(s)
            if s.parts.iter().any(|m| matches!(
                m,
                crate::card::Modification::CdaPt { granted: false, .. }
            )))
        });
        if !cda || crate::layers::in_pass() {
            return;
        }
        if let Some(&(_, _, p, t)) = self
            .cache
            .5
            .borrow()
            .iter()
            .find(|e| e.0 == self.version && e.1 == id)
        {
            c.power = p;
            c.toughness = t;
            return;
        }
        let Some((p, t)) = crate::layers::off_battlefield_pt(self, id, obj.controller) else {
            return;
        };
        let mut cached = self.cache.5.borrow_mut();
        cached.retain(|e| e.0 == self.version && e.1 != id);
        cached.push((self.version, id, p, t));
        c.power = p;
        c.toughness = t;
    }

    /// Debug builds: the cache is only as good as the `cbump` discipline;
    /// check a sample of hits against a fresh pass (a stale cache stays
    /// stale until the next bump, so sampling still catches it).
    #[cfg(debug_assertions)]
    fn check_cache_hit(&self, id: ObjId, obj: &GameObject, out: Option<Characteristics>) {
        if self.debug_cache_sample() {
            let fresh = match crate::layers::compute_battlefield(self) {
                Derived::Printed => Some(self.base_characteristics(obj)),
                Derived::Battlefield(map) => map.get(&id).copied(),
            };
            assert_eq!(
                out,
                fresh,
                "stale characteristics cache for {}: a change that affects characteristics did not cbump",
                self.pool.get(obj.def).name
            );
        }
    }

    /// Debug builds: whether this cache hit is one of the sample checked
    /// against a fresh pass. One in 16, or one in N on a battlefield of N
    /// over 256 permanents (a game of thousands of tokens): each check is
    /// a whole layer pass, so a fixed rate made a loop over the
    /// battlefield quadratic and such a game never ended.
    #[cfg(debug_assertions)]
    fn debug_cache_sample(&self) -> bool {
        let n = self.battlefield.len();
        let every = if n > 256 {
            u32::try_from(n).unwrap_or(u32::MAX)
        } else {
            16
        };
        self.cache
            .1
            .replace(self.cache.1.get().wrapping_add(1))
            .is_multiple_of(every)
    }

    /// The characteristics cache made current and borrowed, for a loop
    /// that asks for many battlefield objects' characteristics (the
    /// state-based pass, the mana sources): one freshness check for the
    /// loop instead of one per object, and a reference instead of a copy.
    /// Nothing may change the state while it is held.
    pub fn battlefield_chars(&self) -> BattlefieldChars<'_> {
        // The same freshness test as `characteristics`: a lookup made while
        // the view is held must hit, not recompute under the borrow.
        let fresh = matches!(&*self.cache.0.borrow(), Some((v, _)) if *v == self.cversion)
            && (self.top_static_sources == 0 || self.cache.2.get() == self.top_key());
        if !fresh {
            self.refill_cache();
        }
        BattlefieldChars {
            pool: &self.pool,
            cache: self.cache.0.borrow(),
        }
    }

    /// A layer pass into the stale cache, for `battlefield_chars`.
    #[cold]
    #[inline(never)]
    fn refill_cache(&self) {
        if verify_cache() {
            self.verified_cache();
            return;
        }
        let (derived, board_only) = crate::layers::compute_battlefield_noting(self);
        self.cache.7.set(board_only);
        *self.cache.0.borrow_mut() = Some((self.cversion, derived));
        if self.top_static_sources > 0 {
            self.cache.2.set(self.top_key());
        }
    }

    /// `characteristics` of a battlefield object when the cache is stale:
    /// a layer pass, cached for this `cversion`.
    #[cold]
    #[inline(never)]
    fn characteristics_miss(&self, id: ObjId, obj: &GameObject) -> Option<Characteristics> {
        if verify_cache() {
            // The cache is kept under a key the hit path never matches, so
            // every lookup comes here to be checked (`verify`).
            self.verified_cache();
            return match self.cache.0.borrow().as_ref() {
                Some((_, Derived::Printed)) => Some(self.printed(obj.def)),
                Some((_, Derived::Battlefield(map))) => map.get(&id).copied(),
                None => None,
            };
        }
        let (derived, board_only) = crate::layers::compute_battlefield_noting(self);
        debug_assert!(
            !matches!(derived, Derived::Printed)
                || (obj.except.is_none() && obj.sized.is_printed())
        );
        let out = match &derived {
            Derived::Printed => Some(self.printed(obj.def)),
            Derived::Battlefield(map) => map.get(&id).copied(),
        };
        self.cache.7.set(board_only);
        *self.cache.0.borrow_mut() = Some((self.cversion, derived));
        if self.top_static_sources > 0 {
            self.cache.2.set(self.top_key());
        }
        out
    }

    /// A cast, an activation (`by`) or a special action begins: the tops
    /// of the libraries as they are now (`tops_before`).
    pub(crate) fn note_tops(&mut self, by: Option<ObjId>) {
        let tops = self
            .players
            .iter()
            .map(|p| p.library.last().copied())
            .collect();
        self.tops_before = Some(TopsBefore { by, tops });
    }

    /// The action `by` (`note_tops`) is done: new top cards may be seen.
    pub(crate) fn forget_tops(&mut self, by: Option<ObjId>) {
        if self.tops_before.as_ref().is_some_and(|t| t.by == by) {
            self.tops_before = None;
        }
    }

    /// CR 401.5: whether the top card of `p`'s library became that during
    /// the cast, activation or special action under way. It isn't revealed
    /// and can't be looked at yet.
    #[inline]
    pub fn top_is_hidden(&self, p: PlayerId) -> bool {
        self.tops_before.as_ref().is_some_and(|t| {
            let top = self.player(p).library.last();
            top.is_some() && t.tops.get(p.index()).is_some_and(|was| was.as_ref() != top)
        })
    }

    /// The top card of `p`'s library for an effect that depends on it being
    /// revealed ("As long as the top card of your library is a Goblin
    /// card"): none while it is hidden (`top_is_hidden`; Conspicuous
    /// Snoop's ruling).
    pub fn shown_top(&self, p: PlayerId) -> Option<ObjId> {
        if self.top_leaving.get() == Some(p) || self.top_is_hidden(p) {
            return None;
        }
        self.player(p).library.last().copied()
    }

    /// `card` is judged for a cast, which takes it from where it is before
    /// anything is paid (CR 601.2a): on top of a library, what reads that
    /// library's top card finds none while the result lives.
    pub(crate) fn judge_top_gone(&self, card: ObjId) -> TopGone<'_> {
        let was = self.top_leaving.get();
        if self.top_static_sources > 0 {
            let o = &self.objects[card];
            if o.zone == Zone::Library {
                self.top_leaving.set(Some(o.owner));
            }
        }
        TopGone {
            cell: &self.top_leaving,
            was,
        }
    }

    /// The cards on top of the libraries, as a key: a static ability that
    /// reads them (`StaticCondition::TopCard`, `CountExpr::LibraryTop`) is
    /// stale once one changes, which no `cbump` marks (a draw, a shuffle,
    /// a card put on top, one hidden during a cast and then shown). Exact
    /// for two players.
    pub fn top_key(&self) -> u64 {
        let mut k = 0u64;
        for (i, p) in self.players.iter().enumerate() {
            let id = PlayerId(u8::try_from(i).unwrap_or(0));
            let top = self
                .shown_top(id)
                .map_or(0, |t| u64::from(self.objects[t].def.0) + 1);
            // "as long as you have six or more unspent mana"
            // (`StaticCondition::UnspentMana`): the pools change with no
            // `cbump`, so their sizes are mixed in too.
            let mana = u64::from(self.unspent_mana(id));
            // "for each unspent green mana you have" (Omnath, Locus of
            // Mana): the colors' amounts too.
            let colors = p
                .mana_pool
                .colored
                .iter()
                .fold(0u64, |a, n| a.wrapping_mul(31).wrapping_add(u64::from(*n)));
            k = k.rotate_left(32) ^ top ^ (mana << 20) ^ colors.rotate_left(40);
        }
        k
    }

    /// The mana of one color in `p`'s pool (CR 106.4), restricted mana
    /// included ("for each unspent green mana you have"); all of it
    /// without a color.
    pub fn unspent_mana_of(&self, p: PlayerId, color: Option<crate::mana::Color>) -> u32 {
        let Some(c) = color else {
            return self.unspent_mana(p);
        };
        let mut n = self.player(p).mana_pool.colored[c as usize];
        if !self.restricted_pool.is_empty() {
            n += u32::try_from(
                self.restricted_pool
                    .iter()
                    .filter(|u| u.player == p && u.mana == crate::mana::Mana::Colored(c))
                    .count(),
            )
            .unwrap_or(u32::MAX);
        }
        n
    }

    /// The mana in `p`'s pool (CR 106.4), restricted mana included:
    /// "you have six or more unspent mana".
    pub fn unspent_mana(&self, p: PlayerId) -> u32 {
        let pool = &self.player(p).mana_pool;
        let mut n = pool.colored.iter().sum::<u32>() + pool.colorless;
        if !self.restricted_pool.is_empty() {
            n += u32::try_from(
                self.restricted_pool
                    .iter()
                    .filter(|u| u.player == p)
                    .count(),
            )
            .unwrap_or(u32::MAX);
        }
        n
    }

    /// `CardDef::printed_elsewhere` of `def`.
    pub fn printed_elsewhere(&self, def: CardRef) -> Characteristics {
        self.pool
            .get(def)
            .printed_elsewhere()
            .expect("definitions in a pool have printed characteristics")
            .into_owned()
    }

    /// Printed characteristics of a card, before any effect.
    pub fn printed(&self, def: CardRef) -> Characteristics {
        self.pool
            .get(def)
            .printed
            .expect("definitions in a pool have printed characteristics")
    }

    /// An object's copiable values (CR 707.2): the printed characteristics
    /// of what it is (or is a copy of), plus what the copy effect's
    /// exceptions add (CR 707.9b). The starting point of the layers.
    #[inline]
    pub fn base_characteristics(&self, o: &GameObject) -> Characteristics {
        // The common case must stay a plain copy of the printed values: the
        // merge below, with its growable vectors, is kept out of line so it
        // does not weigh on every rules query (measured at 13% of an
        // effect-free game when it was inline).
        match o.except {
            None if o.sized.is_printed()
                && o.marks & (OBJ_FACE_DOWN_EXILE | OBJ_MERGED) == 0
                && self.zone_type_sources == 0
                && self.off_battlefield_cards == 0 =>
            {
                self.printed(o.def)
            }
            _ => self.base_characteristics_cold(o, true),
        }
    }

    /// `base_characteristics` of `o` (whose id is `id`), with the power
    /// and toughness its characteristic-defining ability gives it off the
    /// battlefield (CR 604.3): what a filter or count of cards in a
    /// library, hand, graveyard, or exile reads ("a creature card with
    /// power 6 or greater", "that card's toughness").
    pub fn zone_characteristics(&self, id: ObjId, o: &GameObject) -> Characteristics {
        let mut c = self.base_characteristics(o);
        self.add_spell_changes(id, o, &mut c);
        if o.zone != Zone::Battlefield && self.pool.get(o.def).has_cda() {
            self.cda_off_battlefield(id, o, &mut c);
        }
        c
    }

    /// What effects changed about the spell `o` (whose id is `id`) on the
    /// stack: a color that replaces its own (Purelace; CR 105.3), and "It
    /// ... is a Vampire in addition to its other types.", on the stack too
    /// (The Tomb of Aclazotz's ruling).
    #[inline]
    fn add_spell_changes(&self, id: ObjId, o: &GameObject, c: &mut Characteristics) {
        if o.zone != Zone::Stack {
            return;
        }
        if !self.spell_colors.is_empty()
            && let Some(s) = self.spell_colors.iter().rev().find(|s| s.spell == id)
        {
            c.colors = s.colors;
        }
        if !self.grave_cast_spells.is_empty()
            && let Some(t) = self
                .grave_cast_spells
                .iter()
                .find(|(s, _)| *s == id)
                .and_then(|(_, r)| r.subtype)
            && !c.subtypes.contains(&t)
        {
            c.subtypes.push(t);
        }
    }

    /// The card types of `o`'s card as printed, and creature too where
    /// the card is a creature off the battlefield ("As long as Grist isn't
    /// on the battlefield, it's a 1/1 Insect creature", CR 113.6): for
    /// the rules that read a card's types without its characteristics
    /// (types among cards in a graveyard, "target creature card").
    pub fn card_types(&self, o: &GameObject) -> crate::card::TypeSet {
        let d = self.pool.get(o.def);
        if self.off_battlefield_cards > 0
            && o.zone != Zone::Battlefield
            && matches!(o.kind, ObjKind::Card | ObjKind::Token)
        {
            d.types_elsewhere()
        } else {
            d.types
        }
    }

    /// `base_characteristics` as the permanent `o` would be once on the
    /// battlefield (CR 614.12): what a card is only off the battlefield
    /// ("it's a 1/1 Insect creature", Grist, the Hunger Tide) left out, and
    /// a card exiled face down as the card it is: it enters face up.
    pub fn base_characteristics_entering(&self, o: &GameObject) -> Characteristics {
        if self.off_battlefield_cards == 0 && !o.exiled_face_down() {
            return self.base_characteristics(o);
        }
        self.base_characteristics_cold(o, false)
    }

    /// `base_characteristics` off its common path: a copy, an X/X token,
    /// or a card exiled face down, which has no characteristics (CR
    /// 406.3a) for every count and filter that looks at it.
    #[cold]
    #[inline(never)]
    fn base_characteristics_cold(&self, o: &GameObject, off_battlefield: bool) -> Characteristics {
        if off_battlefield && o.exiled_face_down() {
            let mut c = self.printed(self.pool.face_down(false));
            c.types = crate::card::TypeSet::default();
            c.subtypes = SubtypeSet::default();
            c.power = 0;
            c.toughness = 0;
            return c;
        }
        let mut c = self.printed_with_except(o.def, o.except, o.sized);
        if o.marks & OBJ_MERGED != 0 {
            self.add_merged_abilities(o, &mut c);
        }
        if self.zone_type_sources > 0 {
            self.add_zone_types(o, &mut c);
        }
        if off_battlefield {
            self.add_off_battlefield(o, &mut c);
        }
        c
    }

    /// "As long as Grist isn't on the battlefield, it's a 1/1 Insect
    /// creature in addition to its other types." (CR 113.6b): a card or
    /// spell anywhere else.
    fn add_off_battlefield(&self, o: &GameObject, c: &mut Characteristics) {
        if self.off_battlefield_cards > 0
            && o.zone != Zone::Battlefield
            && matches!(o.kind, ObjKind::Card | ObjKind::Token)
            && let Some(ob) = self.pool.get(o.def).off_battlefield
        {
            ob.add_to(c);
        }
    }

    /// CR 702.140e, 730.2a: a merged permanent (or a copy of one) has the
    /// abilities of each of its components besides its top one's, as
    /// copiable values, while its definition is still the top one's.
    #[cold]
    #[inline(never)]
    fn add_merged_abilities(&self, o: &GameObject, c: &mut Characteristics) {
        let Some(m) = self
            .merged
            .iter()
            .find(|m| self.objects.get(m.perm).is_some_and(|x| std::ptr::eq(x, o)))
        else {
            return;
        };
        if m.top != o.def {
            return;
        }
        // Two cards of the same name each give theirs: an ability listed
        // twice triggers twice (two Insatiable Hemophages).
        for (d, x) in m.defs.iter().zip(&m.excepts) {
            let p = if x.is_none() {
                self.printed(*d)
            } else {
                self.printed_with_except(*d, *x, TokenSize::PRINTED)
            };
            c.keywords = c.keywords.and_again(p.keywords);
            for a in &p.abilities {
                if !c.abilities.is_full() {
                    c.abilities.push(*a);
                }
            }
        }
        // CR 702.114a: devoid under the top card makes it colorless.
        if c.has(Keyword::Devoid) {
            c.colors = crate::mana::ColorSet::default();
        }
    }

    /// The definitions whose abilities the merged permanent `o` (or a copy
    /// of one) has besides its own one's (CR 702.140e): none while it is
    /// face down or a copy effect gives it another definition.
    #[inline]
    pub(crate) fn merged_with(&self, o: &GameObject) -> &[CardRef] {
        if o.marks & OBJ_MERGED == 0 {
            return &[];
        }
        self.merged
            .iter()
            .find(|m| self.objects.get(m.perm).is_some_and(|x| std::ptr::eq(x, o)))
            .filter(|m| m.top == o.def)
            .map_or(&[], |m| &m.defs)
    }

    /// Whether `o` has "If this would be put into a graveyard from
    /// anywhere, exile it instead." by its own card, or by one under its
    /// top card (CR 702.140e, 730.3d).
    #[inline]
    pub(crate) fn has_graveyard_exile(&self, o: &GameObject) -> bool {
        let has = |d: &CardRef| self.pool.get(*d).graveyard_exile;
        has(&o.def) || (o.marks & OBJ_MERGED != 0 && self.merged_with(o).iter().any(has))
    }

    /// "the number of times this creature has mutated" (CR 702.140d), as
    /// it is or as it last existed on the battlefield (CR 608.2h).
    pub fn times_mutated(&self, id: ObjId) -> u32 {
        self.merged
            .iter()
            .find(|m| m.perm == id)
            .map(|m| m.mutations)
            .or_else(|| self.lki.get(&id).map(|l| l.mutations))
            .map_or(0, u32::from)
    }

    /// "Creatures you control are the chosen type in addition to their
    /// other types. The same is true for creature spells you control and
    /// creature cards you own that aren't on the battlefield." (Leyline of
    /// Transformation, `Modification::OffBattlefieldToo`): the types such
    /// statics give `o` off the battlefield, a spell by its controller, a
    /// card elsewhere by its owner (CR 108.3, 110.2). Not a copiable value
    /// (CR 707.2): a copy is made from the definition, not from this. A
    /// token off the battlefield is not a card, an ability not a spell.
    #[cold]
    #[inline(never)]
    fn add_zone_types(&self, o: &GameObject, c: &mut Characteristics) {
        let who = match (o.zone, o.kind) {
            (Zone::Battlefield, _) | (_, ObjKind::Ability | ObjKind::Emblem) => return,
            (Zone::Stack, _) => o.controller,
            (_, ObjKind::Card) => o.owner,
            _ => return,
        };
        self.add_zone_types_in(who, c, o.zone == Zone::Graveyard);
    }

    /// Whether battlefield permanent `id` was put there by the event now
    /// being carried out ("Return all creature cards from your graveyard
    /// to the battlefield"; each player's part of Living End or Show and
    /// Tell, CR 101.4), with the permanents that are entering with it:
    /// it isn't on the battlefield yet for them, so its replacement
    /// effects and other static abilities don't apply to how they enter,
    /// a Clone among them can't copy it, and an Aura among them can't
    /// enchant it (CR 614.12, 303.4f, 706.2). Its enters event is held
    /// (`GameState::held_enters`) until the event is done.
    pub fn entered_together(&self, id: ObjId) -> bool {
        self.held_enters.as_ref().is_some_and(|h| {
            h.iter().any(
                |e| matches!(e, Event::ZoneChange { new, to: Zone::Battlefield, .. } if *new == id),
            )
        })
    }

    /// Whether some permanent has entered in the event now being carried
    /// out (`entered_together`): the cheap test before asking of each.
    #[inline]
    pub fn entering_together(&self) -> bool {
        self.held_enters.as_ref().is_some_and(|h| !h.is_empty())
    }

    /// The top card of `p`'s library but for those entering the battlefield
    /// now (`GameState::entering`): what is milled, or exiled from the top
    /// of the library, as a permanent enters from there (CR 614.13c:
    /// Breeding Pool played off the library with Ashiok, Wicked
    /// Manipulator).
    pub fn library_top_below_entering(&self, p: PlayerId) -> Option<ObjId> {
        self.player(p)
            .library
            .iter()
            .rev()
            .copied()
            .find(|c| !self.entering.contains(c))
    }

    /// `add_zone_types` for a spell or card of `who`'s with
    /// characteristics `c`: a spell about to be cast, judged before it is
    /// on the stack ("Zombie spells you cast cost {1} less", CR 601.2f).
    pub fn add_zone_types_for(&self, who: PlayerId, c: &mut Characteristics) {
        self.add_zone_types_in(who, c, false);
    }

    /// `add_zone_types_for` a card in `who`'s graveyard (`graveyard`) or
    /// elsewhere: "Each creature card in your graveyard has the chosen
    /// creature type" (Ashes of the Fallen, `Modification::GraveyardOnly`)
    /// only for the former.
    pub fn add_zone_types_in(&self, who: PlayerId, c: &mut Characteristics, graveyard: bool) {
        if self.zone_type_sources == 0 {
            return;
        }
        let base = *c;
        for id in &self.battlefield {
            let src = &self.objects[*id];
            let def = self.pool.get(src.def);
            if !def.flags().has_zone_types() {
                continue;
            }
            for a in &def.abilities {
                let crate::card::AbilityDef::Static(sa) = a else {
                    continue;
                };
                // "All cards that aren't on the battlefield, spells, and
                // permanents are the chosen color in addition to their
                // other colors." (Painter's Servant): anyone's, whatever
                // they are.
                if sa.parts.contains(&Modification::EveryZoneToo) {
                    if let (true, Some(col)) = (
                        sa.parts.contains(&Modification::AddChosenColor),
                        src.chosen.color(),
                    ) {
                        c.colors = c.colors.union(crate::mana::ColorSet::of([col]));
                    }
                    continue;
                }
                if src.controller != who {
                    continue;
                }
                let off = sa.parts.iter().any(|m| match m {
                    Modification::OffBattlefieldToo => true,
                    Modification::GraveyardOnly => graveyard,
                    _ => false,
                });
                // "The same is true for spells you control and nonland cards
                // you own that aren't on the battlefield." (Celestial Dawn).
                if off
                    && sa.affected.matches_characteristics(&base)
                    && let Some(Modification::SetColors(cs)) = sa
                        .parts
                        .iter()
                        .find(|m| matches!(m, Modification::SetColors(_)))
                {
                    c.colors = *cs;
                    continue;
                }
                // "permanent spells you control and nonland permanent cards
                // you own" (Encroaching Mycosynth): never an instant or
                // sorcery (CR 110.4).
                if !off
                    || base.types.contains(crate::card::CardType::Instant)
                    || base.types.contains(crate::card::CardType::Sorcery)
                    || !sa.affected.matches_characteristics(&base)
                {
                    continue;
                }
                for m in &sa.parts {
                    let add = match m {
                        Modification::AddSubtype(t) => *t,
                        Modification::AddChosenType => match src.chosen {
                            Chosen::Subtype(t) => t,
                            _ => continue,
                        },
                        // "are the chosen type" (Conspiracy): its creature
                        // types replaced (CR 205.1b).
                        Modification::SetChosenCreatureType => match src.chosen {
                            Chosen::Subtype(t) => {
                                c.subtypes.retain(|x| !x.is_creature_type());
                                // A changeling's too: changeling, a
                                // characteristic-defining ability, applies
                                // first (CR 604.3, 613.3).
                                c.supertypes = c.supertypes.set_creature_types_set();
                                t
                            }
                            _ => continue,
                        },
                        Modification::AllCreatureTypes => {
                            c.subtypes.retain(|x| !x.is_creature_type());
                            crate::card::Subtype::ALL_CREATURE_TYPES
                        }
                        // "are artifacts in addition to their other types.
                        // The same is true for ... spells you control"
                        // (Encroaching Mycosynth).
                        Modification::AddTypes(ts) => {
                            c.types = c.types.union(*ts);
                            continue;
                        }
                        _ => continue,
                    };
                    if !c.subtypes.contains(&add) {
                        c.subtypes.push(add);
                    }
                }
            }
        }
    }

    /// The characteristics of the card itself, face down in exile or not:
    /// what a player allowed to look at a face-down exiled card casts it
    /// as ("if it's an instant spell with mana value 2 or less", CR
    /// 406.3b, judged on the spell it would be).
    pub fn card_characteristics(&self, o: &GameObject) -> Characteristics {
        let mut c = match o.except {
            None if o.sized.is_printed() => self.printed(o.def),
            x => self.printed_with_except(o.def, x, o.sized),
        };
        if self.zone_type_sources > 0 {
            self.add_zone_types(o, &mut c);
        }
        self.add_off_battlefield(o, &mut c);
        c
    }

    /// `size` as `GameObject::sized` keeps it. A game that has made tokens
    /// of 255 different sizes gives any other the last of them.
    pub(crate) fn token_size(&mut self, size: CreatedSize) -> TokenSize {
        if matches!(size, CreatedSize::X(0)) {
            return TokenSize::PRINTED;
        }
        let i = self.token_sizes.iter().position(|s| *s == size);
        let i = i.unwrap_or_else(|| {
            if self.token_sizes.len() < usize::from(u8::MAX) {
                self.token_sizes.push(size);
            }
            self.token_sizes.len() - 1
        });
        TokenSize(u8::try_from(i + 1).unwrap_or(u8::MAX))
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn printed_with_except(
        &self,
        def: CardRef,
        except: Option<CardRef>,
        sized: TokenSize,
    ) -> Characteristics {
        let mut c = self.printed(def);
        // CR 111.3, 707.2: an X/X token's X, then the exceptions over it
        // (CR 707.9b: "except it's 1/1").
        let size = usize::from(sized.0)
            .checked_sub(1)
            .and_then(|i| self.token_sizes.get(i));
        match size.copied() {
            None => {}
            // "an X/1 red Elemental creature token" (Purphoros's
            // Intervention): a 0/1 definition keeps its toughness.
            Some(CreatedSize::X(x)) => {
                if c.power != 0 || c.toughness == 0 {
                    c.toughness = i16::from(x);
                }
                c.power = i16::from(x);
            }
            Some(CreatedSize::Pt(power, toughness)) => {
                c.power = power;
                c.toughness = toughness;
            }
        }
        // The first copy effect's exceptions, then those of the copy of
        // that copy (CR 707.3).
        let all: SmallVec<[CardRef; 2]> = self.excepts(except).collect();
        let has_pt = self.pool.get(def).power.is_some();
        for x in all.into_iter().rev() {
            self.add_except(&mut c, x, has_pt);
        }
        c
    }

    /// `c` with the copy exceptions of `except`'s own definition (CR
    /// 707.9b); `sized`: what is copied has a printed power and toughness.
    fn add_except(&self, c: &mut Characteristics, except: CardRef, sized: bool) {
        let xd = self.pool.get(except);
        // "except his name is Absorbing Man" (CR 707.9b): the copying
        // card's name.
        if xd.copy_except.as_ref().is_some_and(|ce| ce.own_name) {
            c.name = self.pool.def_name(except);
        }
        // "except it's a 1/1 green Frog": its colors and creature types are
        // these instead (CR 707.9b).
        if let Some(ce) = xd.copy_except.as_ref().filter(|ce| ce.exactly) {
            c.subtypes
                .retain(|s| !ce.loses_others && !s.is_creature_type());
            // CR 707.9d: a characteristic-defining ability that defines the
            // creature types or colors the exception sets isn't copied
            // (changeling, "~ is every creature type", "~ is also a
            // Cleric"; devoid, "~ is all colors").
            let sets_colors = ce.colors != crate::mana::ColorSet::default();
            c.keywords = c
                .keywords
                .difference(crate::card::KeywordSet::of([Keyword::Changeling]));
            if sets_colors {
                c.keywords = c
                    .keywords
                    .difference(crate::card::KeywordSet::of([Keyword::Devoid]));
            }
            let pool = &self.pool;
            c.abilities.retain(|a| {
                !matches!(pool.ability(*a), crate::card::AbilityDef::Static(s)
                if s.condition.is_none()
                    && s.affected.relation == crate::card::Relation::This
                    && s.parts.iter().all(|m| match m {
                        crate::card::Modification::AllCreatureTypes => true,
                        crate::card::Modification::AddSubtype(t) => t.is_creature_type(),
                        crate::card::Modification::CdaColors(_) => sets_colors,
                        _ => false,
                    }))
            });
            // "he's a legendary Human Mercenary Villain creature" (Taskmaster,
            // Mercenary Mimic): the card types named instead of its own,
            // and none of the subtypes of the ones it loses (CR 707.9b,
            // 205.1a).
            if ce.types != crate::card::TypeSet::default() {
                c.types = ce.types;
                c.retain_typed_subtypes();
            }
            // "he's a legendary Human Mercenary Villain creature": no
            // colors named, its colors stay.
            if sets_colors {
                c.colors = crate::mana::ColorSet::default();
            }
        }
        // "except it's a white Zombie in addition to its other types"
        // (embalm): white instead of its colors.
        if xd.copy_except.as_ref().is_some_and(|ce| ce.colors_exactly) {
            c.colors = crate::mana::ColorSet::default();
        }
        if let Some(ce) = &xd.copy_except {
            c.types = c.types.union(ce.types);
        }
        // CR 205.3d: a copy that isn't a creature doesn't get the creature
        // types ("except it's a Shapeshifter Rogue in addition to its other
        // types", Glasspool Mimic's ruling), even if it becomes one later.
        for s in &xd.except_subtype_ids {
            if !c.subtypes.contains(s) && c.types.can_have(*s) {
                c.subtypes.push(*s);
            }
        }
        if let Some(ce) = &xd.copy_except {
            if !ce.creature_keywords || c.types.contains(crate::card::CardType::Creature) {
                c.keywords = c.keywords.union(ce.keywords);
            }
            for col in ce.colors.iter() {
                c.colors = c.colors.with(col);
            }
            let own_pt = ce
                .own_pt
                .then(|| (xd.power.unwrap_or(0), xd.toughness.unwrap_or(0)));
            // A copy that is neither a creature nor a card with a printed
            // power and toughness (a Vehicle) has none for the exception to
            // set, though something else makes it a creature (the rulings
            // of Quicksilver Gargantuan and Mindlink Mech, copying an
            // animated land).
            if let Some((p, t)) = ce
                .pt
                .or(own_pt)
                .filter(|_| sized || c.types.contains(crate::card::CardType::Creature))
            {
                c.power = i16::try_from(p).unwrap_or(0);
                c.toughness = i16::try_from(t).unwrap_or(0);
                // CR 707.9d: an ability that defines the power and
                // toughness the exception sets isn't copied (Quicksilver
                // Gargantuan copying Tarmogoyf is 7/7).
                let pool = &self.pool;
                c.abilities.retain(|a| {
                    !matches!(pool.ability(*a), crate::card::AbilityDef::Static(s)
                    if s.parts.iter().any(|m| matches!(
                        m,
                        crate::card::Modification::CdaPt { granted: false, .. }
                    )))
                });
            }
            if ce.not_legendary {
                c.supertypes = c.supertypes.without(crate::card::Supertype::Legendary);
            }
            if ce.legendary {
                c.supertypes = c.supertypes.with(crate::card::Supertype::Legendary);
            }
            if ce.snow {
                c.supertypes = c.supertypes.with(crate::card::Supertype::Snow);
            }
        }
        for a in &xd.except_ability_ids {
            c.abilities.push(*a);
        }
    }

    /// Whether an Equipment may be attached to `host`: not if it "can't be
    /// equipped" (CR 301.5c).
    /// A filter's "with mana value 4 or 5" (`StatusQuals::mana_value_range`,
    /// "with mana cost {0} or {1}") and "with power 4, 5, or 6"
    /// (`stat_span`), for `status_ok`.
    fn value_ranges_ok(&self, f: &crate::card::ObjFilter, id: ObjId, o: &GameObject) -> bool {
        if let Some(span) = f.status.stat_span
            && !self.stat_span_ok(span, id, o)
        {
            return false;
        }
        if let Some((lo, hi)) = f.status.mana_value_range {
            let mv = self.mana_value(o);
            if mv != u32::from(lo) && mv != u32::from(hi) {
                return false;
            }
            if !crate::card::generic_cost_fits(f, &self.pool.get(o.def).mana_cost) {
                return false;
            }
        }
        true
    }

    /// "with power 4, 5, or 6", "with mana value 4, 5, or 6"
    /// (`StatusQuals::stat_span`): the stat from `lo` to `hi`, both
    /// included.
    fn stat_span_ok(
        &self,
        (stat, lo, hi): (crate::card::Stat, u8, u8),
        id: ObjId,
        o: &GameObject,
    ) -> bool {
        let v = match stat {
            crate::card::Stat::ManaValue => {
                let cost = &self.pool.get(o.def).mana_cost;
                let mut mv = self.mana_value(o);
                // CR 202.3b: on the stack, X is the value chosen.
                if o.zone == Zone::Stack && cost.has_x() {
                    let xs = cost
                        .symbols()
                        .iter()
                        .filter(|s| **s == crate::mana::ManaSymbol::X)
                        .count();
                    mv += u32::try_from(xs).unwrap_or(1) * self.x_of(id);
                }
                i64::from(mv)
            }
            crate::card::Stat::Power => self
                .characteristics(id)
                .map_or(i64::MIN, |c| i64::from(c.power)),
            crate::card::Stat::Toughness => self
                .characteristics(id)
                .map_or(i64::MIN, |c| i64::from(c.toughness)),
        };
        (i64::from(lo)..=i64::from(hi)).contains(&v)
    }

    /// Whether Equipment `equipment` may be attached to `host` by its own
    /// "can be attached only to ..." (`AbilityDef::AttachOnly`, Gate
    /// Smasher; CR 301.5c). Without one, always.
    pub fn attach_only_ok(&self, equipment: ObjId, host: ObjId) -> bool {
        let Some(o) = self.objects.get(equipment) else {
            return true;
        };
        if !self
            .pool
            .get(o.def)
            .abilities
            .iter()
            .any(|a| matches!(a, crate::card::AbilityDef::AttachOnly(_)))
        {
            return true;
        }
        let Some(ec) = self.characteristics(equipment) else {
            return true;
        };
        ec.abilities.iter().all(|a| {
            let crate::card::AbilityDef::AttachOnly(f) = self.pool.ability(*a) else {
                return true;
            };
            let Some(h) = self.objects.get(host) else {
                return false;
            };
            self.characteristics(host).is_some_and(|c| {
                f.matches(host, h.controller, &c, Some(equipment), Some(o.controller))
            }) && self.status_ok(f, host)
        })
    }

    pub fn can_be_equipped(&self, host: ObjId) -> bool {
        !self
            .characteristics(host)
            .is_some_and(|c| c.has(Keyword::CantBeEquipped))
    }

    /// Whether permanent `id` was dealt damage this turn: a planeswalker
    /// or battle too (CR 120.3c, 120.3h), and a creature whose damage has
    /// been removed since (CR 701.19a).
    pub(crate) fn was_dealt_damage(&self, id: ObjId) -> bool {
        self.damage_dealt_to_this_turn.iter().any(|(x, _)| *x == id)
    }

    /// Whether permanent `id` is in the group `f` of an effect of `src`'s
    /// that `who` controls, as it is now (CR 611.2c, an effect that
    /// changes the rules of the game).
    pub(crate) fn fits_now(
        &self,
        f: &crate::card::ObjFilter,
        src: ObjId,
        who: PlayerId,
        id: ObjId,
    ) -> bool {
        self.objects.get(id).is_some_and(|o| {
            o.zone == Zone::Battlefield
                && self
                    .characteristics(id)
                    .is_some_and(|c| f.matches(id, o.controller, &c, Some(src), Some(who)))
        }) && self.status_ok(f, id)
    }

    /// The keywords that permanent `id` "can't have or gain" now (the
    /// Archetypes).
    pub(crate) fn keywords_denied(&self, id: ObjId) -> crate::card::KeywordSet {
        use crate::card::{AbilityDef, KeywordSet, Modification};
        let denies = |a: crate::card::AbilityId| match self.pool.ability(a) {
            AbilityDef::Static(sa) => sa
                .parts
                .iter()
                .any(|p| matches!(p, Modification::CantHaveKeywords(_)))
                .then_some(sa),
            _ => None,
        };
        let mut out = KeywordSet::NONE;
        for b in &self.battlefield {
            let o = &self.objects[*b];
            // A merged permanent has the abilities of all its cards.
            let may = o.marks & OBJ_MERGED != 0
                || self
                    .pool
                    .get(o.def)
                    .ability_ids
                    .iter()
                    .any(|a| denies(*a).is_some());
            if !may {
                continue;
            }
            let Some(c) = self.characteristics(*b) else {
                continue;
            };
            for sa in c.abilities.iter().filter_map(|a| denies(*a)) {
                if !self.fits_now(&sa.affected, *b, o.controller, id) {
                    continue;
                }
                for p in &sa.parts {
                    if let Modification::CantHaveKeywords(k) = p {
                        out = out.union(*k);
                    }
                }
            }
        }
        out
    }

    /// `status_ok` for a filter matched relative to `source`: with an
    /// alternative, "another" excepts the source only from the side it is
    /// said of ("another creature or a token", Old Man Willow).
    pub fn status_ok_from(&self, f: &crate::card::ObjFilter, id: ObjId, source: ObjId) -> bool {
        self.status_ok(f, id)
            && (id != source
                || f.relation != crate::card::Relation::Other
                || f.or.as_deref().is_none_or(|alt| {
                    // "Another" keeps the source out of the first side.
                    self.objects.get(id).is_some_and(|o| {
                        self.characteristics(id)
                            .is_some_and(|c| alt.matches(id, o.controller, &c, Some(id), None))
                    }) && self.status_ok_from(alt, id, source)
                }))
    }

    /// Whether an Aura with enchant `spec`, or an Equipment (CR 301.5c,
    /// `TargetSpec::Creature`), may be attached to `target` (CR 303.4c,
    /// 704.5n). Unlike targeting, hexproof and the "you control" of equip
    /// do not matter here.
    /// The game-state parts of a filter (`ObjFilter::needs_state`): tapped,
    /// attacking, blocking, and mana value.
    pub fn status_ok(&self, f: &crate::card::ObjFilter, id: ObjId) -> bool {
        if !f.needs_state() {
            return true;
        }
        // With an alternative, one side must match whole: its
        // characteristics and its state.
        if let Some(alt) = &f.or {
            let Some(o) = self.objects.get(id) else {
                return false;
            };
            let Some(c) = self.characteristics(id) else {
                return false;
            };
            // Neither side has state to judge ("a Swamp or a Mountain"):
            // the sides' characteristics, without a copy of the filter.
            // A side relative to the source ("Syr Carah or an instant or
            // sorcery spell you control": `this`) has no source here; the
            // caller has matched the characteristics with it.
            if !f.needs_state_own() && !alt.needs_state() {
                return f.relation != crate::card::Relation::Any
                    || alt.relation != crate::card::Relation::Any
                    || f.matches(id, o.controller, &c, None, None);
            }
            return f.matches_one(id, o.controller, &c, None, None)
                && (!f.needs_state_own() || self.status_ok_own(f, id))
                || alt.matches(id, o.controller, &c, None, None) && self.status_ok(alt, id);
        }
        self.status_ok_own(f, id)
    }

    /// `status_ok` of this side of the filter alone, its alternative
    /// (`ObjFilter::or`) aside.
    fn status_ok_own(&self, f: &crate::card::ObjFilter, id: ObjId) -> bool {
        let Some(o) = self.objects.get(id) else {
            return false;
        };
        if let Some(t) = f.tapped
            && o.tapped != t
        {
            return false;
        }
        if f.damaged && !self.was_dealt_damage(id) {
            return false;
        }
        if f.attacking
            && !self
                .combat
                .as_ref()
                .is_some_and(|cb| cb.attackers.iter().any(|a| a.id == id))
        {
            return false;
        }
        if f.blocking && self.combat.as_ref().is_none_or(|cb| !cb.is_blocking(id)) {
            return false;
        }
        // "that blocked or was blocked by a Zombie this turn" (Time to
        // Reflect); a particular other creature is judged with the
        // effect's context (`blocked_with_ok`).
        if let Some(bw) = f.blocked_with
            && matches!(bw.other, crate::card::BlockOther::Kind { .. })
            && !self.blocked_with_ok(bw, id, None)
        {
            return false;
        }
        // "with power greater than its base power" (Kutzil, Malamet
        // Exemplar).
        if f.status.power_over_base
            && self
                .characteristics(id)
                .is_none_or(|c| crate::layers::base_power(self, id).is_none_or(|b| c.power <= b))
        {
            return false;
        }
        // An unfilled "with mana value X" doesn't restrict (`source_filter`).
        if let Some((cmp, n)) = f.mana_value
            && !f.status.mana_value_x
            && !f.status.spent_colors
        {
            let cost = &self.pool.get(o.def).mana_cost;
            let mut mv = self.mana_value(o);
            // CR 202.3b: on the stack, X is the value chosen for it.
            if o.zone == Zone::Stack && cost.has_x() {
                let xs = cost
                    .symbols()
                    .iter()
                    .filter(|s| **s == crate::mana::ManaSymbol::X)
                    .count();
                mv += u32::try_from(xs).unwrap_or(1) * self.x_of(id);
            }
            if !cmp.holds(mv, u32::from(n)) {
                return false;
            }
        }
        if !self.value_ranges_ok(f, id, o) {
            return false;
        }
        if let Some(stat) = f.status.greatest
            && !self.is_greatest(f, stat, id, o)
        {
            return false;
        }

        // "that doesn't have the same name as a token you control".
        if let Some(g) = &f.name_unlike
            && !self.name_unlike_ok(g, id, o)
        {
            return false;
        }
        // "with the same name as a legendary permanent you control".
        if let Some(g) = &f.name_like
            && !self.name_like_ok(g, id, o)
        {
            return false;
        }
        !f.status.any() || self.status_quals_ok(f.status, id, o)
    }

    /// "that doesn't have the same name as another permanent you control"
    /// (`ObjFilter::name_unlike`): no other permanent `id`'s controller
    /// controls matching `g` has its name (its definition, CR 201.2).
    fn name_unlike_ok(&self, g: &crate::card::ObjFilter, id: ObjId, o: &GameObject) -> bool {
        self.characteristics(id)
            .is_none_or(|c| self.name_unshared(g, id, o.controller, &c))
    }

    /// `name_unlike_ok` for `id` with the characteristics `c`, against what
    /// `you` control (and, with that alternative, your graveyard).
    fn name_unshared(
        &self,
        g: &crate::card::ObjFilter,
        id: ObjId,
        you: PlayerId,
        c: &Characteristics,
    ) -> bool {
        if c.name == crate::card::NameId::NONE {
            return true;
        }
        let mut g = g.clone();
        g.relation = crate::card::Relation::Any;
        // "... or a creature card in your graveyard" (Guardian Project):
        // a last alternative in its controller's (owner's) graveyard.
        if g.or.as_ref().is_some_and(|a| a.status.in_graveyard) {
            let mut alt = *g.or.take().expect("checked");
            alt.status.in_graveyard = false;
            alt.relation = crate::card::Relation::Any;
            if self.player(you).graveyard.iter().any(|&x| {
                x != id
                    && self.characteristics(x).is_some_and(|cx| {
                        self.pool.shares_name(cx.name, c.name)
                            && alt.matches(x, you, &cx, None, Some(you))
                    })
            }) {
                return false;
            }
        }
        // "a Room card that doesn't have the same name as a Room you
        // control" (Central Elevator): a Room has its unlocked doors'
        // names, a Room card elsewhere both halves' (CR 201.2c: one name
        // in common is the same name).
        !self.battlefield.iter().any(|&x| {
            x != id
                && self.objects[x].controller == you
                && self.characteristics(x).is_some_and(|cx| {
                    self.pool.shares_name(cx.name, c.name)
                        && g.matches(x, you, &cx, None, Some(you))
                        && self.status_ok(&g, x)
                })
        })
    }

    /// "with the same name as a legendary permanent you control"
    /// (`ObjFilter::name_like`): another permanent `id`'s controller
    /// controls matching `g` has its name (CR 201.2); a face-down object
    /// has none.
    fn name_like_ok(&self, g: &crate::card::ObjFilter, id: ObjId, o: &GameObject) -> bool {
        let Some(c) = self.characteristics(id) else {
            return false;
        };
        let mut g = g.clone();
        g.relation = crate::card::Relation::Any;
        // "with the same name as a card in your graveyard" (Frostpyre
        // Arcanist): the cards in its controller's (owner's) graveyard.
        if std::mem::take(&mut g.status.in_graveyard) {
            return self.player(o.controller).graveyard.iter().any(|&x| {
                x != id
                    && self.characteristics(x).is_some_and(|cx| {
                        self.pool.shares_name(cx.name, c.name)
                            && g.matches(x, o.controller, &cx, None, Some(o.controller))
                    })
            });
        }
        // "if it has the same name as a permanent" (Mitotic Manipulation):
        // anyone's permanent when the filter names no controller.
        let anyone = g.who.is_none();
        self.battlefield.iter().any(|&x| {
            x != id
                && (anyone || self.objects[x].controller == o.controller)
                && self.characteristics(x).is_some_and(|cx| {
                    self.pool.shares_name(cx.name, c.name)
                        && g.matches(x, o.controller, &cx, None, Some(o.controller))
                        && self.status_ok(&g, x)
                })
        })
    }

    /// "with the greatest power among creatures they control": `id`, on
    /// the battlefield, has a `stat` no smaller than any other permanent
    /// its controller controls matching `f` without the comparison.
    fn is_greatest(
        &self,
        f: &crate::card::ObjFilter,
        stat: crate::card::Stat,
        id: ObjId,
        o: &GameObject,
    ) -> bool {
        // "the creature card in your graveyard with the greatest power"
        // (Desecrator Hag): among the matching cards of that graveyard,
        // as printed.
        if o.zone == Zone::Graveyard {
            let mut g = f.clone();
            g.status.greatest = None;
            g.who = None;
            let value = |x: ObjId| -> i64 {
                let c = self.zone_characteristics(x, &self.objects[x]);
                match stat {
                    crate::card::Stat::Power => i64::from(c.power),
                    crate::card::Stat::Toughness => i64::from(c.toughness),
                    crate::card::Stat::ManaValue => i64::from(self.mana_value(&self.objects[x])),
                }
            };
            let mine = value(id);
            let least = f.status.least;
            return self.player(o.owner).graveyard.iter().all(|&x| {
                x == id
                    || !g.matches(
                        x,
                        o.owner,
                        &self.zone_characteristics(x, &self.objects[x]),
                        None,
                        None,
                    )
                    || !self.status_ok(&g, x)
                    || if least {
                        value(x) >= mine
                    } else {
                        value(x) <= mine
                    }
            });
        }
        if o.zone != Zone::Battlefield {
            return false;
        }
        let mut g = f.clone();
        g.status.greatest = None;
        g.who = None;
        g.relation = crate::card::Relation::Any;
        let value = |x: ObjId| -> Option<i64> {
            let c = self.characteristics(x)?;
            Some(match stat {
                crate::card::Stat::Power => i64::from(c.power),
                crate::card::Stat::Toughness => i64::from(c.toughness),
                crate::card::Stat::ManaValue => i64::from(self.mana_value(self.objects.get(x)?)),
            })
        };
        let Some(mine) = value(id) else {
            return false;
        };
        let all = f.status.greatest_all;
        // "with the least power": none lesser.
        let least = f.status.least;
        self.battlefield.iter().all(|&x| {
            x == id
                || (!all && self.objects[x].controller != o.controller)
                || !self
                    .characteristics(x)
                    .is_some_and(|c| g.matches(x, o.controller, &c, None, None))
                || !self.status_ok(&g, x)
                || value(x).is_none_or(|v| if least { v >= mine } else { v <= mine })
        })
    }

    /// CR 702.87a: "Level up [cost]" is "[Cost]: Put a level counter on
    /// this. Activate only as a sorcery."
    pub fn is_level_up(a: &crate::card::AbilityDef) -> bool {
        matches!(a, crate::card::AbilityDef::Activated(x)
        if x.sorcery_speed
            && matches!(
                x.effects.as_slice(),
                [crate::card::Effect::AddCounters {
                    kind: crate::card::CounterKind::Level,
                    to: crate::card::Recipient::Source,
                    ..
                }]
            ))
    }

    /// The qualifiers of `StatusQuals` about the card `o` itself: "with
    /// {X} in its mana cost" (CR 107.3), "that has an Adventure" (CR
    /// 715.2a; not an Adventure spell on the stack, whose definition is
    /// the Adventure's own).
    pub fn card_quals_ok(q: &crate::card::StatusQuals, def: &crate::card::CardDef) -> bool {
        (!q.x_in_cost || def.mana_cost.has_x())
            && (!q.no_x_cost || !def.mana_cost.has_x())
            && (!q.phyrexian_cost
                || def.mana_cost.symbols().iter().any(|s| {
                    matches!(
                        s,
                        crate::mana::ManaSymbol::Phyrexian(_)
                            | crate::mana::ManaSymbol::HybridPhyrexian(..)
                    )
                }))
            && q.cost_symbol.is_none_or(|c| {
                def.mana_cost
                    .devotion(crate::mana::ColorSet::of([c]))
                    > 0
            })
            && (!q.adventure || def.layout == crate::card::Layout::Adventure)
            && (!q.double_faced
                || matches!(
                    def.layout,
                    crate::card::Layout::Transform | crate::card::Layout::ModalDfc
                )
                || def.flags().has_meld())
            && (!q.has_warp || def.warp.is_some())
            && (!q.has_kicker
                || def.kicker.is_some()
                || def.kicker_cost.is_some()
                || def.multikicker.is_some())
            && (!q.has_modular || def.modular > 0)
            && (!q.has_mutate || def.mutate.is_some())
            && (!q.has_unearth || def.unearth)
            && (!q.has_awaken || def.awaken.is_some())
            && (!q.has_foretell || def.foretell.is_some())
            // "an Aura card with enchant creature": "Enchant creature" as
            // printed, nothing narrower.
            && (!q.enchant_creature
                || matches!(def.enchant(), Some(crate::card::TargetSpec::Creature)))
            // CR 702.29: cycling or typecycling, as printed.
            && (!q.has_cycling
                || def.abilities.iter().any(
                    |a| matches!(a, crate::card::AbilityDef::Activated(x) if x.cycling),
                ))
            && (!q.has_embalm || def.abilities.iter().any(crate::card::AbilityDef::embalms))
            // CR 702.87a: "Level up [cost]" is "[Cost]: Put a level counter
            // on this. Activate only as a sorcery."
            && (!q.has_level_up || def.abilities.iter().any(Self::is_level_up))
            // "with flashback or disturb": either.
            && match (q.has_flashback, q.has_disturb) {
                (false, false) => true,
                (true, false) => def.has_flashback(),
                (false, true) => def.disturb.is_some(),
                (true, true) => {
                    def.disturb.is_some() || def.has_flashback()
                }
            }
    }

    /// The qualifiers of `StatusQuals` judged against a player, `you`
    /// (`StatusQuals::player_quals`): "that's attacking you or a
    /// planeswalker you control" (CR 506.3), "that dealt damage to you this
    /// turn".
    pub fn player_quals_ok(&self, q: &crate::card::StatusQuals, id: ObjId, you: PlayerId) -> bool {
        (!q.attacking_you
            || self
                .combat
                .as_ref()
                .and_then(|cb| cb.attacker(id))
                .is_some_and(|a| match a.attacking {
                    Target::Player(p) => p == you,
                    Target::Object(pw) => self.objects.get(pw).is_some_and(|o| {
                        o.controller == you
                            && self
                                .characteristics(pw)
                                .is_some_and(|c| c.types.contains(CardType::Planeswalker))
                    }),
                }))
            && (!q.attacking_opponent
                || self
                    .combat
                    .as_ref()
                    .and_then(|cb| cb.attacker(id))
                    .is_some_and(|a| matches!(a.attacking, Target::Player(p) if p != you)))
            && (!q.attacking_you_player
                || self
                    .combat
                    .as_ref()
                    .and_then(|cb| cb.attacker(id))
                    .is_some_and(|a| a.attacking == Target::Player(you)))
            && (!q.damaged_you || self.damaged_players_this_turn.contains(&(id, you)))
            && (!q.entered_since_your_last_turn
                || self.objects.get(id).is_some_and(|o| {
                    o.zone == Zone::Battlefield
                        && self
                            .last_turn_ended_at
                            .iter()
                            .find(|(p, _)| *p == you)
                            .is_none_or(|(_, t)| o.timestamp >= *t)
                }))
            && (!q.entered_under_you_this_turn
                || (self.entered_this_turn.contains(&(you, id))
                    && self
                        .objects
                        .get(id)
                        .is_some_and(|o| o.zone == Zone::Battlefield)))
    }

    /// Whether `id` has an activated ability, mana abilities included (CR
    /// 602.1, 605.1a; `StatusQuals::has_activated`): a permanent's as it
    /// has them now, a card's elsewhere as printed, a land the mana
    /// ability of each basic land type it has (CR 305.6).
    #[cold]
    #[inline(never)]
    fn has_activated_ability(&self, id: ObjId, o: &GameObject) -> bool {
        self.has_ability_of(id, o, true, true)
    }

    /// Whether `id` has an activated ability with {T} in its cost (CR
    /// 107.5; `StatusQuals::has_tap_activated`), judged as
    /// `has_activated_ability`: "{T}: Add {G}." and a basic land type's
    /// mana ability included.
    #[cold]
    #[inline(never)]
    fn has_tap_ability(&self, id: ObjId, o: &GameObject) -> bool {
        use crate::card::AbilityDef;
        let c = if o.zone == Zone::Battlefield {
            self.characteristics(id)
        } else {
            Some(self.base_characteristics(o))
        };
        c.is_some_and(|c| {
            c.land_mana().next().is_some()
                || c.abilities.iter().any(|a| match self.pool.ability(*a) {
                    AbilityDef::Activated(ab) => ab.cost.tap,
                    AbilityDef::TapForMana(_)
                    | AbilityDef::SacForMana(_)
                    | AbilityDef::RestrictedMana { .. } => true,
                    _ => false,
                })
        })
    }

    /// For `mana`, whether it has a mana ability, activated or triggered
    /// (CR 605.1); for `nonmana`, an activated ability that isn't a mana
    /// ability; for both, any activated ability.
    #[cold]
    #[inline(never)]
    fn has_ability_of(&self, id: ObjId, o: &GameObject, mana: bool, nonmana: bool) -> bool {
        let c = if o.zone == Zone::Battlefield {
            self.characteristics(id)
        } else {
            Some(self.base_characteristics(o))
        };
        c.is_some_and(|c| self.chars_have_ability(&c, mana, nonmana))
    }

    /// `has_ability_of` for the characteristics `c`.
    pub(crate) fn chars_have_ability(
        &self,
        c: &Characteristics,
        mana: bool,
        nonmana: bool,
    ) -> bool {
        use crate::card::AbilityDef;
        (mana && c.land_mana().next().is_some())
            || c.abilities.iter().any(|a| match self.pool.ability(*a) {
                AbilityDef::Activated(ab) => {
                    if ab.is_mana_ability() {
                        mana
                    } else {
                        nonmana
                    }
                }
                AbilityDef::TapForMana(_)
                | AbilityDef::SacForMana(_)
                | AbilityDef::RestrictedMana { .. } => mana,
                // A triggered mana ability (CR 605.1b; Zhur-Taa Ancient) is
                // a mana ability, but not an activated one.
                AbilityDef::ManaTrigger { .. } => mana && !nonmana,
                _ => false,
            })
    }

    /// How many activated abilities the characteristics `c` have, mana
    /// abilities (a basic land type's too, CR 305.6) included.
    fn count_activated(&self, c: &Characteristics) -> usize {
        use crate::card::AbilityDef;
        let listed = c.abilities.iter().filter(|a| {
            matches!(
                self.pool.ability(**a),
                AbilityDef::Activated(_)
                    | AbilityDef::TapForMana(_)
                    | AbilityDef::SacForMana(_)
                    | AbilityDef::RestrictedMana { .. }
            )
        });
        c.land_mana().count() + listed.count()
    }

    /// Whether a card has freerunning: the alternative cost with its
    /// condition (CR 702.173a).
    pub fn has_freerunning(&self, def: CardRef) -> bool {
        self.pool
            .get(def)
            .alt_cost
            .as_ref()
            .and_then(|a| a.condition)
            .is_some_and(|i| {
                *self.pool.condition(i)
                    == crate::card::StaticCondition::happened(
                        crate::card::TurnEvent::AssassinDamage,
                        crate::card::TurnWho::You,
                    )
            })
    }

    /// The qualifiers of `StatusQuals` for `id` (`status_ok`).
    #[allow(clippy::too_many_lines)] // one check per qualifier
    fn status_quals_ok(&self, mut q: crate::card::StatusQuals, id: ObjId, o: &GameObject) -> bool {
        // "each creature you control with level up": a permanent's own
        // abilities as they are now (CR 613.1f), not its card's.
        if q.has_level_up && o.zone == Zone::Battlefield {
            if !self.characteristics(id).is_some_and(|c| {
                c.abilities
                    .iter()
                    .any(|a| Self::is_level_up(self.pool.ability(*a)))
            }) {
                return false;
            }
            q.has_level_up = false;
        }
        // "If it has unearth", "each creature you control with modular": an
        // ability a permanent has only while it hasn't lost its abilities
        // (CR 113.10, 613.1f); a card elsewhere has those printed on it.
        // Cycling is judged below, level up above.
        if (q.has_warp
            || q.has_flashback
            || q.has_kicker
            || q.has_modular
            || q.has_mutate
            || q.has_unearth
            || q.has_disturb
            || q.has_awaken
            || q.has_foretell
            || q.has_embalm)
            && self.printed_abilities_lost(id)
        {
            return false;
        }
        if (q.x_in_cost
            || q.cost_symbol.is_some()
            || q.adventure
            || q.double_faced
            || q.has_warp
            || q.has_flashback
            || q.has_kicker
            || q.has_modular
            || q.has_mutate
            || q.has_unearth
            || q.has_disturb
            || q.has_awaken
            || q.has_foretell
            || q.enchant_creature
            || q.has_cycling
            || q.has_embalm
            || q.phyrexian_cost
            || q.no_x_cost
            || q.has_level_up)
            && !Self::card_quals_ok(&q, self.pool.get(o.def))
        {
            return false;
        }
        if q.has_activated && !self.has_activated_ability(id, o) {
            return false;
        }
        if q.has_freerunning && (!self.has_freerunning(o.def) || self.printed_abilities_lost(id)) {
            return false;
        }
        // "if it has the same name as a spell that was cast this turn"
        // (Twinning Glass): any player's spell, as it was cast; the card has
        // the name of the face it would be cast as (CR 709.3a, 715.3a).
        if q.same_name_cast_this_turn {
            let Some(name) = self.source_characteristics(id).map(|c| c.name) else {
                return false;
            };
            if !(0..self.cast_this_turn.len())
                .any(|i| self.pool.shares_name(self.cast_seen(i).chars.name, name))
            {
                return false;
            }
        }
        // A permanent's cycling is the one it has now: one that lost it on
        // the battlefield has none (Abandoned Sarcophagus's rulings).
        if q.has_cycling
            && o.zone == Zone::Battlefield
            && !self.characteristics(id).is_some_and(|c| {
                c.abilities.iter().any(|a| {
                    matches!(self.pool.ability(*a), crate::card::AbilityDef::Activated(x) if x.cycling)
                })
            })
        {
            return false;
        }
        if q.has_tap_activated && !self.has_tap_ability(id, o) {
            return false;
        }
        if q.controller_graveyard > 0
            && self.player(o.controller).graveyard.len() < usize::from(q.controller_graveyard)
        {
            return false;
        }
        if (q.has_mana_ability && !self.has_ability_of(id, o, true, false))
            || (q.no_mana_ability && self.has_ability_of(id, o, true, false))
            || (q.has_nonmana_activated && !self.has_ability_of(id, o, false, true))
            || (q.could_produce_c
                && (o.zone != Zone::Battlefield || !self.could_produce_colorless(id)))
        {
            return false;
        }
        if let Some(b) = q.blocked {
            // CR 509.1h: blocked or unblocked only once blockers are
            // declared, and only while attacking.
            let declared = matches!(
                self.step,
                crate::turn::Step::DeclareBlockers
                    | crate::turn::Step::FirstStrikeDamage
                    | crate::turn::Step::CombatDamage
                    | crate::turn::Step::EndOfCombat
            );
            let ok = declared
                && self
                    .combat
                    .as_ref()
                    .and_then(|cb| cb.attacker(id))
                    .is_some_and(|a| a.blocked == b);
            if !ok {
                return false;
            }
        }
        if let Some(e) = q.enchanted {
            // CR 303.4: an Aura attached to it.
            let enchanted = o.zone == Zone::Battlefield
                && self.battlefield.iter().any(|a| {
                    self.objects[*a].attached_to == Some(id)
                        && self
                            .characteristics(*a)
                            .is_some_and(|c| c.has_subtype(crate::card::Subtype::AURA))
                });
            if enchanted != e {
                return false;
            }
        }
        // "with a Communicator attached to it": a permanent of that subtype.
        if let Some(sub) = q.attached_sub
            && !(o.zone == Zone::Battlefield
                && self.battlefield.iter().any(|a| {
                    self.objects[*a].attached_to == Some(id)
                        && self.characteristics(*a).is_some_and(|c| {
                            c.has_subtype(sub)
                                && (!q.attached_legendary
                                    || c.supertypes.contains(crate::card::Supertype::Legendary))
                        })
                }))
        {
            return false;
        }
        // CR 301.5: an Equipment attached to it.
        if q.equipped
            && !(o.zone == Zone::Battlefield
                && self.battlefield.iter().any(|a| {
                    self.objects[*a].attached_to == Some(id)
                        && self
                            .characteristics(*a)
                            .is_some_and(|c| c.has_subtype(crate::card::Subtype::EQUIPMENT))
                }))
        {
            return false;
        }
        // "that's enchanted or equipped"; "if it was enchanted or
        // equipped" of a permanent that has left the battlefield (Koll,
        // the Forgemaster): what was attached to it as it left (CR
        // 603.10a).
        if q.enchanted_or_equipped {
            let aura_or_equipment = |a: ObjId| {
                self.characteristics(a).is_some_and(|c| {
                    c.has_subtype(crate::card::Subtype::AURA)
                        || c.has_subtype(crate::card::Subtype::EQUIPMENT)
                })
            };
            let ok = if o.zone == Zone::Battlefield
                && self
                    .objects
                    .get(id)
                    .is_some_and(|b| b.zone == Zone::Battlefield)
            {
                self.battlefield
                    .iter()
                    .any(|a| self.objects[*a].attached_to == Some(id) && aura_or_equipment(*a))
            } else {
                self.was_enchanted_or_equipped(id)
            };
            if !ok {
                return false;
            }
        }
        if q.entered_this_turn
            && (o.zone != Zone::Battlefield || o.timestamp < self.turn_started_at)
        {
            return false;
        }
        if q.dealt_damage && !self.dealt_damage_this_turn.contains(&id) {
            return false;
        }
        // CR 506.5: the only attacking creature.
        if q.attacking_alone
            && !self
                .combat
                .as_ref()
                .is_some_and(|c| c.attackers.len() == 1 && c.attackers[0].id == id)
        {
            return false;
        }
        // "and it wasn't cycled" (CR 702.29a).
        if q.not_cycled && self.cycling_now == Some(id) {
            return false;
        }
        // "If it was dealt noncombat damage this turn" (Grisly Sigil).
        if q.noncombat_damaged && !self.noncombat_damaged_this_turn.contains(&id) {
            return false;
        }
        // "If it's attacking a battle" (CR 310.5, 508.1).
        if q.attacking_battle
            && !self.combat.as_ref().is_some_and(|c| {
                c.attackers.iter().any(|a| {
                    a.id == id
                        && matches!(a.attacking, Target::Object(b)
                            if self.characteristics(b).is_some_and(|c| c.is_battle()))
                })
            })
        {
            return false;
        }
        // "that you've put one or more +1/+1 counters on this turn": by
        // its controller.
        if q.counters_put
            && !self
                .counters_put_this_turn
                .iter()
                .any(|&(x, by, plus)| x == id && by == o.controller && plus)
        {
            return false;
        }
        // "card in a graveyard that was put there this turn", "... from the
        // battlefield this turn".
        if q.put_there_this_turn
            && (o.zone != Zone::Graveyard
                || o.timestamp < self.turn_started_at
                || (q.from_battlefield && !o.cast.from_battlefield())
                || (q.milled && !o.cast.milled())
                || (q.discarded && !self.discarded_this_turn.contains(&id)))
        {
            return false;
        }
        // "that wasn't put there this combat".
        if q.not_put_there_this_combat
            && (o.zone != Zone::Graveyard
                || (self.combat.is_some() && o.timestamp >= self.combat_started_at))
        {
            return false;
        }
        if q.blocked_this_turn && !self.blockers_this_turn.contains(&id) {
            return false;
        }
        if q.activated_this_turn
            && !self.loyalty_activated.contains(&id)
            && !self.walkers_activated.contains(&id)
        {
            return false;
        }
        // "target nonattacking creature".
        if q.nonattacking
            && self
                .combat
                .as_ref()
                .is_some_and(|cb| cb.attackers.iter().any(|a| a.id == id))
        {
            return false;
        }
        if q.attacked_this_turn && !self.attackers_this_turn.contains(&id) {
            return false;
        }
        if q.attacked_or_blocked_this_turn
            && !self.attackers_this_turn.contains(&id)
            && !self.blockers_this_turn.contains(&id)
        {
            return false;
        }
        // "that wasn't cast" (a copy, CR 707.10), "that wasn't cast from
        // its owner's hand".
        if (q.not_cast || q.not_cast_from_hand)
            && !(o.zone == Zone::Stack
                && match o.cast.cast_from() {
                    None => true,
                    Some(z) => q.not_cast_from_hand && z != Zone::Hand,
                })
        {
            return false;
        }
        // "the second spell cast this turn": its place among every
        // player's spells cast this turn (CR 601.2i).
        if let Some(n) = q.nth_cast_this_turn
            && !(o.zone == Zone::Stack
                && self
                    .cast_this_turn
                    .get(usize::from(n).wrapping_sub(1))
                    .map(|r| r.spell)
                    == Some(id))
        {
            return false;
        }
        // CR 722.3c: the copy cast from a prepared permanent remembers it
        // in `attached_to` (unused on the stack otherwise).
        if q.prepared_spell && !(o.zone == Zone::Stack && o.cast.copy() && o.attached_to.is_some())
        {
            return false;
        }
        // "a modal spell" (CR 700.2).
        if q.modal && !(o.zone == Zone::Stack && o.ability.is_none() && self.modes_of(id).is_some())
        {
            return false;
        }
        if q.modified
            && !self.modified(
                id,
                |a| {
                    self.characteristics(a)
                        .is_some_and(|c| c.has_subtype(crate::card::Subtype::EQUIPMENT))
                },
                |a| {
                    self.characteristics(a)
                        .is_some_and(|c| c.has_subtype(crate::card::Subtype::AURA))
                },
            )
        {
            return false;
        }
        // "Aura attached to a creature" (CR 303.4): what it is attached
        // to, as it is now.
        if let Some(on) = q.on {
            let ok = o.attached_to.is_some_and(|h| {
                self.characteristics(h).is_some_and(|c| match on {
                    crate::card::OnHost::Creature => c.is_creature(),
                    crate::card::OnHost::Land => c.is_land(),
                    crate::card::OnHost::CreatureOrLand => c.is_creature() || c.is_land(),
                    crate::card::OnHost::Permanent => true,
                    crate::card::OnHost::Nothing => false,
                    crate::card::OnHost::CreatureYouControl => {
                        c.is_creature()
                            && self
                                .objects
                                .get(h)
                                .is_some_and(|ho| ho.controller == o.controller)
                    }
                    crate::card::OnHost::PermanentYouControl => self
                        .objects
                        .get(h)
                        .is_some_and(|ho| ho.controller == o.controller),
                })
            });
            if !ok {
                return false;
            }
        }
        // CR 903.3: the game has no commanders; an unfilled "except for
        // tokens you control" matches nothing.
        if q.commander.is_some() || q.except_your_tokens {
            return false;
        }
        // CR 708.2: a face-down permanent; CR 708.2a: it has no name.
        if (q.face_down && !self.pool.is_face_down(o.def))
            || (q.nameless && !self.pool.is_nameless(o.def))
        {
            return false;
        }
        if q.face_up && self.pool.is_face_down(o.def) {
            return false;
        }
        // "enchanted by an Aura you control": with no player judging,
        // nothing (`attack_banned` and the layers judge it).
        if q.aura_yours {
            return false;
        }
        // CR 702.33d: a kicked spell, its kicker (or multikicker) paid; a
        // promised gift keeps the same flag.
        if q.kicked {
            let def = self.pool.get(o.def);
            if !(o.cast.kicked()
                && (def.kicker.is_some() || def.kicker_cost.is_some() || def.multikicker.is_some()))
            {
                return false;
            }
        }
        // CR 701.27g: "transformed permanent", a double-faced permanent
        // with its back face up.
        if q.transformed && !self.is_transformed(id, o) {
            return false;
        }
        // CR 701.60: "suspected creature".
        if q.suspected
            .is_some_and(|s| s != (o.zone == Zone::Battlefield && o.suspected()))
        {
            return false;
        }
        // "with a morph ability" (CR 702.37): a face-down permanent has no
        // abilities (CR 708.2), nor has one that lost them
        // (Turn to Frog, CR 613.1f).
        let has_morph = |d: &CardRef| self.pool.get(*d).has_morph();
        if q.morph
            && (!(has_morph(&o.def) || self.merged_with(o).iter().any(has_morph))
                || self.printed_abilities_lost(id))
        {
            return false;
        }
        // "with toxic" (CR 702.164): a toxic ability among its current ones.
        if q.toxic
            && !self.characteristics(id).is_some_and(|c| {
                c.abilities
                    .iter()
                    .any(|a| matches!(self.pool.ability(*a), crate::card::AbilityDef::Toxic(_)))
            })
        {
            return false;
        }
        // "with a +1/+1 counter on it" (CR 122.1).
        if q.counter.is_some_and(|c| !o.counters_match(c)) {
            return false;
        }
        // A copy of a card or spell on the stack is no card (CR 707.10,
        // 707.12), as a token isn't.
        q.token.is_none_or(|t| {
            (o.kind == ObjKind::Token || (o.zone == Zone::Stack && o.cast.copy())) == t
        })
    }

    /// Whether the spell `obj` targets what `t` asks for, judged by
    /// `you`.
    pub(crate) fn spell_targets(
        &self,
        obj: &GameObject,
        t: &crate::card::SpellTargets,
        you: PlayerId,
        source: Option<ObjId>,
    ) -> bool {
        if t.single {
            let mut chosen = obj.targets.iter().filter(|x| !x.is_none());
            let Some(first) = chosen.next() else {
                return false;
            };
            // "with a single target": one target chosen, the same object
            // chosen twice being two (CR 115.9a).
            if !t.player && !t.you && !t.opponent && t.filter.is_none() {
                return chosen.next().is_none();
            }
            // "that targets only a single creature you control": one
            // object, however many times it was chosen (CR 115.9c).
            if chosen.any(|x| x != first) {
                return false;
            }
        }
        obj.targets.iter().any(|x| match *x {
            Target::Player(p) => t.player || (t.you && p == you) || (t.opponent && p != you),
            Target::Object(o) => t.filter.as_ref().is_some_and(|f| {
                self.objects
                    .get(o)
                    .is_some_and(|ob| ob.zone == Zone::Battlefield)
                    && self.characteristics(o).is_some_and(|c| {
                        f.matches(o, self.objects[o].controller, &c, source, Some(you))
                    })
                    && self.status_ok(f, o)
            }),
        })
    }

    /// CR 702.16c: a permanent with protection can't be enchanted or
    /// equipped by something with the quality.
    pub fn protected_attachment(&self, attachment: ObjId, target: ObjId) -> bool {
        self.characteristics(attachment).is_some_and(|a| {
            let controller = self.objects[attachment].controller;
            self.protected_from_attachment(&a, Some(attachment), target, controller)
        })
    }

    /// Whose opponent `by` is for the protection of the permanent `id`, with
    /// characteristics `c` (`Characteristics::protected_from`).
    #[inline]
    pub(crate) fn protection_opposes(
        &self,
        c: &Characteristics,
        id: ObjId,
        by: PlayerId,
    ) -> ProtectionOpposes {
        let mut o = ProtectionOpposes::all(self.objects[id].controller != by);
        if c.has(Keyword::ProtectionFromFilter)
            && !self.effects.is_empty()
            && let Some(given) = self.given_protection_opposes(id, by)
        {
            o.players = given;
        }
        o
    }

    /// Whether `by` is one of the players the resolved spells and abilities
    /// that gave `id` "protection from each of your opponents" named: the
    /// opponents of their controllers. `None` if none did.
    #[cold]
    fn given_protection_opposes(&self, id: ObjId, by: PlayerId) -> Option<bool> {
        let gives = |m: &crate::card::Modification| {
            matches!(m, crate::card::Modification::AddAbility(a)
                if matches!(self.pool.ability(*a),
                    crate::card::AbilityDef::Protection(f) if f.names_players()))
        };
        self.effects
            .iter()
            .filter(|e| {
                matches!(&e.affected, Affected::Objects(ids) if ids.contains(&id))
                    && e.parts.iter().any(gives)
            })
            .map(|e| e.controller != by)
            .reduce(|a, b| a || b)
    }

    /// Whether the spell or card `id`, cast by `p`, is from where `from`
    /// says: "your hand" isn't an opponent's (Silent-Blade Oni), which is
    /// "anywhere other than your hand".
    #[allow(clippy::wrong_self_convention)] // "from" is the zone asked about
    pub(crate) fn from_ok(&self, from: crate::card::SpellFrom, id: ObjId, p: PlayerId) -> bool {
        use crate::card::SpellFrom;
        if from == SpellFrom::Anywhere {
            return true;
        }
        let o = self.objects.get(id);
        let zone = o.and_then(|o| match o.zone {
            Zone::Stack => o.cast.cast_from(),
            // CR 722.3c: a prepared permanent stands for the copy of its
            // prepare spell, which is cast from exile.
            Zone::Battlefield if o.prepared() => Some(Zone::Exile),
            z => Some(z),
        });
        from.allows_of(zone, o.is_none_or(|o| o.owner == p))
    }

    /// `protected_attachment` for an Aura or Equipment with the
    /// characteristics `a` that `controller` controls or will control;
    /// `id` is the object, if it exists yet.
    pub(crate) fn protected_from_attachment(
        &self,
        a: &Characteristics,
        id: Option<ObjId>,
        target: ObjId,
        controller: PlayerId,
    ) -> bool {
        let Some(t) = self.characteristics(target) else {
            return false;
        };
        self.host_protected_from(&t, a, id, target, controller)
    }

    /// `protected_attachment` for an Aura whose own effect "doesn't remove
    /// this Aura" (`CardDef::aura_stays`, CR 702.16n): protection from
    /// anything else still does.
    pub(crate) fn protected_attachment_by_others(&self, aura: ObjId, target: ObjId) -> bool {
        self.protected_attachment(aura, target)
            && self.characteristics(aura).is_some_and(|a| {
                let controller = self.objects[aura].controller;
                // An ordinary Aura is spared only what `auras_stay` gives.
                let spared = if self.pool.get(self.objects[aura].def).aura_stays {
                    Some(aura)
                } else {
                    self.battlefield
                        .iter()
                        .copied()
                        .find(|x| self.pool.get(self.objects[*x].def).auras_stay)
                };
                let Some(spared) = spared else { return true };
                crate::layers::without_protection_from(self, spared, target).is_some_and(|t| {
                    self.host_protected_from(&t, &a, Some(aura), target, controller)
                })
            })
    }

    /// `protected_from_attachment`, `target` having the characteristics `t`.
    fn host_protected_from(
        &self,
        t: &Characteristics,
        a: &Characteristics,
        id: Option<ObjId>,
        target: ObjId,
        controller: PlayerId,
    ) -> bool {
        t.protected_from(
            a,
            self.protection_opposes(t, target, controller),
            &self.pool,
            false,
            || {
                id.and_then(|id| self.mana_value_or_lki(id))
                    .unwrap_or_else(|| self.pool.get(a.def).mana_cost.mana_value())
            },
        ) || id.is_some_and(|id| self.cast_this_turn_protected(t, id))
            // "can't be enchanted by other Auras" (Consecrate Land):
            // another Aura so marked is attached to it.
            || (a.has_subtype(crate::card::Subtype::AURA)
                && self.battlefield.iter().any(|x| {
                    Some(*x) != id
                        && self.objects[*x].attached_to == Some(target)
                        && self.pool.get(self.objects[*x].def).no_other_auras
                }))
    }

    /// Whether the Aura `aura`, on the battlefield or about to be put
    /// there, could be attached to `target` under `controller`'s control:
    /// its enchant ability `spec` allows it and nothing else forbids it (CR
    /// 303.4i, 701.3b, 702.16c). An Aura that couldn't stays where it is.
    pub(crate) fn could_enchant(
        &self,
        aura: ObjId,
        spec: TargetSpec,
        target: ObjId,
        controller: PlayerId,
    ) -> bool {
        self.is_legal_attachment_for(spec, target, controller)
            && self.other_aura_ok(spec, aura, target)
            && self.objects.get(aura).is_some_and(|o| {
                let c = if o.zone == Zone::Battlefield {
                    self.characteristics(aura)
                } else {
                    Some(self.zone_characteristics(aura, o))
                };
                !c.is_some_and(|c| {
                    self.protected_from_attachment(&c, Some(aura), target, controller)
                })
            })
    }

    /// The player an "Enchant player" Aura is attached to ("enchanted
    /// player", CR 303.4), as it last was on the battlefield if it has left
    /// (CR 608.2h).
    pub fn attached_player_of(&self, aura: ObjId) -> Option<PlayerId> {
        match self.objects.get(aura) {
            Some(o) if o.zone == Zone::Battlefield => o.attached_player(),
            _ => self.lki.get(&aura).and_then(|l| l.object.attached_player()),
        }
    }

    /// "Enchant creature with another Aura attached to it" (Daybreak
    /// Coronet, `StatusQuals::aura_other`): attached, `aura` needs an Aura
    /// other than itself on `target` (CR 704.5m).
    pub fn other_aura_ok(&self, spec: TargetSpec, aura: ObjId, target: ObjId) -> bool {
        let TargetSpec::Filtered(f) = spec else {
            return true;
        };
        if !self.pool.filter(f).status.aura_other {
            return true;
        }
        self.battlefield.iter().any(|a| {
            *a != aura
                && self.objects[*a].attached_to == Some(target)
                && self
                    .characteristics(*a)
                    .is_some_and(|c| c.has_subtype(crate::card::Subtype::AURA))
        })
    }

    /// `is_legal_attachment` for an Aura that `controller` controls or will
    /// control: "Enchant creature you control" and a filter's "you control"
    /// or "an opponent controls" are judged against that player (CR 303.4c,
    /// 303.4f an Aura put onto the battlefield, 704.5m the state-based
    /// check).
    pub fn is_legal_attachment_for(
        &self,
        spec: TargetSpec,
        target: ObjId,
        controller: PlayerId,
    ) -> bool {
        self.legal_attachment(spec, target, Some(controller))
            && (!matches!(
                spec,
                TargetSpec::CreatureYouControl | TargetSpec::NonlegendaryCreatureYouControl
            ) || self.objects[target].controller == controller)
    }

    /// Whether `target` is something `spec` may enchant or be attached to,
    /// leaving out who controls it ("you control": `is_legal_attachment_for`).
    pub fn is_legal_attachment(&self, spec: TargetSpec, target: ObjId) -> bool {
        self.legal_attachment(spec, target, None)
    }

    fn legal_attachment(
        &self,
        spec: TargetSpec,
        target: ObjId,
        controller: Option<PlayerId>,
    ) -> bool {
        let Some(obj) = self.objects.get(target) else {
            return false;
        };
        // "Enchant instant card in a graveyard" (Spellweaver Volute): a card
        // in any graveyard, so not a copy or token there (CR 111.8, 707.10a).
        if let TargetSpec::GraveyardCard { filter, .. } = spec {
            return obj.zone == Zone::Graveyard
                && obj.kind == ObjKind::Card
                && !obj.cast.copy()
                && self.pool.filter(filter).matches(
                    target,
                    obj.owner,
                    &self.zone_characteristics(target, obj),
                    None,
                    controller,
                );
        }
        if obj.zone != Zone::Battlefield {
            return false;
        }
        let Some(c) = self.characteristics(target) else {
            return false;
        };
        self.attachment_fits(spec, target, &c, (obj.controller, obj.tapped), controller)
    }

    /// Whether `spec` may enchant or be attached to `target`, whose
    /// characteristics, controller and tapped status are given: as it is,
    /// or as it last existed on the battlefield (CR 608.2h).
    fn attachment_fits(
        &self,
        spec: TargetSpec,
        target: ObjId,
        c: &Characteristics,
        (its_controller, tapped): (PlayerId, bool),
        controller: Option<PlayerId>,
    ) -> bool {
        match spec {
            TargetSpec::Any
            | TargetSpec::AnyOther
            | TargetSpec::AnyOtherTarget
            | TargetSpec::AnyOtherHost
            | TargetSpec::AnyDamaged
            | TargetSpec::AnyNotTriggering
            | TargetSpec::AnyOpponentChooses
            | TargetSpec::AnyTheirChoice
            | TargetSpec::Creature
            | TargetSpec::CreatureOrPlayer
            | TargetSpec::CreatureYouControl
            | TargetSpec::OtherCreature
            | TargetSpec::NonlegendaryCreatureYouControl
            | TargetSpec::AttackingOrBlockingCreature
            | TargetSpec::AttackingCreature
            | TargetSpec::BlockingCreature => c.is_creature(),
            TargetSpec::TappedCreature => c.is_creature() && tapped,
            TargetSpec::CreatureWithSubtype(s) => c.is_creature() && c.has_subtype(s),
            TargetSpec::ArtifactCreatureOrLand => {
                c.is_creature() || c.is_land() || c.types.contains(CardType::Artifact)
            }
            TargetSpec::ArtifactOrEnchantment => {
                c.types.contains(CardType::Artifact) || c.types.contains(CardType::Enchantment)
            }
            TargetSpec::Artifact => c.types.contains(CardType::Artifact),
            TargetSpec::Enchantment => c.types.contains(CardType::Enchantment),
            TargetSpec::Permanent | TargetSpec::OtherPermanent => true,
            TargetSpec::Land => c.is_land(),
            TargetSpec::CreatureOrPlaneswalker => c.is_creature() || c.is_planeswalker(),
            TargetSpec::ArtifactOrCreature => {
                c.is_creature() || c.types.contains(CardType::Artifact)
            }
            TargetSpec::Filtered(f) => {
                // "enchant modified creature" (Lion Umbra), "with mana
                // value 2 or less": its state too.
                let f = self.pool.filter(f);
                f.matches(target, its_controller, c, None, controller) && self.status_ok(f, target)
            }
            TargetSpec::Player
            | TargetSpec::OtherPlayer
            | TargetSpec::PlayerNotEnchanted
            | TargetSpec::PlayerLostLife
            | TargetSpec::PlayerDamagedBySource
            | TargetSpec::PlayerCombatDamagedBySource
            | TargetSpec::Opponent
            | TargetSpec::Spell
            | TargetSpec::CreatureSpell
            | TargetSpec::NoncreatureSpell
            | TargetSpec::OnStack { .. }
            | TargetSpec::PlayerOrPlaneswalker
            | TargetSpec::PlayerOrBattle
            | TargetSpec::OpponentOrBattle
            | TargetSpec::OtherBattleOrOpponent
            | TargetSpec::PermanentOrPlayer
            | TargetSpec::OpponentOrPlaneswalker
            | TargetSpec::ArtifactCreaturePlaneswalkerOrOpponent
            | TargetSpec::OpponentOrTheirs
            | TargetSpec::SpellFiltered(_)
            | TargetSpec::SpellOr(_)
            | TargetSpec::GraveyardCard { .. }
            | TargetSpec::ExileCard { .. }
            | TargetSpec::PermanentOrSuspended(_)
            | TargetSpec::PermanentOrGraveyard(_)
            | TargetSpec::GraveyardOrExile { .. }
            | TargetSpec::NonlandOfPirated
            | TargetSpec::PlayerPlaneswalkerOrSliver
            | TargetSpec::OtherPermanentOrOpponent
            | TargetSpec::SpellNonlandOrGraveyard
            | TargetSpec::UpTo(_)
            | TargetSpec::Random(_)
            | TargetSpec::Many(_)
            | TargetSpec::CreatureCardInYourGraveyard => false,
        }
    }

    /// Whether `card`, put onto the battlefield by `p` without being cast,
    /// could enter: an Aura needs something on the battlefield it could
    /// enchant (CR 303.4g). Any other card could, and an Aura that enchants
    /// a player.
    pub(crate) fn aura_has_host(&self, card: ObjId, p: PlayerId) -> bool {
        let Some(spec) = self.pool.get(self.objects[card].def).enchant() else {
            return true;
        };
        match spec {
            crate::card::TargetSpec::Player | crate::card::TargetSpec::Opponent => {
                self.players_in_game().any(|q| {
                    (spec == crate::card::TargetSpec::Player || q != p)
                        && !self.player_shielded_from_aura(q, card, p)
                })
            }
            _ => self
                .aura_places(spec)
                .into_iter()
                .any(|h| self.could_enchant(card, spec, h, p)),
        }
    }

    /// Where the objects an Aura with the enchant ability `spec` could be
    /// attached to are: the battlefield, or every graveyard ("Enchant
    /// instant card in a graveyard").
    pub(crate) fn aura_places(&self, spec: crate::card::TargetSpec) -> Vec<ObjId> {
        if spec.is_graveyard() {
            self.players
                .iter()
                .flat_map(|p| p.graveyard.iter().copied())
                .collect()
        } else {
            self.battlefield.clone()
        }
    }

    /// Whether the Aura card `card` (in any zone) could enchant the
    /// permanent `host` under `p`'s control: its enchant ability, and
    /// nothing keeping it off (CR 303.4a, 303.4f, 702.16c). A host that
    /// has left the battlefield is judged as it last existed there (CR
    /// 608.2h; Auratouched Mage's rulings).
    pub fn aura_could_enchant(&self, card: ObjId, host: ObjId, p: PlayerId) -> bool {
        let Some(o) = self.objects.get(card) else {
            return false;
        };
        let a = if o.zone == Zone::Battlefield {
            match self.characteristics(card) {
                Some(a) => a,
                None => return false,
            }
        } else {
            self.zone_characteristics(card, o)
        };
        let Some(spec) = self.pool.get(o.def).enchant() else {
            return false;
        };
        if card == host || !a.has_subtype(crate::card::Subtype::AURA) {
            return false;
        }
        if self
            .objects
            .get(host)
            .is_some_and(|h| h.zone == Zone::Battlefield)
            || spec.is_graveyard()
        {
            return self.could_enchant(card, spec, host, p);
        }
        let Some(last) = self
            .lki
            .get(&host)
            .filter(|l| l.object.zone == Zone::Battlefield)
        else {
            return false;
        };
        let was = &last.characteristics;
        self.attachment_fits(
            spec,
            host,
            was,
            (last.object.controller, last.object.tapped),
            Some(p),
        ) && (!matches!(
            spec,
            TargetSpec::CreatureYouControl | TargetSpec::NonlegendaryCreatureYouControl
        ) || last.object.controller == p)
            && !was.protected_from(
                &a,
                ProtectionOpposes::all(last.object.controller != p),
                &self.pool,
                false,
                || self.mana_value(o),
            )
    }

    /// Whether `o` is a suspended card (CR 702.62b): in exile, with
    /// suspend, and with a time counter on it.
    pub fn is_suspended(&self, o: &GameObject) -> bool {
        o.zone == Zone::Exile
            && o.kind == crate::state::ObjKind::Card
            && o.marks & OBJ_FACE_DOWN_EXILE == 0
            && o.counters(crate::card::CounterKind::Time) > 0
            && (o.alt == crate::state::AltCast::Suspended || self.pool.get(o.def).suspend.is_some())
    }

    /// Teamwork: the untapped creatures the caster of `spell` would tap,
    /// with total power `n` or more, or `None` if they can't. The engine
    /// picks: the one with the least power that is enough alone, else the
    /// most powerful first; creatures that make mana last.
    pub fn teamwork_tappers(&self, p: PlayerId, n: u8) -> Option<Vec<ObjId>> {
        let n = i16::from(n);
        let mut all: Vec<(bool, i16, ObjId)> = self
            .creatures_of(p)
            .filter(|id| !self.objects[*id].tapped)
            .filter_map(|id| {
                let c = self.characteristics(id)?;
                let mana = self
                    .pool
                    .get(self.objects[id].def)
                    .abilities
                    .iter()
                    .any(|a| matches!(a, crate::card::AbilityDef::TapForMana(_)));
                Some((mana, c.power, id))
            })
            .collect();
        for mana in [false, true] {
            if let Some((_, _, id)) = all
                .iter()
                .filter(|(m, pw, _)| (!*m || mana) && *pw >= n)
                .min_by_key(|(m, pw, _)| (*m, *pw))
            {
                return Some(vec![*id]);
            }
        }
        all.sort_by_key(|(mana, power, _)| (*mana, -*power));
        let mut total = 0i16;
        let mut out = Vec::new();
        for (_, power, id) in all {
            if total >= n {
                break;
            }
            if power > 0 {
                total += power;
                out.push(id);
            }
        }
        (total >= n).then_some(out)
    }

    /// Whether permanent `id` may be sacrificed as a cost of `paid_for`: it
    /// can be sacrificed, and nothing bars doing so for such a cost (CR
    /// 101.2; Yasharn, Implacable Earth). Every cost that sacrifices asks
    /// this of each permanent it takes.
    pub fn may_sacrifice_for(&self, id: ObjId, paid_for: PaidFor) -> bool {
        self.can_be_sacrificed(id) && (paid_for == PaidFor::Other || !self.cost_sac_banned(id))
    }

    /// CR 702.153a: the creatures with power `n` or greater `p` could
    /// sacrifice for casualty.
    pub fn casualty_candidates(&self, p: PlayerId, n: u8) -> Vec<ObjId> {
        self.battlefield
            .iter()
            .copied()
            .filter(|id| {
                self.objects[*id].controller == p
                    && self.characteristics(*id).is_some_and(|c| {
                        c.types.contains(crate::card::CardType::Creature)
                            && (n == crate::card::CASUALTY_X && c.power >= 0
                                || c.power >= i16::from(n))
                    })
                    && self.may_sacrifice_for(*id, PaidFor::CastOrActivate)
            })
            .collect()
    }

    /// CR 702.166a: the artifacts, enchantments, and tokens `p` could
    /// sacrifice to bargain.
    pub fn bargain_candidates(&self, p: PlayerId) -> Vec<ObjId> {
        self.battlefield
            .iter()
            .copied()
            .filter(|id| {
                let o = &self.objects[*id];
                o.controller == p
                    && (o.kind == ObjKind::Token
                        || self.characteristics(*id).is_some_and(|c| {
                            c.types.contains(crate::card::CardType::Artifact)
                                || c.types.contains(crate::card::CardType::Enchantment)
                        }))
                    && self.may_sacrifice_for(*id, PaidFor::CastOrActivate)
            })
            .collect()
    }

    /// The mana values of the cards in `p`'s graveyard, `except` aside: what
    /// collecting evidence may exile (CR 701.59a), by card.
    pub fn evidence_cards(&self, p: PlayerId, except: ObjId) -> Vec<(ObjId, u32)> {
        self.player(p)
            .graveyard
            .iter()
            .copied()
            .filter(|id| *id != except)
            .map(|id| (id, self.mana_value(&self.objects[id])))
            .collect()
    }

    /// The cards in `p`'s graveyard a forage could exile (CR 701.61a),
    /// other than `except`, oldest first.
    pub fn forage_cards(&self, p: PlayerId, except: ObjId) -> Vec<ObjId> {
        self.player(p)
            .graveyard
            .iter()
            .copied()
            .filter(|id| *id != except)
            .collect()
    }

    /// The Foods `p` controls a forage, a cost of `paid_for`, could
    /// sacrifice (CR 701.61a).
    pub fn forage_foods(&self, p: PlayerId, paid_for: PaidFor) -> Vec<ObjId> {
        let Some(food) = self.pool.subtype_lookup("Food") else {
            return Vec::new();
        };
        self.permanents_of(p)
            .filter(|id| {
                self.characteristics(*id)
                    .is_some_and(|c| c.has_subtype(food))
                    && self.may_sacrifice_for(*id, paid_for)
            })
            .collect()
    }

    /// Whether `p` can forage (CR 701.61a) as a cost of a spell or ability:
    /// three other cards in their graveyard, or a Food.
    pub fn forage_payable(&self, p: PlayerId, except: ObjId) -> bool {
        self.forage_cards(p, except).len() >= 3
            || !self.forage_foods(p, PaidFor::CastOrActivate).is_empty()
    }

    /// An object's mana value (CR 202.3), X counted as 0 (the callers that
    /// count X on the stack add it): every read of an object's mana value
    /// goes through here. It is its definition's unless a copy effect or a
    /// face applies (`GameObject::is_copy`), so the common case costs what
    /// reading the definition does.
    #[inline]
    pub fn mana_value(&self, o: &GameObject) -> u32 {
        if o.def == o.card && o.except.is_none() {
            return self.pool.get(o.def).mana_cost.mana_value();
        }
        self.copied_mana_value(o)
    }

    /// `mana_value` for an object whose definition isn't its card's or
    /// that has a copy exception: a copy "with no mana cost" (embalm,
    /// CR 707.9b) has 0; the back face of a transforming double-faced
    /// card has its front face's (CR 712.8c, e); a melded permanent has
    /// the sum of its two front faces' (CR 712.8g). A copy of either has
    /// the copied face's own (0).
    #[cold]
    fn copied_mana_value(&self, o: &GameObject) -> u32 {
        if self.no_mana_cost_copy(o) {
            return 0;
        }
        let d = self.pool.get(self.pool.unchanged_text(o.def));
        if o.def != o.card {
            // CR 202.3b, c: a copy, though its own card has that face too.
            if self.excepts(o.except).any(|x| x == self.pool.back_copy) {
                return d.mana_cost.mana_value();
            }
            if d.layout == crate::card::Layout::Transform && d.faces.first() == Some(&o.card) {
                return self.pool.get(o.card).mana_cost.mana_value();
            }
            if self.pool.get(o.card).flags().has_meld()
                && let Some(partner) = self.meld_pair_of(o.def, o.card)
            {
                return self.pool.get(o.card).mana_cost.mana_value()
                    + self.pool.get(partner).mana_cost.mana_value();
            }
        }
        d.mana_cost.mana_value()
    }

    /// `id` was just made a copy: marks it if what it copies is the back
    /// face, or the combined face of a meld pair, that its own card has as
    /// well, so that it isn't taken for a transformed or melded permanent
    /// (`CardPool::back_copy`; CR 202.3b, c). Not for a copy that has both
    /// faces itself, whose mana value is its front face's: a token copy of
    /// a transformed permanent (CR 707.8a) or a copy of a spell cast
    /// transformed (CR 707.10g). Of a face-down permanent, what it copies
    /// underneath is marked (CR 708.10).
    pub(crate) fn mark_back_copy(&mut self, id: ObjId) {
        let Some(o) = self.objects.get(id) else {
            return;
        };
        let card = o.card;
        let under = if self.pool.is_face_down(o.def) {
            self.face_status(id).and_then(|s| s.under)
        } else {
            None
        };
        let (def, except) = under.map_or((o.def, o.except), |u| (u.def, u.except));
        let def = self.pool.unchanged_text(def);
        if def == card {
            return;
        }
        let d = self.pool.get(def);
        let back = d.layout == crate::card::Layout::Transform && d.faces.first() == Some(&card);
        if back || self.pool.get(card).flags().has_meld() && self.meld_pair_of(def, card).is_some()
        {
            let x = self.except_over(Some(self.pool.back_copy), except);
            if let Some(u) = under {
                self.face_status_mut(id).under = Some(Copiable { except: x, ..u });
            } else {
                self.objects[id].except = x;
            }
        }
    }

    /// An object's mana cost (CR 202.1), for what counts its symbols
    /// (devotion, CR 700.5): its definition's, or none for a copy "with no
    /// mana cost".
    pub fn mana_cost_of(&self, o: &GameObject) -> &crate::mana::ManaCost {
        static NONE: std::sync::LazyLock<crate::mana::ManaCost> =
            std::sync::LazyLock::new(crate::mana::ManaCost::default);
        if o.except.is_some() && self.no_mana_cost_copy(o) {
            return &NONE;
        }
        &self.pool.get(o.def).mana_cost
    }

    /// Whether `o` has no mana cost (a land, most tokens, a card printed
    /// without one, a copy "with no mana cost"; CR 202.1b), which can't be
    /// paid (CR 118.6). A cost of {0} is a mana cost.
    pub fn lacks_mana_cost(&self, o: &GameObject) -> bool {
        self.mana_cost_of(o).symbols().is_empty()
    }

    /// Whether `o` is a copy "with no mana cost" (CR 707.9b: embalm,
    /// eternalize, Cursecloth Wrappings): its copy exception says so.
    pub fn no_mana_cost_copy(&self, o: &GameObject) -> bool {
        self.any_except(o.except, |e| e.no_mana_cost)
    }

    /// For a melded permanent (CR 712.4a: its card has an `Effect::Meld`
    /// into the definition it has), the other card of the pair, by name.
    /// A copy of a melded permanent isn't one (its card has no such
    /// ability).
    fn meld_pair_of(&self, def: CardRef, card: CardRef) -> Option<CardRef> {
        let into = &*self.pool.get(def).name;
        self.pool.get(card).abilities.iter().find_map(|a| {
            a.all_effects().into_iter().find_map(|e| match e {
                crate::card::Effect::Meld {
                    partner, into: i, ..
                } if &**i == into => self.pool.lookup(partner),
                _ => None,
            })
        })
    }

    /// The total mana value of the permanents `spell` targets ("collect
    /// evidence X, where X is ...", Urgent Necropsy), with `extra` too. One
    /// targeted twice (an artifact creature) counts once.
    pub fn targets_mana_value(&self, spell: ObjId, extra: Option<ObjId>) -> u32 {
        let Some(o) = self.objects.get(spell) else {
            return 0;
        };
        let mut ids: SmallVec<[ObjId; 8]> = SmallVec::new();
        for t in o.targets.iter().copied().chain(extra.map(Target::Object)) {
            if let Target::Object(id) = t
                && !t.is_none()
                && !ids.contains(&id)
            {
                ids.push(id);
            }
        }
        ids.into_iter()
            .filter(|id| {
                self.objects
                    .get(*id)
                    .is_some_and(|x| x.zone == Zone::Battlefield)
            })
            .filter(|id| self.characteristics(*id).is_some())
            .map(|id| self.mana_value(&self.objects[id]))
            .sum()
    }

    /// Whether `p` can collect evidence `n` (CR 701.59b): the cards in
    /// their graveyard have total mana value `n` or greater.
    pub fn evidence_payable(&self, p: PlayerId, n: u32, except: ObjId) -> bool {
        // The targets' total, judged as they are chosen.
        n == 0
            || n == crate::card::EVIDENCE_TARGETS
            || self
                .evidence_cards(p, except)
                .iter()
                .map(|(_, mv)| *mv)
                .sum::<u32>()
                >= n
    }

    /// Whether the non-mana parts of an optional additional cost could be
    /// paid by `p` (blight: a creature; collect evidence: enough mana
    /// value in the graveyard).
    pub fn other_costs_payable(&self, p: PlayerId, c: &crate::card::Cost, except: ObjId) -> bool {
        // "Players can't ... sacrifice nonland permanents to ... activate
        // abilities." (Yasharn): not this one.
        if matches!(c.sacrifice, Some(crate::card::SacCost::This))
            && !self.may_sacrifice_for(except, PaidFor::CastOrActivate)
        {
            return false;
        }
        // "Sacrifice all creatures you control": payable with none, not
        // with one that can't be sacrificed for it (CR 118.3).
        if let Some(f) = &c.sacrifice_all
            && self.permanents_of(p).any(|id| {
                self.filter_matches(f, id, except, p)
                    && !self.may_sacrifice_for(id, PaidFor::CastOrActivate)
            })
        {
            return false;
        }
        // "Pay half your life, rounded up": 0 may always be paid.
        // Not with a life total that can't change (CR 119.8).
        if c.half_life
            && self.player(p).life > 0
            && (self.cost_life_banned() || self.payable_life(p) <= 0)
        {
            return false;
        }
        // CR 701.68b: with no creature to put counters on, a player can't
        // blight, X or 0 included.
        !((c.blight > 0 || c.blight_x) && self.blight_candidates(p).next().is_none())
            && (c.process == 0 || self.process_candidates(p).len() >= c.process as usize)
            && self.evidence_payable(p, c.evidence, except)
            && c.exile_pips.is_none_or(|(color, n)| {
                self.pip_cards(p, color, except)
                    .iter()
                    .map(|(_, k)| *k)
                    .sum::<u32>()
                    >= u32::from(n)
            })
            && (!c.forage || self.forage_payable(p, except))
            // "Mill a card" (CR 118.3): that many cards to mill.
            && (c.mill == 0 || self.player(p).library.len() >= c.mill as usize)
            && c.part
                .is_none_or(|(part, n)| self.cost_part_payable(p, part, n, except))
            && (c.exile_top == 0 || self.player(p).library.len() >= c.exile_top as usize)
            && c.sac_also
                .as_deref()
                .is_none_or(|fs| self.sac_also_picks(p, fs, c, except).is_some())
            && c.craft
                .as_deref()
                .is_none_or(|f| self.craft_picks(p, f, except).is_some())
            && match (&c.remove_among, c.remove_counters) {
                (Some(among), Some((kind, n))) => {
                    self.counters_among(p, among, kind, n, except).is_some()
                }
                _ => true,
            }
    }

    /// The card types among the cards in `p`'s graveyard other than
    /// `except` (CR 205.2a; escape's "with four or more card types among
    /// them", Nethergoyf).
    pub fn graveyard_types_except(&self, p: PlayerId, except: ObjId) -> crate::card::TypeSet {
        let mut types = crate::card::TypeSet::default();
        for g in &self.player(p).graveyard {
            if *g != except {
                types = types.union(self.card_types(&self.objects[*g]));
            }
        }
        types
    }

    /// The cards of `color` in `p`'s graveyard (other than `except`) a
    /// "with fifteen or more black mana symbols among their mana costs"
    /// cost (`Cost::exile_pips`) may exile, each with the number of its
    /// mana cost's symbols of that color (CR 107.4: a hybrid or Phyrexian
    /// symbol counts once), the most first.
    pub fn pip_cards(
        &self,
        p: PlayerId,
        color: crate::mana::Color,
        except: ObjId,
    ) -> Vec<(ObjId, u32)> {
        let mut out: Vec<(ObjId, u32)> = self
            .player(p)
            .graveyard
            .iter()
            .copied()
            .filter(|id| *id != except)
            .filter_map(|id| {
                let o = &self.objects[id];
                let c = self.base_characteristics(o);
                c.colors.contains(color).then(|| {
                    let pips = self
                        .pool
                        .get(o.def)
                        .mana_cost
                        .devotion(crate::mana::ColorSet::default().with(color));
                    (id, pips)
                })
            })
            .collect();
        out.sort_by_key(|(_, k)| std::cmp::Reverse(*k));
        out
    }

    /// The permanents `p` controls matching `f` (judged for the source
    /// `except`: "other artifacts") a
    /// "Remove two +1/+1 counters from among artifacts you control" cost
    /// takes counters of `k` from, and how many each: `n` in all, from the
    /// one with the most first; `None` if they have fewer than `n`.
    /// How many counters of `kind` the permanents `p` controls matching
    /// `among` have together ("Remove X +1/+1 counters from among
    /// creatures you control": X at most this).
    pub fn counters_among_total(
        &self,
        p: PlayerId,
        among: &crate::card::ObjFilter,
        kind: CounterKind,
        except: ObjId,
    ) -> u32 {
        self.permanents_of(p)
            .filter(|id| {
                self.characteristics(*id)
                    .is_some_and(|ch| among.matches(*id, p, &ch, Some(except), Some(p)))
            })
            .map(|id| self.objects[id].counters(kind))
            .sum()
    }

    pub fn counters_among(
        &self,
        p: PlayerId,
        among: &crate::card::ObjFilter,
        kind: CounterKind,
        n: u32,
        except: ObjId,
    ) -> Option<Vec<(ObjId, u32)>> {
        let mut have: Vec<(ObjId, u32)> = self
            .permanents_of(p)
            .filter_map(|id| {
                let have = self.objects[id].counters(kind);
                (have > 0
                    && self
                        .characteristics(id)
                        .is_some_and(|ch| among.matches(id, p, &ch, Some(except), Some(p))))
                .then_some((id, have))
            })
            .collect();
        have.sort_by_key(|(_, c)| std::cmp::Reverse(*c));
        let mut left = n;
        let mut out = Vec::new();
        for (id, c) in have {
            if left == 0 {
                break;
            }
            let take = c.min(left);
            out.push((id, take));
            left -= take;
        }
        (left == 0).then_some(out)
    }

    /// The creature `p` controls a "Remove a +1/+1 counter from a creature
    /// you control" cost takes `n` counters of `k` from: the one with the
    /// most of them.
    pub fn counter_cost_creature(&self, p: PlayerId, k: CounterKind, n: u32) -> Option<ObjId> {
        self.creatures_of(p)
            .filter(|id| self.objects[*id].counters(k) >= n)
            .max_by_key(|id| self.objects[*id].counters(k))
    }

    /// What a cost's "a time counter from a permanent you control or
    /// suspended card you own" may take it from (Rift Elemental).
    pub fn time_counter_bearers(&self, p: PlayerId) -> impl Iterator<Item = ObjId> + '_ {
        let has = |id: &ObjId| self.objects[*id].counters(CounterKind::Time) > 0;
        self.battlefield
            .iter()
            .copied()
            .filter(move |id| self.objects[*id].controller == p && has(id))
            .chain(
                self.player(p)
                    .exile
                    .iter()
                    .copied()
                    .filter(|id| self.is_suspended(&self.objects[*id])),
            )
    }

    /// Cards in exile a processor's cost may put into a graveyard: those
    /// `p`'s opponents own, the longest exiled first.
    pub fn process_candidates(&self, p: PlayerId) -> Vec<ObjId> {
        self.players
            .iter()
            .flat_map(|ps| ps.exile.iter().copied())
            .filter(|id| self.objects[*id].owner != p)
            .collect()
    }

    /// The permanents `p` controls a `Cost::sac_also` filter may take (with
    /// `source` the ability's source): matching, able to be sacrificed,
    /// and not the source when the cost sacrifices it anyway.
    pub fn sac_also_candidates(
        &self,
        p: PlayerId,
        f: &crate::card::ObjFilter,
        c: &crate::card::Cost,
        source: ObjId,
    ) -> Vec<ObjId> {
        let self_too = !matches!(c.sacrifice, Some(crate::card::SacCost::This));
        self.permanents_of(p)
            .filter(|id| {
                (self_too || *id != source)
                    && self
                        .characteristics(*id)
                        .is_some_and(|ch| f.matches(*id, p, &ch, Some(source), Some(p)))
                    && self.status_ok(f, *id)
                    && self.may_sacrifice_for(*id, PaidFor::CastOrActivate)
            })
            .collect()
    }

    /// A different permanent for each `Cost::sac_also` filter ("Sacrifice a
    /// Swamp and a Forest"), or `None` if `p` can't pay it (CR 118.3).
    pub fn sac_also_picks(
        &self,
        p: PlayerId,
        fs: &[crate::card::ObjFilter],
        c: &crate::card::Cost,
        source: ObjId,
    ) -> Option<Vec<ObjId>> {
        let cands: Vec<Vec<ObjId>> = fs
            .iter()
            .map(|f| self.sac_also_candidates(p, f, c, source))
            .collect();
        let mut picks = Vec::with_capacity(cands.len());
        Self::craft_assign(&cands, 0, &mut picks).then_some(picks)
    }

    /// What craft may exile (CR 702.167a): cards in `p`'s graveyard, then
    /// permanents `p` controls, matching `f`, other than `except`.
    pub fn craft_candidates(
        &self,
        p: PlayerId,
        f: &crate::card::ObjFilter,
        except: ObjId,
    ) -> Vec<ObjId> {
        let mut out: Vec<ObjId> = self
            .player(p)
            .graveyard
            .iter()
            .copied()
            .filter(|id| *id != except)
            .filter(|id| {
                let o = &self.objects[*id];
                let c = self.zone_characteristics(*id, o);
                // A Treasure sacrificed for the craft's mana is no card.
                o.kind == ObjKind::Card
                    && f.matches(*id, o.owner, &c, Some(except), Some(p))
                    && self.status_ok(f, *id)
            })
            .collect();
        out.extend(self.battlefield.iter().copied().filter(|id| {
            *id != except
                && self.objects[*id].controller == p
                && self
                    .characteristics(*id)
                    .is_some_and(|c| f.matches(*id, p, &c, Some(except), Some(p)))
                && self.status_ok(f, *id)
        }));
        out
    }

    /// Whether the materials from the `i`th on can each be a different
    /// candidate of theirs (`cands`), none of `picks`; extends `picks` with
    /// the first such choice.
    pub fn craft_assign(cands: &[Vec<ObjId>], i: usize, picks: &mut Vec<ObjId>) -> bool {
        let Some(cs) = cands.get(i) else {
            return true;
        };
        for c in cs {
            if picks.contains(c) {
                continue;
            }
            picks.push(*c);
            if Self::craft_assign(cands, i + 1, picks) {
                return true;
            }
            picks.pop();
        }
        false
    }

    /// The materials a craft cost exiles (CR 702.167a), or `None` if `p`
    /// can't pay it: a different object for each filter (the first
    /// candidate that leaves the later filters satisfiable, graveyard cards
    /// first), then for "one or more" every other card in `p`'s graveyard
    /// matching the last filter.
    pub fn craft_picks(
        &self,
        p: PlayerId,
        craft: &crate::card::Craft,
        except: ObjId,
    ) -> Option<Vec<ObjId>> {
        let cands: Vec<Vec<ObjId>> = craft
            .materials
            .iter()
            .map(|f| self.craft_candidates(p, f, except))
            .collect();
        let mut picks = Vec::with_capacity(cands.len());
        if !Self::craft_assign(&cands, 0, &mut picks) {
            return None;
        }
        if craft.or_more
            && let Some(last) = cands.last()
        {
            let grave = &self.player(p).graveyard;
            for c in last {
                if grave.contains(c) && !picks.contains(c) {
                    picks.push(*c);
                }
            }
        }
        Some(picks)
    }

    /// The mana spent to cast `id` (or the spell it was), none if it
    /// wasn't cast (CR 601.2h).
    pub fn spent_on(&self, id: ObjId) -> SpentMana {
        if self.spent_mana.is_empty() {
            return SpentMana::default();
        }
        self.spent_mana
            .iter()
            .find(|(o, _)| *o == id)
            .map(|(_, s)| *s)
            .unwrap_or_default()
    }

    /// Whether less mana was spent to cast spell `id` than its mana value
    /// (CR 601.2h, 202.3; `StatusQuals::underpaid`): X counts in both, and
    /// a spell cast without paying its mana cost had none spent. A spell
    /// no longer on the stack is judged as it last existed.
    pub fn underpaid(&self, id: ObjId) -> bool {
        let Some(o) = self
            .objects
            .get(id)
            .or_else(|| self.lki.get(&id).map(|l| &l.object))
        else {
            return false;
        };
        let cost = &self.pool.get(o.def).mana_cost;
        let mut mv = self.mana_value(o);
        if cost.has_x() {
            let xs = cost
                .symbols()
                .iter()
                .filter(|s| **s == crate::mana::ManaSymbol::X)
                .count();
            mv += u32::try_from(xs).unwrap_or(1) * self.x_of(id);
        }
        self.spent_on(id).count(crate::card::SpentKind::Total) < mv
    }

    /// `id` as it is, or as it last existed (CR 608.2h).
    pub(crate) fn object_or_lki(&self, id: ObjId) -> Option<&GameObject> {
        self.objects
            .get(id)
            .or_else(|| self.lki.get(&id).map(|l| &l.object))
    }

    /// The player who cast `id`, a spell or the permanent it became (CR
    /// 601.2a): the one it entered under, unless another player's spell
    /// changed hands before (`cast_by_other`).
    pub(crate) fn cast_by(&self, id: ObjId) -> Option<PlayerId> {
        if let Some((_, p)) = self.cast_by_other.iter().find(|(o, _)| *o == id) {
            return Some(*p);
        }
        if let Some((_, p)) = self.entered_under.iter().find(|(o, _)| *o == id) {
            return Some(*p);
        }
        self.object_or_lki(id).map(|o| {
            if o.zone == Zone::Battlefield {
                o.owner
            } else {
                o.controller
            }
        })
    }

    /// `spell`'s controller is about to change from the player who cast it.
    pub(crate) fn note_caster(&mut self, spell: ObjId) {
        let Some(o) = self.objects.get(spell) else {
            return;
        };
        if o.cast.cast_from().is_some() && !self.cast_by_other.iter().any(|(id, _)| *id == spell) {
            let by = o.controller;
            self.cast_by_other.push((spell, by));
        }
    }

    /// `condition_now` for an ability that `trigger_obj` triggered: "that
    /// spell" in a condition is that object (CR 603.4).
    #[allow(clippy::too_many_lines)] // one branch per kind of "that"
    pub fn condition_for(
        &self,
        cond: &crate::card::StaticCondition,
        you: PlayerId,
        source: ObjId,
        trigger_obj: Option<ObjId>,
    ) -> bool {
        // "if {S} of any of that spell's colors was spent to cast it"
        // (Boreal Outrider).
        if let crate::card::StaticCondition::ManaSpent {
            kind: crate::card::SpentKind::SnowOfItsColors,
            that: true,
            ..
        } = cond
        {
            return trigger_obj.is_some_and(|t| {
                let bits = self.spent_on(t).snow_colors;
                self.characteristics_or_lki(t)
                    .is_some_and(|c| c.colors.iter().any(|col| bits & (1 << (col as u8)) != 0))
            });
        }
        if let crate::card::StaticCondition::ManaSpent {
            kind,
            at_least,
            that: true,
        } = cond
        {
            return trigger_obj
                .is_some_and(|t| self.spent_on(t).count(*kind) >= u32::from(*at_least));
        }
        if let crate::card::StaticCondition::ThatNoneSpent { colored, .. } = cond {
            return trigger_obj.is_some_and(|t| {
                let s = self.spent_on(t);
                if *colored {
                    s.colored.iter().all(|n| *n == 0)
                } else {
                    s.count(crate::card::SpentKind::Total) == 0
                }
            });
        }
        // "if you're the defending player": the triggering attacker's
        // (CR 506.2), also once it has left combat (CR 508.5, 603.4).
        if *cond == crate::card::StaticCondition::YouDefending {
            return trigger_obj.and_then(|t| self.attacked_player_of(t)) == Some(you);
        }
        // "if its toughness was less than 1": the triggering object, as it
        // last existed once it has left (CR 603.10a).
        // "attacks the player with the most life or tied for most life".
        if let crate::card::StaticCondition::Seat(c) = cond {
            return self.seat_cond(*c, you, source, trigger_obj);
        }
        if *cond == crate::card::StaticCondition::DefenderMostLife {
            let defender = trigger_obj.and_then(|t| {
                self.combat
                    .as_ref()
                    .and_then(|c| c.attacker(t))
                    .and_then(|a| match a.attacking {
                        Target::Player(p) => Some(p),
                        Target::Object(_) => None,
                    })
            });
            return defender.is_some_and(|d| {
                let life = self.player(d).life;
                self.players_in_game().all(|q| self.player(q).life <= life)
            });
        }
        if let crate::card::StaticCondition::TriggerIs(f) = cond {
            // "if it shares a card type with the exiled card" (Cemetery
            // Protector, CR 607.2a): the cards exiled with the source.
            let filled;
            // "Then if that creature's power is greater than Yorvo's power"
            // (Yorvo, Lord of Garenbrig): the source's power now (as it
            // last existed if it has left).
            let f = if f.same.is_some_and(|s| {
                matches!(s.of, crate::card::SameOf::Exiled(_))
                    || (s.of == crate::card::SameOf::Source
                        && s.what == crate::card::SameWhat::GreaterPower)
            }) {
                filled = self.with_same_of(f, Some(source));
                &filled
            } else {
                f
            };
            // "if it doesn't have the same name as another creature you
            // control or a creature card in your graveyard" (Guardian
            // Project): its name as it is or last existed (CR 608.2h),
            // against what the ability's controller has. Dead or flickered,
            // its card is another object with that name.
            let named_apart;
            let f = if let Some(g) = &f.name_unlike {
                if !trigger_obj.is_some_and(|t| {
                    self.characteristics_or_lki(t)
                        .is_some_and(|c| self.name_unshared(g, t, you, &c))
                }) {
                    return false;
                }
                named_apart = crate::card::ObjFilter {
                    name_unlike: None,
                    ..f.clone()
                };
                &named_apart
            } else {
                f
            };
            // "if the amount of mana spent to cast it was less than its mana
            // value" (Tokka & Rahzar).
            if f.status.underpaid && !trigger_obj.is_some_and(|t| self.underpaid(t)) {
                return false;
            }
            return trigger_obj.is_some_and(|t| {
                let controller = self
                    .objects
                    .get(t)
                    .map(|o| o.controller)
                    .or_else(|| self.lki.get(&t).map(|l| l.object.controller));
                controller.is_some_and(|c| {
                    self.characteristics_or_lki(t)
                        .is_some_and(|ch| f.matches(t, c, &ch, Some(source), Some(you)))
                })
                // "if it has one or more oil counters on it", "if that
                // creature entered this turn" (Samut, Vizier of
                // Naktamun): its state, while it's there. Gone, only a
                // counter quality is judged (it has none).
                && if self.objects.contains_key(t) {
                    self.status_ok(f, t)
                } else if f.status.enchanted_or_equipped {
                    // "if it was enchanted or equipped" (Koll, the
                    // Forgemaster).
                    self.was_enchanted_or_equipped(t)
                } else {
                    f.status.counter.is_none() || self.status_ok(f, t)
                }
            });
        }
        // "if an Aura you controlled was attached to it" (Dawn Evangel).
        if *cond == crate::card::StaticCondition::TriggerHadYourAura {
            return trigger_obj.is_some_and(|t| self.auras_on(t, you) > 0);
        }
        // "if it's attached to a creature you control" (the triggering
        // Equipment).
        if let crate::card::StaticCondition::TriggerAttachedTo(f) = cond {
            let host = trigger_obj
                .and_then(|t| self.objects.get(t))
                .filter(|o| o.zone == Zone::Battlefield)
                .and_then(|o| o.attached_to)
                .filter(|h| {
                    self.objects
                        .get(*h)
                        .is_some_and(|x| x.zone == Zone::Battlefield)
                });
            return host.is_some_and(|h| {
                let controller = self.objects[h].controller;
                self.characteristics(h)
                    .is_some_and(|c| f.matches(h, controller, &c, Some(source), Some(you)))
            });
        }
        // The spell as it last existed, once it was countered (CR 603.10a).
        if *cond == crate::card::StaticCondition::ThatKicked {
            return trigger_obj
                .and_then(|t| self.object_or_lki(t))
                .is_some_and(|o| o.cast.kicked());
        }
        // The spell as it last existed, once it was countered (CR 603.10a).
        if *cond == crate::card::StaticCondition::ThatTeamwork {
            return trigger_obj
                .and_then(|t| self.object_or_lki(t))
                .is_some_and(|o| o.cast.teamwork());
        }
        // "Whenever a creature you control enters, if you cast it" (The
        // Sibsig Ceremony): "it" is the triggering object, which is the
        // source itself in "When this creature enters, if you cast it".
        if let Some(t) = trigger_obj
            && matches!(
                cond,
                crate::card::StaticCondition::WasCast
                    | crate::card::StaticCondition::ItWasCast
                    | crate::card::StaticCondition::CastFrom(_)
                    | crate::card::StaticCondition::NotCastFrom(_)
                    | crate::card::StaticCondition::CameFrom { .. }
                    | crate::card::StaticCondition::NoManaSpent
            )
        {
            // "Whenever a creature enters, if you cast it from your hand"
            // (Wild Pair): cast by this player. (`WasCast` and a cast from
            // the hand ask that wherever they are judged.)
            let yours = !matches!(cond, crate::card::StaticCondition::CastFrom(_))
                || t == source
                || self.cast_by(t) == Some(you);
            return yours && self.condition_now(cond, you, t);
        }
        // "if you cast them and there are three or more Dragon and/or
        // Lesson cards in your graveyard": each part its own way.
        if let crate::card::StaticCondition::And(a, b) = cond
            && trigger_obj.is_some()
        {
            return self.condition_for(a, you, source, trigger_obj)
                && self.condition_for(b, you, source, trigger_obj);
        }
        // "Whenever a Forest you control enters, if you control at least
        // five other Forests" (Roiling Canopy, not a Forest itself):
        // "other" is other than the triggering Forest. Only where the
        // source couldn't be one of them.
        if let crate::card::StaticCondition::YouControl { filter, .. } = cond
            && filter.relation == crate::card::Relation::Other
            && let Some(t) = trigger_obj
            && t != source
            && self
                .objects
                .get(t)
                .is_some_and(|o| o.zone == Zone::Battlefield)
        {
            let mut any = filter.clone();
            any.relation = crate::card::Relation::Any;
            let source_could = self.objects.get(source).is_some_and(|o| {
                self.characteristics(source)
                    .is_some_and(|c| any.matches(source, o.controller, &c, None, Some(you)))
            });
            if !source_could {
                return self.condition_now(cond, you, t);
            }
        }
        self.condition_now(cond, you, source)
    }

    /// `condition_for` where "that player" is known: the player an ability
    /// triggered for, or a resolving spell's targeted player
    /// (`StaticCondition::PlayerHand`). Other conditions are judged as
    /// `condition_for` judges them.
    pub fn condition_about(
        &self,
        cond: &crate::card::StaticCondition,
        you: PlayerId,
        source: ObjId,
        trigger_obj: Option<ObjId>,
        that: Option<PlayerId>,
    ) -> bool {
        use crate::card::StaticCondition as C;
        match cond {
            C::PlayerHand { who, n, at_most } => {
                self.hand_player_any(*who, you, source, that, |p| {
                    let h = self.cards_in_hand(p);
                    if *at_most {
                        h <= *n as usize
                    } else {
                        h >= *n as usize
                    }
                })
            }
            C::NotTheirTurn => that.is_some_and(|p| self.active_player != p),
            C::SourceDamagedThisTurn(n) => self
                .damage_by_source_this_turn
                .iter()
                .any(|(s, a)| *s == source && a >= n),
            C::SourceDamagedOtherCreature => self.damaged_by_this_turn.iter().any(|(s, hurt)| {
                *s == source
                    && *hurt != source
                    && self
                        .characteristics_or_lki(*hurt)
                        .is_some_and(|c| c.is_creature())
            }),
            C::SourceDamagedThatPlayer(n) => that.is_some_and(|p| {
                self.damage_to_players_this_turn
                    .iter()
                    .filter(|(s, q, _)| *s == source && *q == p)
                    .map(|(_, _, a)| *a)
                    .sum::<u32>()
                    >= *n
            }),
            // "unless they control two or more basic lands": the
            // condition as that player's.
            C::ThatPlayer(c) => that.is_some_and(|p| self.condition_for(c, p, source, trigger_obj)),
            C::ThatLife { n, cmp } => that.is_some_and(|p| cmp.holds(self.player(p).life, *n)),
            C::ThatIsOpponent => that.is_some_and(|p| p != you),
            C::ThatFewerLands => that.is_some_and(|p| {
                let lands = |q: PlayerId| {
                    self.battlefield
                        .iter()
                        .filter(|id| {
                            self.objects[**id].controller == q
                                && self.characteristics(**id).is_some_and(|c| c.is_land())
                        })
                        .count()
                };
                lands(p) < lands(you)
            }),
            C::ThatCompared { what, you_more } => that.is_some_and(|p| {
                let (mine, theirs) = (self.more_count(*what, you), self.more_count(*what, p));
                if *you_more {
                    mine > theirs
                } else {
                    theirs > mine
                }
            }),
            C::PlayerMoreHand(who) => self.hand_player_any(*who, you, source, that, |p| {
                self.cards_in_hand(p) > self.cards_in_hand(you)
            }),
            C::And(a, b) if that.is_some() => {
                self.condition_about(a, you, source, trigger_obj, that)
                    && self.condition_about(b, you, source, trigger_obj, that)
            }
            C::Or(a, b) if that.is_some() => {
                self.condition_about(a, you, source, trigger_obj, that)
                    || self.condition_about(b, you, source, trigger_obj, that)
            }
            C::Not(a) if that.is_some() => !self.condition_about(a, you, source, trigger_obj, that),
            _ => self.condition_for(cond, you, source, trigger_obj),
        }
    }

    /// The defending player of the attacking creature `source` (CR
    /// 506.2): the player it attacks, a planeswalker's controller, a
    /// battle's protector. None while it isn't attacking.
    pub fn defending_player_of(&self, source: ObjId) -> Option<PlayerId> {
        self.combat
            .as_ref()
            .and_then(|c| c.attacker(source))
            .and_then(|a| self.defender_at(a.attacking))
    }

    /// The defending player of a creature attacking `at` (CR 508.5): that
    /// player, the controller of that planeswalker or the protector of that
    /// battle, as it last existed if it has left the battlefield.
    fn defender_at(&self, at: Target) -> Option<PlayerId> {
        let o = match at {
            Target::Player(p) => return Some(p),
            Target::Object(o) => o,
        };
        if self
            .objects
            .get(o)
            .is_some_and(|x| x.zone == Zone::Battlefield)
        {
            return self
                .protector(o)
                .or_else(|| self.objects.get(o).map(|x| x.controller));
        }
        let l = self.lki.get(&o)?;
        let by = l.object.controller;
        // A Siege's protector is its controller's opponent (CR 310.12a).
        Some(
            if l.characteristics.is_battle()
                && l.characteristics.has_subtype(crate::card::Subtype::SIEGE)
            {
                self.opponent(by)
            } else {
                by
            },
        )
    }

    /// `defending_player_of`, or if `source` is no longer attacking, the
    /// defending player before it was removed from this combat (CR 508.5).
    pub fn attacked_player_of(&self, source: ObjId) -> Option<PlayerId> {
        self.defending_player_of(source).or_else(|| {
            let c = self.combat.as_ref()?;
            let a = c.left_attackers.iter().rev().find(|a| a.id == source)?;
            self.defender_at(a.attacking)
        })
    }

    /// The defending player an ability of `source` or a spell refers to
    /// (CR 508.5): the one attacked by `attacker` (the triggering
    /// creature), by the source, or by what the source is attached to,
    /// before it left combat if it has. If none of them attacked (a spell
    /// about no attacker), the nonactive player, the defending player of a
    /// two-player game's combat (CR 506.2). Never judged from who controls
    /// the ability: an Aura's controller may be the one attacked.
    pub fn defending_player(&self, attacker: Option<ObjId>, source: Option<ObjId>) -> PlayerId {
        attacker
            .and_then(|a| self.attacked_player_of(a))
            .or_else(|| self.attacked_player_of(source?))
            .or_else(|| self.attacked_player_of(self.objects.get(source?)?.attached_to?))
            .unwrap_or_else(|| self.opponent(self.active_player))
    }

    /// Whether it is the combat phase (CR 506.1).
    fn in_combat_phase(&self) -> bool {
        use crate::turn::Step as S;
        matches!(
            self.step,
            S::BeginningOfCombat
                | S::DeclareAttackers
                | S::DeclareBlockers
                | S::FirstStrikeDamage
                | S::CombatDamage
                | S::EndOfCombat
        )
    }

    /// Whether a player a `HandPlayer` names passes the test: "that
    /// player" as given; the defending player of the source, attacking or
    /// removed from combat since (CR 506.2, 508.5); any
    /// opponent; any player.
    fn hand_player_any(
        &self,
        who: crate::card::HandPlayer,
        you: PlayerId,
        source: ObjId,
        that: Option<PlayerId>,
        test: impl Fn(PlayerId) -> bool,
    ) -> bool {
        use crate::card::HandPlayer as H;
        match who {
            H::That => that.is_some_and(test),
            H::Defending => self.attacked_player_of(source).is_some_and(test),
            H::Opponent => self.players_in_game().any(|p| p != you && test(p)),
            H::Anyone => self.players_in_game().any(test),
        }
    }

    /// The number of basic land types among lands `p` controls (domain, CR
    /// 305.6).
    pub fn basic_land_types(&self, p: PlayerId) -> usize {
        let mut seen = crate::mana::ColorSet::default();
        for id in self.permanents_of(p) {
            if let Some(c) = self.characteristics(id)
                && c.is_land()
            {
                for s in &c.subtypes {
                    if let Some(col) = s.basic_color() {
                        seen = seen.with(col);
                    }
                }
            }
        }
        seen.iter().count()
    }

    /// Whether a condition holds now for `you`, about `source` (which may
    /// be entering, not yet on the battlefield): conditional "enters
    /// tapped", attack restrictions, and intervening "if" clauses.
    #[allow(clippy::too_many_lines)] // one arm per condition
    pub fn condition_now(
        &self,
        cond: &crate::card::StaticCondition,
        you: PlayerId,
        source: ObjId,
    ) -> bool {
        use crate::card::StaticCondition as C;
        // How many there are, as far as `most`.
        let count = |filter: &crate::card::ObjFilter, whose: PlayerId, most: usize| {
            let filter = &*self.source_filter(filter, Some(source), None);
            // Read in place where no other values hold for now.
            let view = (!self.damage_judging && !crate::layers::in_pass())
                .then(|| self.battlefield_chars());
            self.battlefield
                .iter()
                .filter(|id| {
                    let o = &self.objects[**id];
                    let matches = |c: &Characteristics| {
                        filter.matches(**id, o.controller, c, Some(source), Some(whose))
                    };
                    (match &view {
                        Some(view) => view.get(**id, o).is_some_and(matches),
                        None => self.characteristics(**id).is_some_and(|c| matches(&c)),
                    }) && self.status_ok(filter, **id)
                        && self.combat_with_ok(filter.combat_with, Some(source), **id)
                        // "if you control three or more permanents you
                        // don't own" (Agent of Treachery).
                        && (!filter.status.not_own || o.owner != whose)
                        // "if two or more of those creatures are attacking
                        // you and/or planeswalkers you control" (Tomik).
                        && (!filter.status.player_quals()
                            || self.player_quals_ok(&filter.status, **id, whose))
                })
                .take(most)
                .count()
        };
        match cond {
            C::CardsInGraveyard(n) => self.cards_in_graveyard(you) >= *n as usize,
            C::CardsInExile(n) => self.cards_in_exile() >= *n as usize,
            C::UnlockedDoors(n) => self.unlocked_doors(you) >= *n,
            C::UnlockedDoorNames(n) => self.unlocked_door_names(you) >= *n as usize,
            C::OwnNamedEverywhere => self.owns_named_everywhere(you, source),
            C::CardTypesInGraveyard(n) => {
                let mut types = crate::card::TypeSet::default();
                for g in &self.player(you).graveyard {
                    types = types.union(self.card_types(&self.objects[*g]));
                }
                types.len() >= *n
            }
            // "there are five or more Islands on the battlefield": the
            // filter names no controller.
            C::YouControl { filter, at_least } | C::OnBattlefield { filter, at_least } => {
                count(filter, you, *at_least as usize) >= *at_least as usize
            }
            C::YouControlNone(filter) => count(filter, you, 1) == 0,
            C::PlayerControlsNone(filter) => {
                let filter = &*self.source_filter(filter, Some(source), None);
                self.players_in_game().any(|p| {
                    !self.permanents_of(p).any(|id| {
                        self.characteristics(id)
                            .is_some_and(|c| filter.matches(id, p, &c, Some(source), Some(p)))
                            && self.status_ok(filter, id)
                    })
                })
            }
            C::YouControlAtMost { filter, n } => count(filter, you, *n as usize + 1) <= *n as usize,
            C::YouControlEach(filters) => filters.iter().all(|f| count(f, you, 1) > 0),
            // CR 506.2: in the combat phase the defending player, whoever
            // asks ("Activate only during combat and only if defending
            // player controls a snow land", Arcum's Sleigh); before it, any
            // player `you` could attack.
            C::DefenderControls { filter, at_least } => {
                let holds = |p: PlayerId| match *at_least {
                    0 => count(filter, p, 1) == 0,
                    n => count(filter, p, n as usize) >= n as usize,
                };
                if self.in_combat_phase() {
                    holds(self.defending_player(None, Some(source)))
                } else {
                    self.players_in_game().filter(|p| *p != you).any(holds)
                }
            }
            C::Or(a, b) => self.condition_now(a, you, source) || self.condition_now(b, you, source),
            C::Not(a) => !self.condition_now(a, you, source),
            C::SorceryTiming => self.sorcery_time(you, Some(source)),
            // "Exile Emergency Powers. Addendum — If you cast this spell
            // during your main phase, ...": the spell as it last existed,
            // once the resolution has moved it.
            C::AsCast(inner) => {
                self.objects
                    .get(source)
                    .or_else(|| self.lki.get(&source).map(|l| &l.object))
                    .is_some_and(|o| o.cast.as_cast())
                    // Cast as another card, now a copy of this one.
                    || self
                        .cast_held
                        .iter()
                        .any(|(id, c)| *id == source && *self.pool.condition(*c) == **inner)
            }
            // Judged on the whole declaration (`GameState::set_rules_allow`).
            C::OthersInCombat { .. } => true,
            // "as long as defending player has a rad counter".
            C::DefenderRad => {
                if self.in_combat_phase() {
                    self.player(self.defending_player(None, Some(source))).rad > 0
                } else {
                    self.players_in_game()
                        .any(|p| p != you && self.player(p).rad > 0)
                }
            }
            C::DefenderPoisoned => self
                .players_in_game()
                .any(|p| p != you && self.player(p).poison > 0),
            C::MoreCreaturesThanOpponent { .. } => {
                let creatures = |p: PlayerId| self.creatures_of(p).count();
                let mine = creatures(you);
                self.players_in_game()
                    .filter(|p| *p != you)
                    .any(|p| mine > creatures(p))
            }
            C::YourTurn => self.active_player == you,
            C::SourceAttackedBattle => self.battle_attackers_this_turn.contains(&source),
            C::LifeAtLeastNoted => match self.object_or_lki(source).map(|o| o.chosen) {
                Some(Chosen::NotedLife(b)) => {
                    self.player(you).life >= i32::from(i16::from_le_bytes(b))
                }
                _ => false,
            },
            C::NotYourTurn => self.active_player != you,
            // Judged by `condition_about`, which knows "they".
            C::Attacking {
                filter,
                you: at_you,
            } => self.combat.as_ref().is_some_and(|c| {
                c.attackers.iter().any(|a| {
                    (!*at_you || a.attacking == Target::Player(you))
                        && self.objects.get(a.id).is_some_and(|o| {
                            o.zone == Zone::Battlefield
                                && self.characteristics(a.id).is_some_and(|ch| {
                                    filter.matches(a.id, o.controller, &ch, Some(source), Some(you))
                                })
                        })
                })
            }),
            C::YourMainPhase => self.active_player == you && self.step.is_main(),
            C::YourCombatPhase => {
                self.active_player == you && self.step.phase() == crate::turn::Phase::Combat
            }
            C::FirstCombatPhase => {
                self.step.phase() == crate::turn::Phase::Combat && self.combats_this_turn <= 1
            }
            C::FirstEndStep => self.step == Step::End && self.end_steps_this_turn <= 1,
            C::FirstUpkeep => self.step == Step::Upkeep && self.upkeeps_this_turn <= 1,
            C::NotBeingDeclaredAttacker => !self.declaring_attackers,
            C::HostCombatDamagedCreature => self
                .object_or_lki(source)
                .and_then(|o| o.attached_to)
                .is_some_and(|h| self.combat_damaged_creature_this_turn.contains(&h)),
            // Attacking as it left the battlefield, if it has (CR 608.2h).
            C::SourceAttacking => {
                self.combat
                    .as_ref()
                    .is_some_and(|c| c.attackers.iter().any(|a| a.id == source))
                    || (!self.objects.contains_key(source)
                        && self.lki.get(&source).is_some_and(|l| l.attacking))
            }
            C::SourceNotInCombat => !self.combat.as_ref().is_some_and(|c| c.is_in_combat(source)),
            // An intervening "if" about a source that has left asks about it
            // as it last existed (CR 603.4, 608.2h).
            C::SourceMonstrous => self
                .object_or_lki(source)
                .is_some_and(GameObject::monstrous),
            C::SourceRenowned => self.object_or_lki(source).is_some_and(GameObject::renowned),
            C::SourceSuspected(want) => {
                self.object_or_lki(source)
                    .is_some_and(GameObject::suspected)
                    == *want
            }
            C::SourceEnchanted | C::SourceEquipped => {
                let want = if *cond == C::SourceEnchanted {
                    crate::card::Subtype::AURA
                } else {
                    crate::card::Subtype::EQUIPMENT
                };
                // "When this creature dies, if it was enchanted" (Gunner
                // Conscript): what was attached to it as it left (CR
                // 603.10a), an Aura in the graveyard by now.
                if let Some(l) = self.lki.get(&source)
                    && l.object.zone == Zone::Battlefield
                    && self
                        .objects
                        .get(source)
                        .is_none_or(|o| o.zone != Zone::Battlefield)
                {
                    return l
                        .attached
                        .iter()
                        .any(|a| a.characteristics.has_subtype(want));
                }
                self.battlefield.iter().any(|id| {
                    self.objects[*id].attached_to == Some(source)
                        && self
                            .characteristics(*id)
                            .is_some_and(|c| c.has_subtype(want))
                })
            }
            C::OpponentLifeAtMost(n) => self
                .players_in_game()
                .any(|p| p != you && self.player(p).life <= *n),
            C::YourLife { n, at_least } => {
                let l = self.player(you).life;
                if *at_least { l >= *n } else { l <= *n }
            }
            C::YourLifeExactly(n) => self.player(you).life == *n,
            // CR 103.4: the starting life total.
            C::LifeVsStarting { at_least, below } => {
                let d = self.player(you).life - self.starting_life;
                if *below { d < 0 } else { d >= *at_least }
            }
            C::LifeAtMostHalfStarting => 2 * self.player(you).life <= self.starting_life,
            C::AnyPlayerLifeAtMost(n) => self.players_in_game().any(|p| self.player(p).life <= *n),
            C::MoreLifeThanOpponent => {
                let l = self.player(you).life;
                self.players_in_game()
                    .any(|p| p != you && self.player(p).life < l)
            }
            C::BasicLandTypes(n) => self.basic_land_types(you) >= *n as usize,
            C::SourceCountersHad { kind, n } => self.counters_or_had(source, *kind) >= *n,
            C::SourceCounters { kind, n, at_least } => {
                let have = self.counters_or_had(source, *kind);
                if *at_least { have >= *n } else { have <= *n }
            }
            C::SourceCounterParity { even } => {
                self.counters_or_had(source, crate::card::CounterKind::Any)
                    .is_multiple_of(2)
                    == *even
            }
            C::OpponentPoisonAtLeast(n) => self
                .players_in_game()
                .any(|p| p != you && self.player(p).poison >= *n),
            C::AttackedLastTurn => self.attacked_last_turn.contains(&(you, source)),
            C::PairedWithSoulbond => self.paired_with_soulbond(source),
            // Once it has left, as it last existed (CR 608.2h).
            C::Kicked => self.object_or_lki(source).is_some_and(|o| o.cast.kicked()),
            C::NotKicked => self.object_or_lki(source).is_some_and(|o| !o.cast.kicked()),
            C::KickedWith(which) => self
                .objects
                .get(source)
                .map(|o| o.cast)
                .or_else(|| self.lki.get(&source).map(|l| l.object.cast))
                .is_some_and(|c| {
                    let k = c.kicks();
                    match which {
                        0 => k & 1 != 0,
                        1 => k & 2 != 0,
                        _ => k & 3 == 3,
                    }
                }),
            C::ManaSpent {
                kind,
                at_least,
                that: false,
            } => self.spent_on(source).count(*kind) >= u32::from(*at_least),
            C::ActivationSpent { kind, n, exactly } => {
                let k = self
                    .this_way
                    .as_ref()
                    .and_then(|l| l.activation_spent)
                    .unwrap_or_default()
                    .count(*kind);
                if *exactly {
                    k == u32::from(*n)
                } else {
                    k >= u32::from(*n)
                }
            }
            // Judged by `condition_for`, which knows the triggering spell;
            // the vote and "if it entered under your control" are the
            // resolution's (`IfCondition` reads them).
            // `NotTheirTurn` is judged by `condition_about` (it knows
            // "they"), `TriggerIs` by `condition_for` (the triggering
            // object).
            C::ManaSpent { that: true, .. }
            | C::ThatNoneSpent { .. }
            | C::ThatKicked
            | C::ThatTeamwork
            | C::MoreVotes { .. }
            | C::NotTheirTurn
            | C::ThatLife { .. }
            | C::ThatCompared { .. }
            | C::ThatFewerLands
            | C::ThatIsOpponent
            | C::TargetControllerNoOtherCreatures
            | C::TriggerHadYourAura
            | C::ThatLostLife
            | C::WonClash
            | C::YouControlGreaterMv { .. }
            | C::YouControlOtherThanTarget { .. }
            | C::DiedOtherThanTarget { .. }
            | C::TriggerAttachedTo(_)
            | C::DefenderMostLife
            | C::ItEnteredUnderYourControl
            | C::SourceDamagedThatPlayer(_)
            | C::SourceDamagedThisTurn(_)
            | C::SourceDamagedOtherCreature
            | C::TriggerIs(_) => false,
            C::NoManaSpent => self.spent_on(source).count(crate::card::SpentKind::Total) == 0,
            C::XIs { n, at_least } => {
                let x = self.x_of(source);
                if *at_least { x >= *n } else { x <= *n }
            }
            C::Impending => self.objects.get(source).is_some_and(|o| {
                o.alt == AltCast::Impending && o.counters(crate::card::CounterKind::Time) > 0
            }),
            C::WebSlung(_) => match self.objects.get(source) {
                Some(o) => o.alt == AltCast::WebSlinging,
                None => self
                    .lki
                    .get(&source)
                    .is_some_and(|l| l.object.alt == AltCast::WebSlinging),
            },
            // CR 702.76a: the spell (cast for the card's alternative cost)
            // or the permanent it became.
            C::ProwlPaid => match self.objects.get(source) {
                Some(o) => {
                    matches!(o.alt, AltCast::Prowl)
                        || o.alt == AltCast::AltCost && self.pool.get(o.def).prowl
                }
                None => self
                    .lki
                    .get(&source)
                    .is_some_and(|l| l.object.alt == AltCast::Prowl),
            },
            C::ProwlDamage => {
                self.prowl_damage.iter().any(|(p, _)| *p == you)
                    && self.characteristics(source).is_some_and(|c| {
                        let every = crate::card::Subtype::ALL_CREATURE_TYPES;
                        self.prowl_damage.iter().any(|(p, t)| {
                            *p == you
                                && if *t == every {
                                    c.every_creature_type()
                                        || c.subtypes.iter().any(|s| s.is_creature_type())
                                } else {
                                    c.has_subtype(*t)
                                }
                        })
                    })
            }
            C::SneakPaidThisTurn(_) => {
                // As she last existed if she has left (CR 608.2h).
                self.object_or_lki(source)
                    .is_some_and(|o| o.alt == AltCast::Sneak)
                    && self.entered_this_turn.iter().any(|(_, id)| *id == source)
            }
            C::MayhemPaid => match self.objects.get(source) {
                Some(o) => o.alt == AltCast::Mayhem,
                None => self
                    .lki
                    .get(&source)
                    .is_some_and(|l| l.object.alt == AltCast::Mayhem),
            },
            // The spell, or the permanent it became (CR 118.9).
            C::AltPaid { kind, .. } => {
                use crate::card::PaidCost;
                let want = match kind {
                    PaidCost::Madness => AltCast::Madness,
                    PaidCost::Foretold => AltCast::Foretell,
                    PaidCost::Escaped => AltCast::Escape,
                    _ => AltCast::AltCost,
                };
                match self.objects.get(source) {
                    Some(o) => o.alt.kept() == want,
                    None => self
                        .lki
                        .get(&source)
                        .is_some_and(|l| l.object.alt.kept() == want),
                }
            }
            C::SneakPaid(_) => match self.objects.get(source) {
                Some(o) => o.alt == AltCast::Sneak,
                None => self
                    .lki
                    .get(&source)
                    .is_some_and(|l| l.object.alt == AltCast::Sneak),
            },
            C::Bargained => match self.objects.get(source) {
                Some(o) if o.zone == Zone::Hand => !self.bargain_candidates(you).is_empty(),
                Some(o) => o.cast.bargained(),
                None => self
                    .lki
                    .get(&source)
                    .is_some_and(|l| l.object.cast.bargained()),
            },
            C::Saddled => self.saddled.contains(&source),
            C::Beheld => self.object_or_lki(source).is_some_and(|o| o.cast.beheld()),
            C::Teamwork => match self.objects.get(source) {
                Some(o) => o.cast.teamwork(),
                None => self
                    .lki
                    .get(&source)
                    .is_some_and(|l| l.object.cast.teamwork()),
            },
            C::OptionalCostPaid => match self.objects.get(source) {
                Some(o) if o.zone == Zone::Hand => self
                    .pool
                    .get(o.def)
                    .optional_cost
                    .as_deref()
                    .is_some_and(|c| self.other_costs_payable(you, c, source)),
                Some(o) => o.cast.optional_paid(),
                None => self
                    .lki
                    .get(&source)
                    .is_some_and(|l| l.object.cast.optional_paid()),
            },
            C::OffspringPaid => self
                .objects
                .get(source)
                .map(|o| o.cast.offspring())
                .or_else(|| self.lki.get(&source).map(|l| l.object.cast.offspring()))
                .unwrap_or(false),
            C::Escaped => self
                .object_or_lki(source)
                .is_some_and(|o| o.alt.kept() == AltCast::Escape),
            // "If this ability has been activated four or more times this
            // turn": the source's counted activations, this one included.
            C::ActivatedThisTurn(n) => {
                self.activated_once
                    .iter()
                    .filter(|(id, _)| *id == source)
                    .count()
                    >= *n as usize
            }
            C::EachHandEmpty => self
                .players_in_game()
                .all(|p| self.player(p).hand.is_empty()),
            C::LibraryAtMost(n) => self
                .players_in_game()
                .any(|p| self.player(p).library.len() <= *n as usize),
            C::HandExactly(n) => self.cards_in_hand(you) == *n as usize,
            C::CardsInHand { n, at_most } => {
                let h = self.cards_in_hand(you);
                if *at_most {
                    h <= *n as usize
                } else {
                    h >= *n as usize
                }
            }
            // "If an opponent controls an Island" (Mogg Salvage): that
            // opponent's own permanents, whatever the filter names.
            C::OpponentControls { filter, at_least } => {
                self.players_in_game().filter(|p| *p != you).any(|p| {
                    let filter = &*self.source_filter(filter, Some(source), None);
                    let n = self
                        .permanents_of(p)
                        .filter(|id| {
                            self.characteristics(*id)
                                .is_some_and(|c| filter.matches(*id, p, &c, Some(source), Some(p)))
                                && self.status_ok(filter, *id)
                        })
                        .count();
                    // "an opponent controls no basic lands": 0 is none.
                    if *at_least == 0 {
                        n == 0
                    } else {
                        n >= *at_least as usize
                    }
                })
            }
            C::SourceIs(filter) => match self.objects.get(source) {
                Some(o) => {
                    self.characteristics_or_lki(source).is_some_and(|c| {
                        filter.matches(source, o.controller, &c, Some(source), Some(you))
                    }) && self.status_ok(filter, source)
                }
                // A leaves-the-battlefield trigger's "if it isn't a token"
                // (Sphinx of False Conclusions): the permanent as it last
                // existed (CR 603.10a, 608.2h).
                None => self.lki.get(&source).is_some_and(|l| {
                    let o = &l.object;
                    self.characteristics_or_lki(source).is_some_and(|c| {
                        filter.matches(source, o.controller, &c, Some(source), Some(you))
                    }) && self.lki_status_ok(filter, source, l)
                        && {
                            // What was attached to it is judged above.
                            let mut q = filter.status;
                            q.enchanted = None;
                            q.equipped = false;
                            q.enchanted_or_equipped = false;
                            q.modified = false;
                            !q.any() || self.status_quals_ok(q, source, o)
                        }
                }),
            },
            C::AttachedInCombatWith(filter) => {
                let host = self.objects.get(source).and_then(|o| o.attached_to);
                host.zip(self.combat.as_ref()).is_some_and(|(host, c)| {
                    c.attackers
                        .iter()
                        .flat_map(|a| {
                            let theirs: &[ObjId] = if a.id == host { &a.blockers } else { &[] };
                            let attacker = a.blockers.contains(&host).then_some(a.id);
                            theirs.iter().copied().chain(attacker)
                        })
                        .any(|other| {
                            self.objects.get(other).is_some_and(|o| {
                                self.characteristics(other).is_some_and(|ch| {
                                    filter.matches(
                                        other,
                                        o.controller,
                                        &ch,
                                        Some(source),
                                        Some(you),
                                    )
                                })
                            })
                        })
                })
            }
            // An Aura whose host left before it did was attached to nothing
            // as it last existed (Historian's Wisdom's ruling).
            C::AttachedIs(filter) => self
                .object_or_lki(source)
                .and_then(|o| o.attached_to)
                .filter(|_| {
                    self.objects.contains_key(source)
                        || !self.lki.get(&source).is_some_and(|l| l.host_left)
                })
                .is_some_and(|host| {
                    self.object_or_lki(host).is_some_and(|h| {
                        self.characteristics_or_lki(host).is_some_and(|c| {
                            filter.matches(host, h.controller, &c, Some(source), Some(you))
                        })
                    }) && if self.objects.contains_key(host) {
                        self.status_ok(filter, host)
                    } else {
                        self.lki
                            .get(&host)
                            .is_some_and(|l| self.lki_status_ok(filter, host, l))
                    }
                }),
            C::HappilyEverAfter => {
                let mut colors = ColorSet::default();
                let mut types = self
                    .player(you)
                    .graveyard
                    .iter()
                    .map(|id| &self.objects[*id])
                    .filter(|o| o.kind != ObjKind::Token)
                    .fold(crate::card::TypeSet::default(), |t, o| {
                        t.union(self.card_types(o))
                    });
                for id in &self.battlefield {
                    if self.objects[*id].controller == you
                        && let Some(c) = self.characteristics(*id)
                    {
                        colors = colors.union(c.colors);
                        types = types.union(c.types);
                    }
                }
                colors.iter().count() == 5
                    && types.len() >= 6
                    && self.player(you).life >= self.starting_life
            }
            C::MostCommonColor(c) => self.most_common_colors().contains(*c),
            C::SourceOnBattlefield => self
                .objects
                .get(source)
                .is_some_and(|o| o.zone == Zone::Battlefield),
            C::SourceNotOwned => self
                .objects
                .get(source)
                .is_some_and(|o| o.zone == Zone::Battlefield && o.owner != you),
            C::SourceModified => self.modified(
                source,
                |id| {
                    self.characteristics(id)
                        .is_some_and(|c| c.has_subtype(crate::card::Subtype::EQUIPMENT))
                },
                |id| {
                    self.characteristics(id)
                        .is_some_and(|c| c.has_subtype(crate::card::Subtype::AURA))
                },
            ),
            C::TotalPower(n) => {
                let total: i32 = self
                    .battlefield
                    .iter()
                    .filter(|id| self.objects[**id].controller == you)
                    .filter_map(|id| self.characteristics(*id))
                    .filter(Characteristics::is_creature)
                    .map(|c| c.power())
                    .sum();
                total >= i32::try_from(*n).unwrap_or(i32::MAX)
            }
            C::DifferentPowers(n) => {
                let mut powers: Vec<i32> = self
                    .battlefield
                    .iter()
                    .filter(|id| self.objects[**id].controller == you)
                    .filter_map(|id| self.characteristics(*id))
                    .filter(Characteristics::is_creature)
                    .map(|c| c.power())
                    .collect();
                powers.sort_unstable();
                powers.dedup();
                powers.len() >= *n as usize
            }
            C::And(a, b) => {
                self.condition_now(a, you, source) && self.condition_now(b, you, source)
            }
            C::TotalToughness(n) => {
                let total: i32 = self
                    .creatures_of(you)
                    .filter_map(|id| self.characteristics(id))
                    .map(|c| c.toughness())
                    .sum();
                total >= i32::try_from(*n).unwrap_or(i32::MAX)
            }
            C::OpponentHasMoreBy { what, by } => {
                let mine = self.more_count(*what, you);
                self.players_in_game()
                    .any(|p| p != you && self.more_count(*what, p) >= mine + i64::from(*by))
            }
            C::MoreThanEach(what) => {
                let mine = self.more_count(*what, you);
                self.players_in_game()
                    .all(|p| p == you || self.more_count(*what, p) < mine)
            }
            C::Seat(c) => self.seat_cond(*c, you, source, None),
            C::APlayerMoreThanEach(what) => self.players_in_game().any(|q| {
                let theirs = self.more_count(*what, q);
                self.players_in_game()
                    .all(|p| p == q || self.more_count(*what, p) < theirs)
            }),
            C::OpponentHasMore(what) => {
                let n = |p: PlayerId| -> i64 {
                    match what {
                        crate::card::MoreWhat::Creatures => i64::try_from(
                            self.battlefield
                                .iter()
                                .filter(|id| {
                                    self.objects[**id].controller == p
                                        && self
                                            .characteristics(**id)
                                            .is_some_and(|c| c.is_creature())
                                })
                                .count(),
                        )
                        .unwrap_or(i64::MAX),
                        crate::card::MoreWhat::Life => i64::from(self.player(p).life),
                        crate::card::MoreWhat::CardsInHand => {
                            i64::try_from(self.cards_in_hand(p)).unwrap_or(i64::MAX)
                        }
                    }
                };
                let mine = n(you);
                self.players_in_game().any(|p| p != you && n(p) > mine)
            }
            C::EachGreatestPowerYours => {
                let creatures: SmallVec<[(PlayerId, i32); 8]> = self
                    .battlefield
                    .iter()
                    .filter_map(|id| {
                        let c = self.characteristics(*id)?;
                        c.is_creature()
                            .then(|| (self.objects[*id].controller, c.power()))
                    })
                    .collect();
                let most = creatures.iter().map(|(_, p)| *p).max();
                most.is_none_or(|m| creatures.iter().all(|(c, p)| *p != m || *c == you))
            }
            C::OpponentMoreLands => {
                let lands = |p: PlayerId| {
                    self.battlefield
                        .iter()
                        .filter(|id| {
                            self.objects[**id].controller == p
                                && self.characteristics(**id).is_some_and(|c| c.is_land())
                        })
                        .count()
                };
                let mine = lands(you);
                self.players_in_game().any(|p| p != you && lands(p) > mine)
            }
            _ => self.condition_history(cond, you, source),
        }
    }

    /// The conditions that need no characteristics of permanents (zones,
    /// counts, what happened this turn, the step), shared by
    /// `condition_now` and the layer system; `false` for the rest.
    #[allow(clippy::too_many_lines)] // one arm per condition
    pub fn condition_history(
        &self,
        cond: &crate::card::StaticCondition,
        you: PlayerId,
        source: ObjId,
    ) -> bool {
        use crate::card::StaticCondition as C;
        match cond {
            C::SourceHistory(h) => self.source_history(*h, you, source),
            C::SourceExiled => self
                .objects
                .get(source)
                .is_some_and(|o| o.zone == Zone::Exile),
            C::SourceInGraveyard => self
                .objects
                .get(source)
                .is_some_and(|o| o.zone == Zone::Graveyard),
            C::ThisOnBattlefield => self
                .objects
                .get(source)
                .is_some_and(|o| o.zone == Zone::Battlefield),
            C::SourceSuspended => self
                .objects
                .get(source)
                .is_some_and(|o| self.is_suspended(o)),
            // CR 500.1: one of your first turns, and it's your turn.
            C::EarlyTurn(n) => self.active_player == you && self.player(you).turns_begun <= *n,
            C::OpponentNoncombatLastTurn => self
                .players_in_game()
                .any(|p| p != you && self.noncombat_last_turn & (1 << p.index().min(7)) != 0),
            C::SharedCreatureType(n) => self.shared_creature_type(you) >= *n as usize,
            C::NoCombatDamageSinceLastTurn => {
                self.combat_damaged_since_turn & (1 << you.index().min(7)) == 0
            }
            C::HandAtTurnStart { empty } => {
                (self.hand_empty_at_turn_start & (1 << you.index().min(7)) != 0) == *empty
            }
            C::LostLifeLastTurn(who) => self.players_in_game().any(|p| {
                (if *who == crate::card::TurnWho::You {
                    p == you
                } else {
                    p != you
                }) && self.lost_life_last_turn & (1 << p.index().min(7)) != 0
            }),
            C::CreatureEnteredLastTurn => {
                self.creature_entered_last_turn & (1 << you.index().min(7)) != 0
                    && self
                        .creatures_entered_last
                        .iter()
                        .any(|(p, id)| *p == you && *id != source)
            }
            C::GraveyardCards { filter, at_least } => {
                let n = self
                    .player(you)
                    .graveyard
                    .iter()
                    .filter(|id| {
                        let c = self.zone_characteristics(**id, &self.objects[**id]);
                        filter.matches(**id, you, &c, None, Some(you))
                    })
                    .count();
                n >= *at_least as usize
            }
            C::NoCardInHand(filter) => !self.player(you).hand.iter().any(|id| {
                let c = self.zone_characteristics(*id, &self.objects[*id]);
                filter.matches(*id, you, &c, None, Some(you))
            }),
            C::OpponentGraveyard(n) | C::DefenderGraveyard(n) => self
                .players_in_game()
                .any(|p| p != you && self.player(p).graveyard.len() >= *n as usize),
            C::ManaValuesInGraveyard(n) => {
                let mut seen = 0u64;
                for g in &self.player(you).graveyard {
                    let mv = self.mana_value(&self.objects[*g]);
                    seen |= 1 << mv.min(63);
                }
                seen.count_ones() >= *n
            }
            C::SourceExertedThisTurn => self
                .exerted
                .iter()
                .any(|(id, p)| *id == source && *p == self.active_player),
            C::SourceAttackingAlone => self
                .combat
                .as_ref()
                .is_some_and(|c| c.attackers.len() == 1 && c.attackers[0].id == source),
            C::AttackedTotalPower(n) => {
                self.active_player == you
                    && self
                        .combat
                        .as_ref()
                        .is_some_and(|c| c.attacked_power >= i32::from(*n))
            }
            C::SourceAttackedOrBlocked => self.combat.as_ref().is_some_and(|c| {
                c.attacker(source).is_some()
                    || c.attackers.iter().any(|a| a.blockers.contains(&source))
                    || c.left.contains(&source)
            }),
            C::SourceBlocked => self
                .combat
                .as_ref()
                .and_then(|c| c.attacker(source))
                .is_some_and(|a| a.blocked),
            C::SourceBeingBlocked => self
                .combat
                .as_ref()
                .and_then(|c| c.attacker(source))
                .is_some_and(|a| !a.blockers.is_empty()),
            // "you've cast another spell named Approach of the Second Sun
            // this game": the source itself among them, cast by `you`.
            C::CastSelfNamedThisGame => {
                let Some(def) = self
                    .objects
                    .get(source)
                    .or_else(|| self.lki.get(&source).map(|l| &l.object))
                    .map(|o| o.def)
                else {
                    return false;
                };
                let name = &self.pool.get(def).name;
                self.cast_this_game
                    .iter()
                    .filter(|(p, d)| *p == you && self.pool.get(*d).name == *name)
                    .count()
                    >= 2
            }
            // "from your hand": cast by you, and the hand was yours.
            C::CastFrom(zone) => {
                self.object_or_lki(source).is_some_and(|o| {
                    o.cast.cast_from() == Some(*zone)
                            // Not an opponent's hand (Silent-Blade Oni).
                            && (*zone != Zone::Hand || o.owner == you)
                }) && (*zone != Zone::Hand || self.cast_by(source) == Some(you))
            }
            C::Happened { count, cmp, n } => self.turn_count_holds(count, *cmp, *n, you, source),
            C::CountAtLeast(c, n) => self.eval_count_of(c, source, you) >= *n,
            C::CountAtLeastLibrary(c) => {
                self.eval_count_of(c, source, you) as usize >= self.player(you).library.len()
            }
            C::UnspentMana(n) => self.unspent_mana(you) >= *n,
            // "the top card of your library is a Goblin card": by its
            // printed characteristics, once it is revealed (CR 401.5).
            C::TopCard(f) => self.shown_top(you).is_some_and(|t| {
                let o = &self.objects[t];
                f.matches(
                    t,
                    o.owner,
                    &self.zone_characteristics(t, o),
                    Some(source),
                    Some(you),
                )
            }),
            C::Night => self.desig.day_night == DayNight::Night,
            C::NthResolution(n) => self.resolution_number == *n,
            C::MoreCardsInHand => {
                let mine = self.cards_in_hand(you);
                self.players_in_game()
                    .all(|p| p == you || self.cards_in_hand(p) < mine)
            }
            // "That player" unknown here: only the defending player.
            C::PlayerHand { .. } | C::PlayerMoreHand(_) => {
                self.condition_about(cond, you, source, None, None)
            }
            C::LibraryEmpty => self.player(you).library.is_empty(),
            C::OpponentPoison(n) => self
                .players_in_game()
                .any(|p| p != you && self.player(p).poison >= *n),
            C::OwnCardInExile => !self.player(you).exile.is_empty(),
            C::OpponentOwnsCardInExile => self
                .players_in_game()
                .any(|p| p != you && !self.player(p).exile.is_empty()),
            C::PlayedLandThisTurn => self.player(you).lands_played_this_turn > 0,
            C::RingBearer { source: false } => self.ring_bearer(you).is_some(),
            C::RingBearer { source: true } => self.ring_bearer(you) == Some(source),
            C::YourLibraryAtLeast(n) => self.player(you).library.len() >= *n as usize,
            C::CreatureCardsAbove(n) => {
                let graveyard = &self.player(you).graveyard;
                let Some(at) = graveyard.iter().position(|c| *c == source) else {
                    return false;
                };
                let above = graveyard.get(at + 1..).unwrap_or_default();
                let creature = |c: &ObjId| {
                    self.zone_characteristics(*c, &self.objects[*c])
                        .is_creature()
                };
                if *n == 0 {
                    above.first().is_some_and(creature)
                } else {
                    above.iter().filter(|c| creature(c)).count() >= *n as usize
                }
            }
            C::AnyGraveyardAtLeast(n) => self
                .players_in_game()
                .any(|p| self.player(p).graveyard.len() >= *n as usize),
            C::EachPlayerLifeAtMost(n) => self.players_in_game().all(|p| self.player(p).life <= *n),
            C::OwnInExile(filter) => self.player(you).exile.iter().any(|id| {
                let o = &self.objects[*id];
                // A face-down card has no characteristics and no
                // Adventure (CR 708.2a), whoever may look at it.
                if o.exiled_face_down() {
                    return false;
                }
                let c = self.zone_characteristics(*id, o);
                filter.matches(*id, you, &c, None, Some(you))
                    && Self::card_quals_ok(&filter.status, self.pool.get(o.def))
            }),
            C::ExiledWith(n) => self.count_exiled_with(source, None, you) >= *n as usize,
            C::EverExiledWith(n) => self.count_ever_exiled_with(source) >= *n as usize,
            C::TypesExiledWith(n) => self.types_exiled_with(source) >= *n,
            C::ManaValuesExiledWith(n) => self.mana_values_exiled_with(source) >= *n,
            C::ExiledWithShareType => self.exiled_with_share_type(source),
            C::Monarch => self.desig.monarch == Some(you),
            C::Initiative => self.desig.initiative == Some(you),
            C::CompletedDungeon => self.desig.completed(you) > 0,
            C::CompletedDungeonNamed(i) => self.desig.completed_names(you) & (1 << (i & 7)) != 0,
            C::RingTempted(n) => self.desig.tempted(you) >= *n,
            C::CityBlessing => self.desig.blessed(you),
            C::NoExtraTurnBegun => !self.player(you).began_extra_turn,
            C::ExtraTurn => self.extra_turn_now,
            C::EnduringStory => self.desig.storied(you),
            C::NoEnduringStory => !self.desig.storied(you),
            C::MaxSpeed => self.desig.speed(you) >= 4,
            C::Chose(i) => self
                .objects
                .get(source)
                .or_else(|| self.lki.get(&source).map(|l| &l.object))
                .is_some_and(|o| o.chosen == Chosen::Option(*i)),
            // CR 508.6: attacked by a creature declared as an attacker, still
            // attacking or not; not by one put onto the battlefield
            // attacking (CR 508.4).
            C::During(crate::card::TurnTime::AttackedThisStep) => {
                self.step == crate::turn::Step::DeclareAttackers
                    && self
                        .player_attackers_this_turn
                        .get(self.combat_attacks_from..)
                        .is_some_and(|now| now.iter().any(|(_, p)| *p == you))
            }
            // CR 503.2: any time after the turn's first upkeep step.
            C::During(t @ crate::card::TurnTime::OpponentAfterUpkeep) => {
                t.now(self.step, self.active_player, you)
                    || self.active_player != you
                        && self.step == crate::turn::Step::Upkeep
                        && self.upkeeps_this_turn > 1
            }
            // CR 506.8f: not in a combat phase without a declare blockers
            // step.
            C::During(t @ crate::card::TurnTime::AfterBlockers) => {
                t.now(self.step, self.active_player, you)
                    && self.combat.as_ref().is_some_and(|c| c.blockers_step)
            }
            // CR 506.8d: after the first combat phase, a step or phase
            // added after it too.
            C::During(t @ crate::card::TurnTime::AfterCombat) => {
                t.now(self.step, self.active_player, you)
                    || self.combats_this_turn > 1
                    || self.combats_this_turn == 1 && self.combat.is_none()
            }
            // "Cast this spell only before attackers are declared." (Master
            // Warcraft): before the turn's first combat's declaration (the
            // card's rulings, CR 506.8d), not a later combat's beginning or
            // a step that comes after the first; before the end of the
            // precombat main phase if that combat was skipped (CR 506.8e).
            C::During(
                t @ (crate::card::TurnTime::BeforeAttackers
                | crate::card::TurnTime::YourTurnBeforeAttackers
                | crate::card::TurnTime::BeforeCombatDamage
                | crate::card::TurnTime::OpponentBeforeAttackers
                | crate::card::TurnTime::OpponentBeforeCombat),
            ) => {
                t.now(self.step, self.active_player, you)
                    && match self.combats_this_turn {
                        0 => !self.combat_skipped,
                        n => n == 1 && self.combat.is_some(),
                    }
            }
            C::During(t) => t.now(self.step, self.active_player, you),
            C::NotYourMainPhase => !(self.active_player == you && self.step.is_main()),
            // Before any spell is cast, a card not yet cast would be the
            // first (Once Upon a Time); a copy on the stack never is.
            C::FirstSpellThisGame => match self.player(you).first_spell {
                Some(s) => s == source,
                None => self.objects.get(source).is_some_and(|o| !o.is_copy()),
            },
            // "if you cast it": not another player's spell this player
            // took control of (Aethersnatch) or that enters under their
            // control (Gather Specimens).
            C::WasCast => {
                self.object_or_lki(source)
                    .is_some_and(|o| o.cast.cast_from().is_some())
                    && self.cast_by(source) == Some(you)
            }
            C::ItWasCast => self
                .objects
                .get(source)
                .or_else(|| self.lki.get(&source).map(|l| &l.object))
                .is_some_and(|o| o.cast.cast_from().is_some()),
            C::CameFrom { zone, wording } => self
                .objects
                .get(source)
                .or_else(|| self.lki.get(&source).map(|l| &l.object))
                .is_some_and(|o| {
                    // A card in a hand is in its owner's: cast from an
                    // opponent's (Silent-Blade Oni), it isn't from yours.
                    (o.cast.cast_from() == Some(*zone) || o.cast.entered_from() == Some(*zone))
                        && (*wording < 3 && *zone != Zone::Hand || o.owner == you)
                }),
            C::NotCastFrom(zone) => self
                .objects
                .get(source)
                .or_else(|| self.lki.get(&source).map(|l| &l.object))
                .is_some_and(|o| {
                    o.cast.cast_from().is_some_and(|z| {
                        // "from anywhere other than your hand": an
                        // opponent's hand is.
                        z != *zone || *zone == Zone::Hand && o.owner != you
                    })
                }),
            // The layer system and `condition_now` judge both parts their
            // own way.
            C::And(a, b) => {
                self.condition_history(a, you, source) && self.condition_history(b, you, source)
            }
            _ => false,
        }
    }

    /// A player's count of creatures, life, or cards in hand, as an
    /// "an opponent has more ... than you" condition compares them.
    fn more_count(&self, what: crate::card::MoreWhat, p: PlayerId) -> i64 {
        match what {
            crate::card::MoreWhat::Creatures => i64::try_from(
                self.battlefield
                    .iter()
                    .filter(|id| {
                        self.objects[**id].controller == p
                            && self.characteristics(**id).is_some_and(|c| c.is_creature())
                    })
                    .count(),
            )
            .unwrap_or(i64::MAX),
            crate::card::MoreWhat::Life => i64::from(self.player(p).life),
            crate::card::MoreWhat::CardsInHand => {
                i64::try_from(self.cards_in_hand(p)).unwrap_or(i64::MAX)
            }
        }
    }

    /// The most creatures `p` controls that share one creature type (CR
    /// 205.3m): those with every creature type (changeling, CR 702.73a)
    /// count for each type.
    #[cold]
    #[inline(never)]
    pub fn shared_creature_type(&self, p: PlayerId) -> usize {
        let mut every = 0;
        let mut counts: Vec<(crate::card::Subtype, usize)> = Vec::new();
        for id in self.permanents_of(p) {
            let Some(c) = self.characteristics(id) else {
                continue;
            };
            if !c.is_creature() {
                continue;
            }
            if c.every_creature_type() {
                every += 1;
                continue;
            }
            for s in c.subtypes.iter().filter(|s| s.is_creature_type()) {
                match counts.iter_mut().find(|(t, _)| t == s) {
                    Some((_, k)) => *k += 1,
                    None => counts.push((*s, 1)),
                }
            }
        }
        every + counts.iter().map(|(_, k)| *k).max().unwrap_or(0)
    }

    /// What `source` did or had done to it (`SourceHistory`), for `you`.
    pub fn source_history(
        &self,
        h: crate::card::SourceHistory,
        you: PlayerId,
        source: ObjId,
    ) -> bool {
        use crate::card::SourceHistory as H;
        match h {
            H::CountersPut { plus } => self
                .counters_put_this_turn
                .iter()
                .any(|&(o, by, p)| o == source && by == you && (p || !plus)),
            H::DealtDamage { combat } => self
                .dealt_damage_ever
                .iter()
                .any(|&(o, c)| o == source && (c || !combat)),
            H::EnteredThisTurn => self.object_or_lki(source).is_some_and(|o| {
                o.zone == Zone::Battlefield && o.timestamp >= self.turn_started_at
            }),
            // Declared as an attacker in the current combat (CR 506.1):
            // still attacking, or removed from combat since (`left` holds
            // blockers too, so it counts only a creature that attacked this
            // turn). An attack in an earlier combat phase doesn't count.
            H::AttackedThisCombat => self.combat.as_ref().is_some_and(|c| {
                c.attacker(source).is_some()
                    || (c.left.contains(&source) && self.attackers_this_turn.contains(&source))
            }),
            H::DamagedOpponentThisTurn => self
                .damaged_players_this_turn
                .iter()
                .any(|&(o, p)| o == source && p != you),
            H::AttackedThisTurn => self.attackers_this_turn.contains(&source),
            H::AnotherActivated => self
                .characteristics(source)
                .is_some_and(|c| self.count_activated(&c) >= 2),
            H::AttackedOrBlockedThisTurn => {
                self.attackers_this_turn.contains(&source)
                    || self.blockers_this_turn.contains(&source)
            }
            H::WasBlockedThisTurn => self.blocks_this_turn.iter().any(|b| b.attacker == source),
            H::BlockedWithColorThisTurn(c) => self.blocks_this_turn.iter().any(|b| {
                (b.attacker == source && b.blocker_c.colors.contains(c))
                    || (b.blocker == source && b.attacker_c.colors.contains(c))
            }),
        }
    }

    /// CR 700.9: a permanent is modified if it has a counter, is equipped,
    /// or is enchanted by an Aura its controller controls; `equipment` and
    /// `aura` say what an attached object is.
    pub fn modified(
        &self,
        id: ObjId,
        equipment: impl Fn(ObjId) -> bool,
        aura: impl Fn(ObjId) -> bool,
    ) -> bool {
        let Some(o) = self.objects.get(id) else {
            // As it last existed (CR 608.2h).
            return self.lki.get(&id).is_some_and(|l| {
                l.object.counters.iter().any(|(_, n)| *n > 0)
                    || l.attached.iter().any(|a| {
                        a.is_equipment() || (a.controller == l.object.controller && a.is_aura())
                    })
            });
        };
        if o.counters.iter().any(|(_, n)| *n > 0) {
            return true;
        }
        self.battlefield.iter().any(|a| {
            let att = &self.objects[*a];
            att.attached_to == Some(id)
                && (equipment(*a) || (att.controller == o.controller && aura(*a)))
        })
    }

    /// "if two or more of those creatures are attacking you and/or
    /// planeswalkers you control" (Mangara, the Diplomat), of the declared
    /// attackers, as its ability resolves: those still attacking, and those
    /// that left the battlefield attacking, by what they were attacking
    /// then (CR 608.2h). One removed from combat is no longer attacking.
    pub(crate) fn those_attacking_you(
        &self,
        filter: &crate::card::ObjFilter,
        you: PlayerId,
        source: ObjId,
    ) -> usize {
        let Some(c) = &self.combat else {
            return 0;
        };
        let declared = |a: &&Attacker| self.attackers_this_turn.contains(&a.id);
        let still = c.attackers.iter().filter(declared).filter(|a| {
            self.objects.get(a.id).is_some_and(|o| {
                self.characteristics(a.id).is_some_and(|ch| {
                    filter.matches(a.id, o.controller, &ch, Some(source), Some(you))
                }) && self.status_ok(filter, a.id)
                    && self.player_quals_ok(&filter.status, a.id, you)
            })
        });
        let left = c.left_attackers.iter().filter(declared).filter(|a| {
            !self.objects.contains_key(a.id)
                && self.lki.get(&a.id).is_some_and(|l| {
                    l.attacking
                        && filter.matches(
                            a.id,
                            l.object.controller,
                            &l.characteristics,
                            Some(source),
                            Some(you),
                        )
                        && self.lki_status_ok(filter, a.id, l)
                })
                && match a.attacking {
                    Target::Player(p) => p == you,
                    Target::Object(pw) => {
                        self.object_or_lki(pw).is_some_and(|o| o.controller == you)
                            && self
                                .characteristics_or_lki(pw)
                                .is_some_and(|c| c.types.contains(CardType::Planeswalker))
                    }
                }
        });
        still.count() + left.count()
    }

    /// "Whenever a creature an opponent controls with the greatest power
    /// among creatures that player controls dies" (Kraven the Hunter):
    /// whether `old`'s last known `stat` is beaten by a creature its
    /// controller controlled then, those leaving with it too (its ruling,
    /// CR 603.10a).
    fn lki_beaten(
        &self,
        f: &crate::card::ObjFilter,
        stat: crate::card::Stat,
        old: ObjId,
        last: &LastKnown,
    ) -> bool {
        let (quals, obj) = (&f.status, &last.object);
        let mut g = f.clone();
        g.status.greatest = None;
        g.who = None;
        g.relation = crate::card::Relation::Any;
        let value = |c: &Characteristics, o: &GameObject| -> i64 {
            match stat {
                crate::card::Stat::Power => i64::from(c.power),
                crate::card::Stat::Toughness => i64::from(c.toughness),
                crate::card::Stat::ManaValue => i64::from(self.mana_value(o)),
            }
        };
        let mine = value(&last.characteristics, obj);
        let beats = |x: ObjId, o: &GameObject, c: &Characteristics, status: bool| {
            (quals.greatest_all || o.controller == obj.controller)
                && g.matches(x, obj.controller, c, None, None)
                && status
                && if quals.least {
                    value(c, o) < mine
                } else {
                    value(c, o) > mine
                }
        };
        self.battlefield.iter().any(|&x| {
            self.characteristics(x)
                .is_some_and(|c| beats(x, &self.objects[x], &c, self.status_ok(&g, x)))
        }) || self.lookback.iter().flatten().any(|b| {
            // Gone already, in the same event.
            b.id != old
                && self
                    .objects
                    .get(b.id)
                    .is_none_or(|o| o.zone != Zone::Battlefield)
                && self.lki.get(&b.id).is_some_and(|l| {
                    let status = self.lki_status_ok(&g, b.id, l);
                    beats(b.id, &l.object, &b.characteristics, status)
                })
        })
    }

    /// The state qualifiers of a filter that a permanent's last known
    /// information answers (CR 603.10a: leaves-the-battlefield abilities
    /// look back): tapped, token, counters, face down, enchanted, equipped,
    /// suspected, transformed, and modified (CR 700.9; its Auras and
    /// Equipment are still attached as the event is seen, the state-based
    /// actions not yet performed). Other qualifiers don't restrict here.
    pub fn lki_status_ok(&self, f: &crate::card::ObjFilter, old: ObjId, last: &LastKnown) -> bool {
        let obj = &last.object;
        // With an alternative, one side must match whole ("attacking
        // Kithkin or Elf", Kithkin Mourncaller): its characteristics and
        // its state, as `status_ok`.
        if let Some(alt) = &f.or {
            if !f.needs_state_own() && !alt.needs_state() {
                return true;
            }
            let mut base = f.clone();
            base.or = None;
            let c = &last.characteristics;
            let side = |g: &crate::card::ObjFilter| {
                g.matches(old, obj.controller, c, None, None) && self.lki_status_ok(g, old, last)
            };
            return side(&base) || side(alt);
        }
        if f.tapped.is_some_and(|t| obj.tapped != t) {
            return false;
        }
        // "Whenever an attacking creature you control dies" (CR 506.4):
        // attacking or blocking as it left the battlefield.
        if (f.attacking && !last.attacking) || (f.blocking && !last.blocking) {
            return false;
        }
        let quals = f.status;
        if quals
            .token
            .is_some_and(|t| (obj.kind == ObjKind::Token) != t)
        {
            return false;
        }
        if quals.counter.is_some_and(|c| !obj.counters_match(c)) {
            return false;
        }
        // "Whenever a face-down creature you control dies" (Yarus, Roar of
        // the Old Gods): face down as it left (CR 708.2).
        let face_down = self.pool.is_face_down(obj.def);
        if (quals.face_down && !face_down)
            || (quals.nameless && !self.pool.is_nameless(obj.def))
            || (quals.face_up && face_down)
        {
            return false;
        }
        // "Whenever an equipped creature you control dies" (Stone Haven
        // Outfitter): what was attached to it as it left (CR 603.10a).
        let had = |s: crate::card::Subtype| {
            last.attached
                .iter()
                .any(|a| a.characteristics.has_subtype(s))
        };
        if (quals.equipped && !had(crate::card::Subtype::EQUIPMENT))
            || quals
                .enchanted
                .is_some_and(|e| had(crate::card::Subtype::AURA) != e)
            || (quals.enchanted_or_equipped
                && !had(crate::card::Subtype::AURA)
                && !had(crate::card::Subtype::EQUIPMENT))
        {
            return false;
        }
        if quals.suspected.is_some_and(|s| obj.suspected() != s)
            || (quals.transformed && !self.is_transformed(old, obj))
        {
            return false;
        }
        if quals
            .greatest
            .is_some_and(|stat| self.lki_beaten(f, stat, old, last))
        {
            return false;
        }
        if quals.modified && !obj.counters.iter().any(|(_, n)| *n > 0) {
            let attached = last
                .attached
                .iter()
                .any(|a| a.is_equipment() || (a.controller == obj.controller && a.is_aura()));
            if !attached {
                return false;
            }
        }
        true
    }

    /// `with_same_of` for a relation to the cards exiled with `source`
    /// (CR 607.2a: "with the same name as the exiled card", "that shares a
    /// card type with a card exiled with this creature"): any of them,
    /// each as it is in exile; a card exiled face down has no
    /// characteristics to share (CR 406.3a). None, nothing matches.
    fn with_same_exiled(
        &self,
        f: &crate::card::ObjFilter,
        what: crate::card::SameWhat,
        source: Option<ObjId>,
    ) -> crate::card::ObjFilter {
        use crate::card::SameWhat;
        let mut base = f.clone();
        base.same = None;
        let exiled: SmallVec<[ObjId; 2]> = source
            .map(|s| {
                self.exiled_with(s)
                    .filter(|id| !self.objects[*id].exiled_face_down())
                    .collect()
            })
            .unwrap_or_default();
        let nothing = |mut g: crate::card::ObjFilter| {
            g.named = Some((crate::card::NameId::NONE, true));
            g
        };
        match what {
            SameWhat::Name => {
                let mut names: SmallVec<[crate::card::NameId; 2]> = exiled
                    .iter()
                    .map(|id| self.base_characteristics(&self.objects[*id]).name)
                    .collect();
                names.sort_unstable_by_key(|n| n.0);
                names.dedup();
                // One alternative per name, the filter's own last.
                let mut out: Option<crate::card::ObjFilter> = None;
                for n in names.into_iter().rev() {
                    let mut g = base.clone();
                    g.set_named(Some((n, true)), &self.pool);
                    if let Some(next) = out.take() {
                        g.or = Some(Box::new(next));
                    }
                    out = Some(g);
                }
                out.unwrap_or_else(|| nothing(base))
            }
            SameWhat::SharesType => {
                let mut types = crate::card::TypeSet::default();
                for id in &exiled {
                    types = types.union(self.base_characteristics(&self.objects[*id]).types);
                }
                if types.is_empty() {
                    nothing(base)
                } else {
                    base.any_types = types;
                    base
                }
            }
            SameWhat::Color => {
                let mut colors = crate::mana::ColorSet::default();
                for id in &exiled {
                    colors = colors.union(self.base_characteristics(&self.objects[*id]).colors);
                }
                base.colors = Some(colors);
                base
            }
            // Sharing a color or having the mana value of any of them (X is
            // 0 in exile, CR 202.3e): one alternative each.
            SameWhat::ColorOrManaValue => {
                let mut colors = crate::mana::ColorSet::default();
                let mut out: Option<crate::card::ObjFilter> = None;
                for id in &exiled {
                    let o = &self.objects[*id];
                    colors = colors.union(self.base_characteristics(o).colors);
                    let mut g = base.clone();
                    g.mana_value = Some((
                        crate::card::Cmp::Exactly,
                        u8::try_from(self.mana_value(o)).unwrap_or(u8::MAX),
                    ));
                    g.or = out.take().map(Box::new);
                    out = Some(g);
                }
                let Some(by_value) = out else {
                    return nothing(base);
                };
                base.colors = Some(colors);
                base.or = Some(Box::new(by_value));
                base
            }
            _ => nothing(base),
        }
    }

    /// Characteristics of an object that may have left the game, falling
    /// back to last-known information.
    /// `f` with its `same` relation ("named ~", "that shares a color with
    /// it") filled in from `of` as it is now, or as it last existed (CR
    /// 608.2h). A face-down object has no name (CR 708.2).
    pub fn with_same_of(
        &self,
        f: &crate::card::ObjFilter,
        of: Option<ObjId>,
    ) -> crate::card::ObjFilter {
        if let Some(
            same @ crate::card::Same {
                of: crate::card::SameOf::Exiled(_),
                ..
            },
        ) = f.same
        {
            return self.with_same_exiled(f, same.what, of);
        }
        // "until you reveal a nonlegendary creature card with lesser mana
        // value" (than the sacrificed creature, Kethek; "with greater mana
        // value" than the exiled target, Lukka): the object's mana value
        // as it is or last existed (CR 608.2h); no object, nothing.
        if let Some(
            same @ crate::card::Same {
                what:
                    crate::card::SameWhat::LesserManaValue | crate::card::SameWhat::GreaterManaValue,
                ..
            },
        ) = f.same
        {
            let mut g = f.clone();
            g.same = None;
            let mv = of.and_then(|id| self.mana_value_or_lki(id));
            let bound = match (same.what, mv) {
                (crate::card::SameWhat::LesserManaValue, Some(v)) if v > 0 => Some((
                    crate::card::Cmp::AtMost,
                    u8::try_from(v - 1).unwrap_or(u8::MAX),
                )),
                (crate::card::SameWhat::GreaterManaValue, Some(v)) => Some((
                    crate::card::Cmp::AtLeast,
                    u8::try_from(v.saturating_add(1)).unwrap_or(u8::MAX),
                )),
                _ => None,
            };
            match bound {
                Some(b) => g.mana_value = Some(b),
                None => g.named = Some((crate::card::NameId::NONE, true)),
            }
            return g;
        }
        let c = of.and_then(|id| self.characteristics_or_lki(id));
        // "with equal or lesser mana value" (Puca's Mischief): the other
        // object's, as it is or last existed; no object, nothing.
        if f.same
            .is_some_and(|s| s.what == crate::card::SameWhat::ManaValueAtMost)
        {
            let mut g = f.clone();
            g.same = None;
            match of.and_then(|id| self.mana_value_or_lki(id)) {
                Some(v) => {
                    g.mana_value =
                        Some((crate::card::Cmp::AtMost, u8::try_from(v).unwrap_or(u8::MAX)));
                }
                None => g.named = Some((crate::card::NameId::NONE, true)),
            }
            return g;
        }
        // "with the same total power and toughness": the sum, exactly; no
        // object, nothing matches.
        if f.same
            .is_some_and(|s| s.what == crate::card::SameWhat::TotalPowerToughness)
        {
            let mut g = f.clone();
            g.same = None;
            match c {
                Some(c) => {
                    g.status.pt_total = Some((
                        crate::card::Cmp::Exactly,
                        c.power.saturating_add(c.toughness),
                    ));
                }
                None => g.named = Some((crate::card::NameId::NONE, true)),
            }
            return g;
        }
        let name = c.as_ref().and_then(|c| self.name_key(c));
        let power = c.as_ref().map(|c| c.power);
        let types = c.as_ref().map(|c| c.types).unwrap_or_default();
        let share = f
            .same
            // A relation to a target is judged with the targets
            // (`that_player_ok`, `Recipient::AttachedAndSharing`).
            .filter(|s| !matches!(s.of, crate::card::SameOf::Target(_)))
            .and_then(|s| creature_share_negate(s.what))
            .map(|neg| Box::new(crate::card::CreatureShare::of(c.as_ref(), neg)));
        let mut g = f.with_same(
            name,
            c.map(|c| c.colors).unwrap_or_default(),
            power,
            types,
            &self.pool,
        );
        if share.is_some() {
            g.creature_share = share;
        }
        g
    }

    /// `f` with a `SameOf::YouControl` relation filled in from the
    /// creatures `you` control (legendary ones with `legendary`), as they
    /// are now: a color or card type any of them has, a creature type any
    /// of them has ("that shares a creature type with a creature you
    /// control"). With none, nothing shares one.
    pub fn with_same_you_control(
        &self,
        f: &crate::card::ObjFilter,
        you: PlayerId,
        legendary: bool,
    ) -> crate::card::ObjFilter {
        // "that doesn't share a land type with a land you control"
        // (Hiveheart Shaman): the land types of the lands `you` control.
        if f.same
            .is_some_and(|s| s.what == crate::card::SameWhat::SharesNoLandType)
        {
            let mut share = crate::card::CreatureShare {
                negate: true,
                ..crate::card::CreatureShare::default()
            };
            for id in &self.battlefield {
                if self.objects.get(*id).is_some_and(|o| o.controller == you)
                    && let Some(c) = self.characteristics(*id)
                    && c.is_land()
                {
                    for s in &c.subtypes {
                        if s.is_land_type() && !share.types.contains(s) {
                            share.types.push(*s);
                        }
                    }
                }
            }
            let mut g = f.clone();
            g.same = None;
            g.creature_share = Some(Box::new(share));
            return g;
        }
        let mut cs: Vec<Characteristics> = self
            .battlefield
            .iter()
            .filter(|id| self.objects.get(**id).is_some_and(|o| o.controller == you))
            .filter_map(|id| self.characteristics(*id))
            .filter(|c| {
                c.is_creature()
                    && (!legendary || c.supertypes.contains(crate::card::Supertype::Legendary))
            })
            .collect();
        // "... or a creature card in your graveyard" (Volo, Guide to
        // Monsters): those cards as they are there.
        if f.same
            .is_some_and(|s| s.of == crate::card::SameOf::YouControlOrGraveyard)
        {
            cs.extend(
                self.player(you)
                    .graveyard
                    .iter()
                    .filter_map(|id| self.objects.get(*id))
                    .map(|o| self.base_characteristics(o))
                    .filter(Characteristics::is_creature),
            );
        }
        let mut colors = crate::mana::ColorSet::default();
        let mut types = crate::card::TypeSet::default();
        for c in &cs {
            colors = colors.union(c.colors);
            types = types.union(c.types);
        }
        let share = f
            .same
            // A relation to a target is judged with the targets
            // (`that_player_ok`, `Recipient::AttachedAndSharing`).
            .filter(|s| !matches!(s.of, crate::card::SameOf::Target(_)))
            .and_then(|s| creature_share_negate(s.what))
            .map(|neg| Box::new(crate::card::CreatureShare::of(cs.iter(), neg)));
        let mut g = f.with_same(None, colors, None, types, &self.pool);
        if share.is_some() {
            g.creature_share = share;
        }
        g
    }

    /// A filter with "named ~" filled in from the source ("target
    /// permanent not named ~"); other filters as they are.
    /// "with mana value X" is filled in from `x`, or else the X chosen for
    /// the source spell (CR 107.3), if known.
    pub(crate) fn source_filter<'f>(
        &self,
        f: &'f crate::card::ObjFilter,
        source: Option<ObjId>,
        x: Option<u32>,
    ) -> std::borrow::Cow<'f, crate::card::ObjFilter> {
        let announced_x = x;
        // "artifact and/or non-Aura enchantment cards each with mana value X
        // or less" (Dance of the Manse): in each alternative.
        let asks_x =
            std::iter::successors(Some(f), |g| g.or.as_deref()).any(|g| g.status.mana_value_x);
        let x = if asks_x {
            x.or_else(|| source.and_then(|s| self.x_chosen(s)))
        } else {
            None
        };
        let mut out = match f.same {
            // A relation to another target ("two target permanents that
            // share a card type") is judged with the targets
            // (`that_player_ok`).
            // A relation to the triggering object is judged with the
            // stack object (`trigger_rel_ok`).
            Some(
                crate::card::Same {
                    of: crate::card::SameOf::Triggering,
                    ..
                }
                | crate::card::Same {
                    of: crate::card::SameOf::Target(_),
                    what:
                        crate::card::SameWhat::SharesType
                        | crate::card::SameWhat::SharesPermanentType
                        | crate::card::SameWhat::SharesCreatureType
                        | crate::card::SameWhat::SharesNoCreatureType
                        | crate::card::SameWhat::DifferentController
                        | crate::card::SameWhat::SameController
                        | crate::card::SameWhat::PowerAtMost
                        | crate::card::SameWhat::ManaValueAtMost,
                },
            ) => {
                let mut g = f.clone();
                g.same = None;
                std::borrow::Cow::Owned(g)
            }
            Some(_) => std::borrow::Cow::Owned(self.with_same_of(f, source)),
            None => std::borrow::Cow::Borrowed(f),
        };
        if asks_x && let Some(x) = x {
            let mut side = Some(out.to_mut());
            while let Some(g) = side {
                if g.status.mana_value_x {
                    g.status.mana_value_x = false;
                    g.mana_value = g.mana_value.map(|(cmp, n)| {
                        (cmp, u8::try_from(x).unwrap_or(u8::MAX).saturating_add(n))
                    });
                }
                side = g.or.as_deref_mut();
            }
        }
        if f.status.spent_colors
            && let Some(s) = source
        {
            Self::fill_spent_colors(out.to_mut(), self.spent_on(s).colors());
        }
        // "target card of the chosen type" (Dawn-Blessed Pennant): the
        // source's choice as it entered, as it last existed once it has
        // been sacrificed to pay the cost (CR 608.2h).
        if f.chosen
            && let Some(s) = source
        {
            let chosen = self.source_choice(s);
            if chosen == crate::state::Chosen::None
                && self
                    .objects
                    .get(s)
                    .is_some_and(|o| self.pool.get(o.def).type_on_cast)
            {
                out.to_mut().chosen = false;
            } else {
                let g = out.to_mut().with_chosen(chosen, &self.pool);
                *out.to_mut() = g;
            }
        }
        // "target creature with power less than or equal to the number of
        // creatures you control": counted for the source's controller.
        // "... in its controller's graveyard" is counted for each object
        // judged (`its_controller_bound_ok`).
        if let Some(b) = f.status.bound
            && !b.its_controller
            && let Some(s) = source
        {
            let controller = self
                .objects
                .get(s)
                .map(|o| o.controller)
                .or_else(|| self.lki.get(&s).map(|l| l.object.controller));
            // `with power X or less`: X of the source spell (CR 107.3).
            let x = (b.n == crate::card::Num::X)
                .then(|| announced_x.or_else(|| self.x_chosen(s)))
                .flatten();
            if let Some(x) = x {
                Self::fill_bound(out.to_mut(), x);
            } else if b.n != crate::card::Num::X
                && !self.count_reads_trigger(b, s)
                && let Some(controller) = controller
            {
                let v = self.eval_bound(b, s, controller, None, 0);
                Self::fill_bound(out.to_mut(), v);
            }
        }
        if f.asks_defending() {
            let g = out.with_defending(self.defending_player(None, source));
            out = std::borrow::Cow::Owned(g);
        }
        out
    }

    /// A target's bound counted for its own controller
    /// (`StatBound::its_controller`): "target spell with mana value less
    /// than or equal to the number of cards in its controller's
    /// graveyard" (Drown in the Loch). The count is the source's, read
    /// as if that player were its controller; a spell's mana value
    /// includes its X (CR 202.3e). Without such a bound, or without a
    /// source, it holds.
    pub(crate) fn its_controller_bound_ok(
        &self,
        f: &crate::card::ObjFilter,
        id: ObjId,
        source: Option<ObjId>,
    ) -> bool {
        let Some(b) = f.status.bound.filter(|b| b.its_controller) else {
            return true;
        };
        let (Some(source), Some(controller)) = (source, self.objects.get(id).map(|o| o.controller))
        else {
            return true;
        };
        let bound = self.eval_bound(b, source, controller, None, 0) - i64::from(b.strict);
        let have = match b.stat {
            crate::card::Stat::ManaValue => Some(i64::from(self.spell_mana_value(id))),
            crate::card::Stat::Power => self.characteristics(id).map(|c| i64::from(c.power)),
            crate::card::Stat::Toughness => {
                self.characteristics(id).map(|c| i64::from(c.toughness))
            }
        };
        have.is_some_and(|h| b.cmp.holds(h, bound))
    }

    /// The definition whose counts `b` indexes, for a target of an ability
    /// of `source`: `source`'s own, or for a bound in an ability it was
    /// granted (`StatBound::granted`) the granting card's, looked for among
    /// the abilities it has or last had.
    pub(crate) fn bound_def(
        &self,
        b: crate::card::StatBound,
        source: ObjId,
    ) -> Option<crate::card::CardRef> {
        let own = self
            .objects
            .get(source)
            .or_else(|| self.lki.get(&source).map(|l| &l.object))
            .map(|o| o.def);
        if !b.granted {
            return own;
        }
        let names_it = |t: &crate::card::TargetSpec| {
            self.pool
                .spec_filter(*t)
                .is_some_and(|f| f.status.bound == Some(b))
        };
        self.characteristics_or_lki(source)
            .and_then(|c| {
                c.abilities.iter().find_map(|a| {
                    let targets = match self.pool.ability(*a) {
                        crate::card::AbilityDef::Activated(a) => &a.targets,
                        crate::card::AbilityDef::Triggered(t) => &t.targets,
                        _ => return None,
                    };
                    self.pool
                        .counts_owner(*a)
                        .filter(|_| targets.iter().any(names_it))
                })
            })
            .or(own)
    }

    /// Whether the count of `b` in a target of `source`'s ability reads the
    /// object that triggered it ("that spell's mana value"): judged against
    /// it in `trigger_rel_ok`, not as a target is first listed.
    pub(crate) fn count_reads_trigger(&self, b: crate::card::StatBound, source: ObjId) -> bool {
        use crate::card::CountExpr;
        if b.as_it_left {
            return true;
        }
        let crate::card::Num::Count(i) = b.n else {
            return false;
        };
        let Some(def) = self.bound_def(b, source) else {
            return false;
        };
        matches!(
            self.pool.get(def).counts.get(usize::from(i)),
            Some(
                CountExpr::TriggerStat(_)
                    | CountExpr::ThatSpellX
                    | CountExpr::ThatSpellSpent
                    | CountExpr::ThatSpellKicks
                    | CountExpr::ThatSpellSpentColors
                    | CountExpr::ThatSpellSymbols(_)
                    | CountExpr::ThatSpellColors
                    | CountExpr::ThatSpellChosenColors
                    | CountExpr::TriggerCounters(_)
                    | CountExpr::TriggerAmount
                    // Carried as the reflexive ability's amount.
                    | CountExpr::ThisWay(..)
                    // "the mana value of the discarded card" (Argentum
                    // Masticore), carried so too.
                    | CountExpr::MovedStat {
                        verb: crate::card::ThisWay::Discarded,
                        ..
                    }
                    // "the amassed Army's power" (Grishnákh, Brash
                    // Instigator): the reflexive ability's object.
                    | CountExpr::CreatedStat(_)
            )
        )
    }

    /// The count that bounds a target of a reflexive ability of `source`
    /// and is of what the resolution that made it trigger did ("with mana
    /// value X or less, where X is the number of creatures tapped this
    /// way").
    pub(crate) fn this_way_bound(
        &self,
        spec: crate::card::TargetSpec,
        source: ObjId,
    ) -> Option<crate::card::Num> {
        use crate::card::TargetSpec;
        let (TargetSpec::Filtered(f) | TargetSpec::GraveyardCard { filter: f, .. }) =
            self.pool.base_spec(spec)
        else {
            return None;
        };
        let b = self.pool.filter(f).status.bound?;
        self.count_is_this_way(b, source).then_some(b.n)
    }

    /// Whether the count of `b` in a target of `source`'s ability is of
    /// what a resolution did "this way" (`CountExpr::ThisWay`), or of the
    /// card it discarded.
    fn count_is_this_way(&self, b: crate::card::StatBound, source: ObjId) -> bool {
        let crate::card::Num::Count(i) = b.n else {
            return false;
        };
        self.bound_def(b, source).is_some_and(|d| {
            matches!(
                self.pool.get(d).counts.get(usize::from(i)),
                Some(
                    crate::card::CountExpr::ThisWay(..)
                        | crate::card::CountExpr::MovedStat {
                            verb: crate::card::ThisWay::Discarded,
                            ..
                        }
                )
            )
        })
    }

    /// Whether the count of `b` in a target of `source`'s ability is the
    /// triggering event's amount (`CountExpr::TriggerAmount`).
    pub(crate) fn count_reads_amount(&self, b: crate::card::StatBound, source: ObjId) -> bool {
        let crate::card::Num::Count(i) = b.n else {
            return false;
        };
        self.bound_def(b, source).is_some_and(|d| {
            matches!(
                self.pool.get(d).counts.get(usize::from(i)),
                Some(crate::card::CountExpr::TriggerAmount)
            )
        })
    }

    /// A characteristic compared with a count (`StatusQuals::bound`),
    /// filled in with the count's value `v`: the power, toughness, or mana
    /// value threshold. "Less than 0" matches no mana value.
    pub fn fill_bound(g: &mut crate::card::ObjFilter, v: impl Into<i64>) {
        use crate::card::{Cmp, Stat};
        let Some(b) = g.status.bound.take() else {
            return;
        };
        let v = b.threshold(v);
        match b.stat {
            Stat::Power | Stat::Toughness => {
                let n = i16::try_from(v).unwrap_or(i16::MAX);
                if b.stat == Stat::Power {
                    g.power = Some((b.cmp, n));
                } else {
                    g.toughness = Some((b.cmp, n));
                }
            }
            Stat::ManaValue if v < 0 => g.mana_value = Some((Cmp::Exactly, u8::MAX)),
            Stat::ManaValue => g.mana_value = Some((b.cmp, u8::try_from(v).unwrap_or(u8::MAX))),
        }
    }

    /// Converge in a filter (`StatusQuals::spent_colors`): its mana value
    /// and power thresholds become the number of colors spent.
    pub fn fill_spent_colors(g: &mut crate::card::ObjFilter, colors: u32) {
        g.status.spent_colors = false;
        g.mana_value = g
            .mana_value
            .map(|(cmp, _)| (cmp, u8::try_from(colors).unwrap_or(u8::MAX)));
        g.power = g
            .power
            .map(|(cmp, _)| (cmp, i16::try_from(colors).unwrap_or(i16::MAX)));
    }

    /// Whether `crew` was tapped for a crew or saddle cost of `vehicle`
    /// this turn.
    fn has_crewed(&self, vehicle: ObjId, crew: ObjId) -> bool {
        self.crewed
            .iter()
            .any(|w| w.vehicle == vehicle && w.crew == crew)
    }

    /// Whether `id` is in combat with `source` as `with` asks (CR
    /// 509.1g); a source no longer on the battlefield as it last was there
    /// (`CombatState::gone`, CR 113.7a). Nothing is outside combat.
    pub fn combat_with_ok(
        &self,
        with: Option<crate::card::CombatWith>,
        source: Option<ObjId>,
        id: ObjId,
    ) -> bool {
        use crate::card::CombatWith;
        let Some(with) = with else {
            return true;
        };
        let Some(source) = source else {
            return true;
        };
        if matches!(with, CombatWith::Crewed | CombatWith::Saddled) {
            return self.has_crewed(source, id);
        }
        if with == CombatWith::CrewedBy {
            return self.has_crewed(id, source);
        }
        let Some(cb) = self.combat.as_ref() else {
            return false;
        };
        // Once the source has left the battlefield, as it last existed
        // ("When this creature dies, destroy all creatures blocking or
        // blocked by it", Abu Ja'far; CR 113.7a, 608.2h).
        let gone = cb.gone.iter().find(|g| g.id == source);
        let blocking = || match gone {
            Some(g) => g.blockers.contains(&id),
            None => cb
                .attacker(source)
                .is_some_and(|a| a.blockers.contains(&id)),
        };
        let blocked_by = || match gone {
            Some(g) => g.blocked.contains(&id),
            None => cb
                .attacker(id)
                .is_some_and(|a| a.blockers.contains(&source)),
        };
        match with {
            CombatWith::Blocking => blocking(),
            CombatWith::BlockedBy => blocked_by(),
            CombatWith::BlockingOrBlockedBy => blocking() || blocked_by(),
            CombatWith::Crewed | CombatWith::Saddled | CombatWith::CrewedBy => false,
        }
    }

    /// `combat_with_ok` for `old`, a permanent that has just left the
    /// battlefield, as the two last were in combat (CR 603.10a), the source
    /// perhaps leaving with it: whichever left first noted both.
    pub fn combat_with_last(
        &self,
        with: Option<crate::card::CombatWith>,
        source: ObjId,
        old: ObjId,
    ) -> bool {
        use crate::card::CombatWith;
        let Some(with) = with else {
            return true;
        };
        if matches!(
            with,
            CombatWith::Crewed | CombatWith::Saddled | CombatWith::CrewedBy
        ) {
            return self.combat_with_ok(Some(with), Some(source), old);
        }
        let Some(cb) = self.combat.as_ref() else {
            return false;
        };
        // Whether `b` was blocking `a`.
        let blocked = |a: ObjId, b: ObjId| {
            cb.gone.iter().any(|g| {
                g.id == b && g.blocked.contains(&a) || g.id == a && g.blockers.contains(&b)
            })
        };
        match with {
            CombatWith::Blocking => blocked(source, old),
            CombatWith::BlockedBy => blocked(old, source),
            _ => blocked(source, old) || blocked(old, source),
        }
    }

    /// The attack requirement on `id` this turn (CR 508.1d), if any: what
    /// it must attack (`None`, anything). One aimed at something its
    /// controller can't attack doesn't apply (Gideon Jura's ruling: "may
    /// have it attack you, another one of your planeswalkers, or nothing
    /// at all").
    #[allow(clippy::option_option)] // "no requirement" differs from "attack anything"
    pub fn attack_demand(&self, id: ObjId) -> Option<Option<Target>> {
        let all = self.attack_demands_on(id);
        let aimed = all.iter().rev().find(|d| d.is_some());
        aimed.or(all.first()).copied()
    }

    /// Every such requirement on `id`: what each asks it to attack.
    pub fn attack_demands_on(&self, id: ObjId) -> SmallVec<[Option<Target>; 2]> {
        let mut out = SmallVec::new();
        if self.attack_demands.is_empty() && self.attack_rule_sources == 0 {
            return out;
        }
        let Some(controller) = self.objects.get(id).map(|o| o.controller) else {
            return out;
        };
        if controller != self.active_player {
            return out;
        }
        let defender = self.opponent(controller);
        // "All creatures attack enchanted creature's controller each
        // combat if able." (Public Enemy): the player, while it's the
        // defending player.
        if self.attack_rule_sources > 0
            && self.attack_requirement_on(
                crate::card::AttackRequirement::EnchantedController,
                defender,
            )
        {
            out.push(Some(Target::Player(defender)));
        }
        for d in &self.attack_demands {
            let now = match d.span {
                crate::card::DemandSpan::ThisTurn => d.created == self.turn_number,
                // `started` holds the combat's number in its turn.
                crate::card::DemandSpan::ThisCombat => {
                    d.created == self.turn_number
                        && d.started == Some(u32::from(self.combats_this_turn))
                }
                crate::card::DemandSpan::NextTurn => d.started == Some(self.turn_number),
                crate::card::DemandSpan::UntilYourNextTurn
                | crate::card::DemandSpan::UntilEndOfYourNextTurn => true,
                // Bound to the combat as it begins (`begin_combat`).
                crate::card::DemandSpan::NextCombat => {
                    d.started == Some(u32::from(self.combats_this_turn))
                }
            };
            let whose = match d.creature {
                Some(c) => c == id,
                None => match d.group {
                    DemandGroup::Theirs => d.player == controller,
                    DemandGroup::TheirNonWalls => {
                        d.player == controller
                            && !self.pool.subtype_lookup("Wall").is_some_and(|w| {
                                self.characteristics(id).is_some_and(|c| c.has_subtype(w))
                            })
                    }
                    DemandGroup::Everyones => true,
                },
            };
            if !now || !whose {
                continue;
            }
            if d.a_player {
                out.push(Some(Target::Player(defender)));
                continue;
            }
            let aim_ok = match d.aim {
                None => true,
                Some(Target::Player(p)) => p == defender,
                Some(Target::Object(pw)) => self.objects.get(pw).is_some_and(|o| {
                    o.zone == Zone::Battlefield
                        && o.controller == defender
                        && self
                            .characteristics(pw)
                            .is_some_and(|c| c.is_planeswalker())
                }),
            };
            if aim_ok {
                out.push(d.aim);
            }
        }
        out
    }

    /// Who makes `p`'s declaration of attackers (`attackers`) or blockers
    /// now: the latest "You choose which creatures attack/block this turn"
    /// (Master Warcraft) in force, or `p`.
    pub fn combat_decider(&self, p: PlayerId, attackers: bool) -> PlayerId {
        self.combat_choosers
            .iter()
            .rev()
            .find(|c| {
                c.attackers == attackers
                    && c.combat.is_none_or(|n| n == self.combats_this_turn)
                    && (attackers || !c.must_block || self.opponent(c.chooser) == p)
            })
            .map_or(p, |c| c.chooser)
    }

    /// Whether a permanent on the battlefield has the attack requirement
    /// `req` aimed at `defender`: an Aura's whose enchanted creature
    /// `defender` controls (`EnchantedController`), or one `defender`
    /// controls (`AtLeastOneYou`).
    pub fn attack_requirement_on(
        &self,
        req: crate::card::AttackRequirement,
        defender: PlayerId,
    ) -> bool {
        use crate::card::AttackRequirement;
        self.battlefield.iter().any(|src| {
            let o = &self.objects[*src];
            let aimed = match req {
                AttackRequirement::EnchantedController => o
                    .attached_to
                    .and_then(|h| self.objects.get(h))
                    .is_some_and(|h| h.zone == Zone::Battlefield && h.controller == defender),
                AttackRequirement::AtLeastOneYou
                | AttackRequirement::AtLeastOne
                | AttackRequirement::OpponentsAllAttack => o.controller == defender,
                AttackRequirement::ThisAlsoAttacks | AttackRequirement::YoursAttackWithThis => {
                    o.controller == self.active_player
                }
            };
            aimed
                && self.characteristics(*src).is_some_and(|c| {
                    c.abilities.iter().any(|a| {
                        matches!(self.pool.ability(*a),
                            crate::card::AbilityDef::AttackRequirement(r) if *r == req)
                    })
                })
        })
    }

    /// `ObjFilter::blocked_with` for `id`: a block of the kind or with
    /// `other` (a particular creature, `BlockOther::Of`, resolved by the
    /// caller; `None` there matches nothing). Declared blocks come from
    /// the turn's record (CR 509.1); `BlockWhen::Now` asks the combat as
    /// it is, so a creature put onto the battlefield blocking counts.
    pub fn blocked_with_ok(
        &self,
        bw: crate::card::BlockedWith,
        id: ObjId,
        other: Option<ObjId>,
    ) -> bool {
        use crate::card::{BlockOther, BlockWhen, CombatWith};
        let kind_ok = |c: &Characteristics| match bw.other {
            BlockOther::Kind {
                supertypes,
                types,
                subtype,
            } => {
                c.supertypes.contains_all(supertypes)
                    && c.types.contains_all(types)
                    && subtype.is_none_or(|s| c.has_subtype(s))
            }
            BlockOther::Of(_) => false,
        };
        let is_other = |x: ObjId, c: &Characteristics| match bw.other {
            BlockOther::Kind { .. } => kind_ok(c),
            BlockOther::Of(_) => other == Some(x),
        };
        let blocking = matches!(
            bw.side,
            CombatWith::Blocking | CombatWith::BlockingOrBlockedBy
        );
        let blocked = matches!(
            bw.side,
            CombatWith::BlockedBy | CombatWith::BlockingOrBlockedBy
        );
        if bw.when == BlockWhen::Now {
            let Some(cb) = self.combat.as_ref() else {
                return false;
            };
            let now = |x: ObjId| self.characteristics(x).is_some_and(|c| is_other(x, &c));
            return cb.attackers.iter().any(|a| {
                (blocking && a.blockers.contains(&id) && now(a.id))
                    || (blocked && a.id == id && a.blockers.iter().any(|b| now(*b)))
            });
        }
        self.blocks_this_turn.iter().any(|r| {
            (bw.when == BlockWhen::ThisTurn || r.combat == self.combats_this_turn)
                && ((blocking && r.blocker == id && is_other(r.attacker, &r.attacker_c))
                    || (blocked && r.attacker == id && is_other(r.blocker, &r.blocker_c)))
        })
    }

    /// X of a spell on the stack if it was chosen (CR 107.3, 601.2b).
    pub fn x_chosen(&self, spell: ObjId) -> Option<u32> {
        self.x_values
            .iter()
            .find(|(id, _)| *id == spell)
            .map(|(_, x)| *x)
    }

    /// The timestamp the effects of `id`'s static abilities have (CR
    /// 613.7d-g): the time it entered, or the time it last became attached,
    /// turned face up or face down, or transformed.
    #[inline]
    pub fn effect_timestamp(&self, id: ObjId) -> Timestamp {
        let own = self.objects[id].timestamp;
        if self.attached_at.is_empty() {
            return own;
        }
        self.attached_at
            .iter()
            .find(|(o, _)| *o == id)
            .map_or(own, |(_, t)| (*t).max(own))
    }

    /// The effects of `id`'s static abilities apply as of `t`
    /// (`effect_timestamp`).
    pub(crate) fn set_effect_timestamp(&mut self, id: ObjId, t: Timestamp) {
        match self.attached_at.iter_mut().find(|(o, _)| *o == id) {
            Some((_, at)) => *at = t,
            None => self.attached_at.push((id, t)),
        }
    }

    /// Whether an Aura or an Equipment was attached to a permanent as it
    /// left the battlefield (CR 603.10a; its last known information).
    pub fn was_enchanted_or_equipped(&self, id: ObjId) -> bool {
        self.lki
            .get(&id)
            .is_some_and(|l| l.attached.iter().any(|a| a.is_aura() || a.is_equipment()))
    }

    /// How many Auras `you` control are attached to the permanent `id`, or
    /// were as it left the battlefield ("each Aura you controlled that was
    /// attached to it", CR 603.10a, 608.2h).
    pub(crate) fn auras_on(&self, id: ObjId, you: PlayerId) -> usize {
        if let Some(l) = self.lki.get(&id)
            && l.object.zone == Zone::Battlefield
            && !self.objects.contains_key(id)
        {
            return l
                .attached
                .iter()
                .filter(|a| a.controller == you && a.is_aura())
                .count();
        }
        self.battlefield
            .iter()
            .filter(|a| {
                let o = &self.objects[**a];
                o.attached_to == Some(id)
                    && o.controller == you
                    && self
                        .characteristics(**a)
                        .is_some_and(|c| c.has_subtype(crate::card::Subtype::AURA))
            })
            .count()
    }

    /// What is attached to the permanent `id`, about to leave the
    /// battlefield (`LastKnown::attached`): of several permanents leaving
    /// at once, those that have been moved already too, each as it was
    /// before any left (CR 603.10a).
    pub(crate) fn attached_as_it_leaves(&self, id: ObjId) -> Vec<AttachedWas> {
        let before = |x: ObjId| self.lookback.iter().flatten().find(|l| l.id == x);
        let mut out: Vec<AttachedWas> = self
            .battlefield
            .iter()
            .filter(|x| self.objects[**x].attached_to == Some(id))
            .filter_map(|x| {
                Some(AttachedWas {
                    id: *x,
                    controller: self.objects[*x].controller,
                    characteristics: before(*x)
                        .map(|l| l.characteristics)
                        .or_else(|| self.characteristics(*x))?,
                })
            })
            .collect();
        out.extend(
            self.lookback
                .iter()
                .flatten()
                .filter(|l| {
                    !self.objects.contains_key(l.id)
                        && self
                            .lki
                            .get(&l.id)
                            .is_some_and(|k| k.object.attached_to == Some(id))
                })
                .map(|l| AttachedWas {
                    id: l.id,
                    controller: l.controller,
                    characteristics: l.characteristics,
                }),
        );
        out
    }

    pub fn characteristics_or_lki(&self, id: ObjId) -> Option<Characteristics> {
        // A phased-out permanent is treated as though it doesn't exist (CR
        // 702.26d): as it last existed on the battlefield.
        if self
            .objects
            .get(id)
            .is_some_and(|o| o.zone == Zone::PhasedOut)
            && let Some(l) = self.lki.get(&id)
        {
            return Some(l.characteristics);
        }
        self.characteristics(id)
            .or_else(|| self.lki.get(&id).map(|l| l.characteristics))
    }

    /// A targeting source's characteristics: `characteristics_or_lki`, or
    /// the face a card is being judged as cast as (`casting_face`).
    pub(crate) fn source_characteristics(&self, id: ObjId) -> Option<Characteristics> {
        match self.casting_face.get() {
            Some((card, face)) if card == id => Some(self.printed_elsewhere(face)),
            _ => self.characteristics_or_lki(id),
        }
    }

    /// The mana value `source_characteristics` goes with (CR 202.3), X on
    /// the stack as chosen.
    pub(crate) fn source_mana_value(&self, id: ObjId) -> u32 {
        match self.casting_face.get() {
            Some((card, face)) if card == id => {
                let def = self.pool.get(face);
                self.pool.mana_value_cost(def).mana_value() + self.stack_x_mana(id)
            }
            _ => self.mana_value_or_lki(id).unwrap_or(0),
        }
    }

    /// `f` run with `card` judged as cast as `face` (`casting_face`).
    pub(crate) fn as_face<R>(&self, card: ObjId, face: CardRef, f: impl FnOnce() -> R) -> R {
        let old = self.casting_face.replace(Some((card, face)));
        let r = f();
        self.casting_face.set(old);
        r
    }

    /// `f` run with `source` judged as a spell (`judged_spell`).
    pub(crate) fn as_spell<R>(&self, source: Option<ObjId>, f: impl FnOnce() -> R) -> R {
        let old = self.judged_spell.replace(source);
        let r = f();
        self.judged_spell.set(old);
        r
    }

    /// Whether the source of a target is a spell, its own source, and not
    /// an ability's permanent or card (CR 109.5, 113.7): one on the stack,
    /// or a card judged for a cast of it.
    fn source_is_spell(&self, source: Option<ObjId>) -> bool {
        source.is_some_and(|s| {
            self.judged_spell.get() == Some(s)
                || self
                    .objects
                    .get(s)
                    .is_some_and(|o| o.zone == Zone::Stack && o.ability.is_none())
        })
    }

    pub fn is_creature_on_battlefield(&self, id: ObjId) -> bool {
        self.objects
            .get(id)
            .is_some_and(|o| o.zone == Zone::Battlefield)
            && self.characteristics(id).is_some_and(|c| c.is_creature())
    }

    pub fn permanents_of(&self, p: PlayerId) -> impl Iterator<Item = ObjId> + '_ {
        self.battlefield
            .iter()
            .copied()
            .filter(move |id| self.objects[*id].controller == p)
    }

    /// Whether `id` is paired with a creature that has soulbond (CR
    /// 702.95b; Flowering Lumberknot).
    pub fn paired_with_soulbond(&self, id: ObjId) -> bool {
        self.partner(id)
            .and_then(|p| self.characteristics(p))
            .is_some_and(|c| {
                c.abilities.iter().any(|a| {
                    matches!(self.pool.ability(*a), crate::card::AbilityDef::Triggered(t)
                        if t.effects.iter().any(|e| matches!(e, crate::card::Effect::Soulbond { .. })))
                })
            })
    }

    /// The creature `id` is paired with (CR 702.95b).
    pub fn partner(&self, id: ObjId) -> Option<ObjId> {
        self.pairs.iter().find_map(|&(a, b, _)| {
            if a == id {
                Some(b)
            } else if b == id {
                Some(a)
            } else {
                None
            }
        })
    }

    pub fn creatures_of(&self, p: PlayerId) -> impl Iterator<Item = ObjId> + '_ {
        self.permanents_of(p)
            .filter(move |id| self.is_creature_on_battlefield(*id))
    }

    /// Whether `target` is a legal target for `spec` chosen by `caster` (CR
    /// 115.5, 702.11 hexproof), for a spell or an ability of `source`.
    pub fn is_legal_target(
        &self,
        caster: PlayerId,
        spec: crate::card::TargetSpec,
        target: Target,
    ) -> bool {
        self.is_legal_target_for(caster, spec, target, None)
    }

    /// `is_legal_target` for an ability of `source` ("another target
    /// creature" excludes it).
    pub fn is_legal_target_for(
        &self,
        caster: PlayerId,
        spec: crate::card::TargetSpec,
        target: Target,
        source: Option<ObjId>,
    ) -> bool {
        self.is_legal_target_x(caster, spec, target, source, None)
    }

    /// A target's relation to the object that triggered its ability
    /// (`SameOf::Triggering`): "with lesser mana value" (than it, as it is
    /// or last existed), "other than that creature". Without a triggering
    /// object, or for another spec, it holds.
    pub fn trigger_rel_ok(
        &self,
        spec: crate::card::TargetSpec,
        t: Target,
        trigger_obj: Option<ObjId>,
        source: Option<ObjId>,
        trigger_amount: u32,
    ) -> bool {
        use crate::card::TargetSpec;
        let base = self.pool.base_spec(spec);
        // "any target other than that permanent" (Toralf, God of Fury).
        if base == TargetSpec::AnyNotTriggering {
            return trigger_obj.is_none_or(|o| t != Target::Object(o));
        }
        let (TargetSpec::Filtered(f) | TargetSpec::GraveyardCard { filter: f, .. }) = base else {
            return true;
        };
        // "with mana value less than or equal to that spell's mana value"
        // (Hammerhead Tyrant): a bound read from the triggering object,
        // left out of `source_filter`.
        // "with mana value X or less, where X is the amount of damage
        // this creature dealt to that player" (Venerable Warsinger): the
        // triggering event's amount, with or without a triggering object.
        if let Some(b) = self.pool.filter(f).status.bound
            && let (Some(s), Target::Object(id)) = (source, t)
            && self.count_reads_trigger(b, s)
            && (trigger_obj.is_some()
                || b.as_it_left
                || self.count_reads_amount(b, s)
                || self.count_is_this_way(b, s))
            && let Some(controller) = self
                .objects
                .get(s)
                .map(|o| o.controller)
                .or_else(|| self.lki.get(&s).map(|l| l.object.controller))
        {
            // What was done "this way" was counted as the reflexive ability
            // triggered (`reflexive_effect`), as was what the battlefield
            // held before the source left it (`count_as_it_left`).
            let v = b.threshold(if b.as_it_left || self.count_is_this_way(b, s) {
                i64::from(trigger_amount)
            } else {
                self.eval_bound(b, s, controller, trigger_obj, trigger_amount)
            });
            let have = match b.stat {
                crate::card::Stat::ManaValue => {
                    self.objects.get(id).map(|o| i64::from(self.mana_value(o)))
                }
                crate::card::Stat::Power => self.characteristics(id).map(|c| i64::from(c.power)),
                crate::card::Stat::Toughness => {
                    self.characteristics(id).map(|c| i64::from(c.toughness))
                }
            };
            if !have.is_some_and(|h| b.cmp.holds(h, v)) {
                return false;
            }
        }
        let Some(crate::card::Same {
            of: crate::card::SameOf::Triggering,
            what,
        }) = self.pool.filter(f).same
        else {
            return true;
        };
        let (Some(trig), Target::Object(id)) = (trigger_obj, t) else {
            return true;
        };
        // Neither the triggering object nor the card it became.
        let not_it = |id| id != trig && self.lki.get(&trig).and_then(|l| l.moved_to) != Some(id);
        match what {
            crate::card::SameWhat::NotIt => not_it(id),
            // "target permanent another player controls that shares a card
            // type with it" (Confusion in the Ranks), against the
            // triggering object as it is or last existed.
            crate::card::SameWhat::SharesTypeOtherController => {
                let controller = |x: ObjId| {
                    self.objects
                        .get(x)
                        .or_else(|| self.lki.get(&x).map(|l| &l.object))
                        .map(|o| o.controller)
                };
                let (Some(a), Some(b)) = (
                    self.characteristics_or_lki(id),
                    self.characteristics_or_lki(trig),
                ) else {
                    return false;
                };
                controller(id) != controller(trig) && a.types.intersects(b.types)
            }
            crate::card::SameWhat::OtherLesserManaValue if !not_it(id) => false,
            crate::card::SameWhat::LesserManaValue
            | crate::card::SameWhat::OtherLesserManaValue => {
                match (self.mana_value_or_lki(id), self.mana_value_or_lki(trig)) {
                    (Some(a), Some(b)) => a < b,
                    _ => false,
                }
            }
            // "with equal or lesser mana value than that spell" (Saruman
            // of Many Colors).
            crate::card::SameWhat::ManaValueAtMost => {
                match (self.mana_value_or_lki(id), self.mana_value_or_lki(trig)) {
                    (Some(a), Some(b)) => a <= b,
                    _ => false,
                }
            }
            // "target card with the same name as that spell" (CR 201.2),
            // the triggering object as it is or last existed.
            crate::card::SameWhat::Name => {
                let named = |x: ObjId| {
                    self.characteristics_or_lki(x)
                        .map(|c| c.def)
                        .filter(|d| !self.pool.is_nameless(*d))
                };
                named(id)
                    .zip(named(trig))
                    .is_some_and(|(a, b)| self.pool.defs_share_name(a, b))
            }
            _ => true,
        }
    }

    /// Whether target `t` for `spec` answers its filter's "that player"
    /// (`ObjFilter::that_player`): controlled by (a card in a graveyard,
    /// owned by) the triggering player or an earlier target's controller,
    /// as it last existed if it has left. With that player unknown, or no
    /// such relation, it doesn't restrict.
    #[allow(clippy::too_many_lines)] // one check per relation
    pub fn that_player_ok(
        &self,
        spec: crate::card::TargetSpec,
        t: Target,
        trigger_player: Option<PlayerId>,
        targets: &[Target],
    ) -> bool {
        use crate::card::{TargetSpec, ThatPlayer};
        let (TargetSpec::Filtered(f) | TargetSpec::GraveyardCard { filter: f, .. }) =
            self.pool.base_spec(spec)
        else {
            return true;
        };
        let filter = self.pool.filter(f);
        // "Exile up to one target Equipment attached to that creature"
        // (Fiery Annihilation): attached to the earlier target, as the
        // targets are chosen and as the spell resolves (CR 608.2b).
        if let Some(crate::card::AttachedTo::Target(n)) = filter.attached_to
            && let Some(Target::Object(host)) = targets.get(usize::from(n))
            && !matches!(t, Target::Object(id)
                if self.objects.get(id).is_some_and(|o| o.attached_to == Some(*host)))
        {
            return false;
        }
        // "two target creature cards that share a creature type": against
        // the earlier target, as it is or last existed.
        // "two target creatures that share no creature types" (Rivals'
        // Duel): likewise, the other way.
        if let Some(crate::card::Same {
            of: crate::card::SameOf::Target(n),
            what:
                what @ (crate::card::SameWhat::SharesCreatureType
                | crate::card::SameWhat::SharesNoCreatureType),
        }) = filter.same
            && let Some(Target::Object(other)) = targets.get(usize::from(n))
            && let Target::Object(id) = t
            && *other != id
        {
            let (Some(a), Some(b)) = (
                self.characteristics_or_lki(id),
                self.characteristics_or_lki(*other),
            ) else {
                return false;
            };
            if a.shares_creature_type(&b) != (what == crate::card::SameWhat::SharesCreatureType) {
                return false;
            }
        }
        // "two target creatures controlled by different players" (or "by
        // the same player"): against each other target, as it is or last
        // existed (both targets are illegal once one player controls both,
        // or once they have different controllers).
        if let Some(crate::card::Same {
            what:
                what @ (crate::card::SameWhat::DifferentController
                | crate::card::SameWhat::SameController),
            ..
        }) = filter.same
            && let Target::Object(id) = t
        {
            let same = what == crate::card::SameWhat::SameController;
            let controller = |id: &ObjId| {
                self.objects
                    .get(*id)
                    .filter(|o| o.zone == Zone::Battlefield)
                    .map(|o| o.controller)
                    .or_else(|| self.lki.get(id).map(|l| l.object.controller))
            };
            let mine = controller(&id);
            // "two target creatures controlled by the same player": each
            // other target's controller is this one's.
            if targets.iter().any(|o| match o {
                Target::Object(other) if *other != id => {
                    mine.is_some() && (controller(other) == mine) != same
                }
                _ => false,
            }) {
                return false;
            }
        }
        // "target nonland permanent an opponent controls with equal or
        // lesser mana value" (Puca's Mischief): against the earlier
        // target, as it is or last existed.
        if let Some(crate::card::Same {
            of: crate::card::SameOf::Target(n),
            what: crate::card::SameWhat::ManaValueAtMost,
        }) = filter.same
            && let Some(Target::Object(other)) = targets.get(usize::from(n))
            && let Target::Object(id) = t
            && *other != id
        {
            let mv = |id: ObjId| {
                self.objects
                    .get(id)
                    .or_else(|| self.lki.get(&id).map(|l| &l.object))
                    .map(|o| self.mana_value(o))
            };
            match (mv(id), mv(*other)) {
                (Some(a), Some(b)) if a <= b => {}
                _ => return false,
            }
        }
        // "two target permanents that share a card type": against the
        // earlier target, as it is or last existed.
        if let Some(
            same @ crate::card::Same {
                of: crate::card::SameOf::Target(n),
                what:
                    crate::card::SameWhat::SharesType
                    | crate::card::SameWhat::SharesPermanentType
                    // "target creature with power less than or equal to
                    // that creature's power" (Spawnbroker).
                    | crate::card::SameWhat::PowerAtMost,
            },
        ) = filter.same
            && let Some(Target::Object(other)) = targets.get(usize::from(n))
            && let Target::Object(id) = t
            && *other != id
        {
            let g = self.with_same_of(
                &crate::card::ObjFilter {
                    same: Some(same),
                    ..crate::card::ObjFilter::default()
                },
                Some(*other),
            );
            if !self
                .characteristics_or_lki(id)
                .is_some_and(|c| g.matches_characteristics(&c))
            {
                return false;
            }
        }
        let Some(rel) = filter.that_player else {
            return true;
        };
        let player = match rel {
            ThatPlayer::Triggering | ThatPlayer::TriggeringOrProtects => trigger_player,
            ThatPlayer::ControllerOf(n) => match targets.get(usize::from(n)) {
                Some(Target::Object(id)) => self
                    .objects
                    .get(*id)
                    .map(|o| o.controller)
                    .or_else(|| self.lki.get(id).map(|l| l.object.controller)),
                _ => None,
            },
            ThatPlayer::Target(n) => match targets.get(usize::from(n)) {
                Some(Target::Player(p)) => Some(*p),
                _ => None,
            },
            // "up to one target creature that player or that planeswalker's
            // controller controls" (Soul of Shandalar): the target player,
            // or the target planeswalker's controller.
            ThatPlayer::TargetOrController { n, .. } => match targets.get(usize::from(n)) {
                Some(Target::Player(p)) => Some(*p),
                Some(Target::Object(id)) => self
                    .objects
                    .get(*id)
                    .map(|o| o.controller)
                    .or_else(|| self.lki.get(id).map(|l| l.object.controller)),
                _ => None,
            },
            ThatPlayer::Acting | ThatPlayer::Targets | ThatPlayer::Chosen => None,
        };
        let Some(player) = player else {
            return true;
        };
        let protects = rel == ThatPlayer::TriggeringOrProtects;
        match t {
            Target::Object(id) => self.objects.get(id).is_some_and(|o| {
                if o.zone == Zone::Battlefield {
                    if protects && self.characteristics(id).is_some_and(|c| c.is_battle()) {
                        return self.protector(id) == Some(player);
                    }
                    o.controller == player
                } else {
                    o.owner == player
                }
            }),
            Target::Player(_) => false,
        }
    }

    /// `is_legal_target_for` with X taken as `x` ("with mana value X"
    /// while X is being chosen) rather than the spell's chosen X.
    pub fn is_legal_target_x(
        &self,
        caster: PlayerId,
        spec: crate::card::TargetSpec,
        target: Target,
        source: Option<ObjId>,
        x: Option<u32>,
    ) -> bool {
        self.spec_matches(caster, spec, target, source, x, true)
    }

    /// "Destroy target Equipment attached to it" (Shackles of Treachery):
    /// attached to `source`, or to what `source` is attached to, as the
    /// target is chosen and as the ability resolves (CR 608.2b). Another
    /// host is judged elsewhere (`that_player_ok`).
    fn attached_to_source_ok(
        &self,
        to: Option<crate::card::AttachedTo>,
        o: &GameObject,
        source: Option<ObjId>,
    ) -> bool {
        use crate::card::AttachedTo;
        let host = match (to, source) {
            (Some(AttachedTo::Source), Some(s)) => Some(s),
            (Some(AttachedTo::SourceHost), Some(s)) => self.attached_or_was(s),
            _ => return true,
        };
        host.is_some() && o.attached_to == host
    }

    /// "Target Aura attached to a creature you control" (Miracle Worker):
    /// `f` with the host's controller judged. "You" is `you`, whoever
    /// controls the Aura `id`; `status_ok` knows no player and takes the
    /// Aura's own controller.
    fn your_host_judged<'a>(
        &self,
        f: std::borrow::Cow<'a, crate::card::ObjFilter>,
        id: ObjId,
        you: PlayerId,
    ) -> std::borrow::Cow<'a, crate::card::ObjFilter> {
        use crate::card::OnHost;
        let yours = |on: Option<OnHost>| {
            matches!(
                on,
                Some(OnHost::CreatureYouControl | OnHost::PermanentYouControl)
            )
        };
        if !yours(f.status.on) && f.or.is_none() {
            return f;
        }
        let host = self.objects.get(id).and_then(|o| o.attached_to);
        if host
            .and_then(|h| self.objects.get(h))
            .is_none_or(|h| h.controller != you)
        {
            // On another player's permanent: an Aura of that player's
            // would pass, so its side asks for a host it can't have.
            let mut f = f.into_owned();
            let mut side = Some(&mut f);
            while let Some(s) = side {
                if yours(s.status.on) {
                    s.status.on = Some(OnHost::Nothing);
                }
                side = s.or.as_deref_mut();
            }
            return std::borrow::Cow::Owned(f);
        }
        let mut f = f.into_owned();
        let mut side = Some(&mut f);
        while let Some(s) = side {
            s.status.on = match s.status.on {
                Some(OnHost::CreatureYouControl) => Some(OnHost::Creature),
                Some(OnHost::PermanentYouControl) => Some(OnHost::Permanent),
                on => on,
            };
            side = s.or.as_deref_mut();
        }
        std::borrow::Cow::Owned(f)
    }

    /// Whether `target` answers `spec`'s description; `targeting`: also
    /// that it can be targeted (hexproof, shroud, protection, CR 115.5).
    /// Without, the objects "each" means for an overloaded spell (CR
    /// 702.96a).
    #[allow(clippy::too_many_lines)]
    pub fn spec_matches(
        &self,
        caster: PlayerId,
        spec: crate::card::TargetSpec,
        target: Target,
        source: Option<ObjId>,
        x: Option<u32>,
        targeting: bool,
    ) -> bool {
        use crate::card::TargetSpec;
        if let TargetSpec::UpTo(_) | TargetSpec::Random(_) | TargetSpec::Many(_) = spec {
            return self.spec_matches(
                caster,
                self.pool.base_spec(spec),
                target,
                source,
                x,
                targeting,
            );
        }
        match target {
            Target::Player(p) => {
                p.index() < self.num_players()
                    && self.player(p).lost.is_none()
                    && match spec {
                        TargetSpec::Any
                        | TargetSpec::AnyOther
                        | TargetSpec::AnyOtherTarget
                        | TargetSpec::AnyOtherHost
                        | TargetSpec::AnyNotTriggering
                        | TargetSpec::AnyOpponentChooses
                        | TargetSpec::AnyTheirChoice
                        | TargetSpec::Player
                        | TargetSpec::OtherPlayer
                        | TargetSpec::PlayerOrPlaneswalker
                        | TargetSpec::PlayerOrBattle
                        | TargetSpec::CreatureOrPlayer
                        | TargetSpec::PlayerPlaneswalkerOrSliver
                        | TargetSpec::PermanentOrPlayer => true,
                        TargetSpec::AnyDamaged => {
                            self.tallied(crate::card::TurnEvent::Damaged, p) > 0
                        }
                        TargetSpec::PlayerLostLife => {
                            self.tallied(crate::card::TurnEvent::LifeLost, p) > 0
                        }
                        TargetSpec::PlayerNotEnchanted => {
                            source.is_none_or(|s| self.attached_player_of(s) != Some(p))
                        }
                        TargetSpec::PlayerDamagedBySource => {
                            source.is_some_and(|s| self.damaged_players_this_turn.contains(&(s, p)))
                        }
                        TargetSpec::PlayerCombatDamagedBySource => source.is_some_and(|s| {
                            self.combat_damaged_players_this_turn.contains(&(s, p))
                        }),
                        TargetSpec::Opponent
                        | TargetSpec::OpponentOrPlaneswalker
                        | TargetSpec::ArtifactCreaturePlaneswalkerOrOpponent
                        | TargetSpec::OpponentOrTheirs
                        | TargetSpec::OpponentOrBattle
                        | TargetSpec::OtherPermanentOrOpponent
                        | TargetSpec::OtherBattleOrOpponent => p != caster,
                        _ => false,
                    }
                    && (!targeting || self.player_targetable(p, caster, source))
            }
            Target::Object(id) => {
                let Some(obj) = self.objects.get(id) else {
                    return false;
                };
                // "Cards in graveyards can't be the targets of spells or
                // abilities."
                if targeting
                    && obj.zone == Zone::Graveyard
                    && self.rule_in_force(crate::card::RuleKind::GraveyardUntargetable)
                {
                    return false;
                }
                // "Lands on the battlefield and land cards in graveyards
                // can't be the targets of spells or abilities your opponents
                // control." (Tomik, Distinguished Advokist).
                if targeting
                    && self.static_in_play(StaticKinds::LANDS_UNTARGETABLE)
                    && matches!(obj.zone, Zone::Graveyard | Zone::Battlefield)
                    && self.player_statics().any(|(who, k)| {
                        who != caster
                            && k == crate::card::PlayerStaticKind::LandsUntargetableByOpponents
                    })
                    && if obj.zone == Zone::Battlefield {
                        self.characteristics(id).is_some_and(|c| c.is_land())
                    } else {
                        self.card_types(obj).contains(crate::card::CardType::Land)
                    }
                {
                    return false;
                }
                // (A variant test, not the derived `==`: that is a call
                // for every object judged.)
                if matches!(spec, TargetSpec::CreatureCardInYourGraveyard) {
                    return obj.zone == Zone::Graveyard
                        && obj.owner == caster
                        && self
                            .card_types(obj)
                            .contains(crate::card::CardType::Creature);
                }
                if let TargetSpec::GraveyardCard { filter, who, .. } = spec {
                    let whose = match who {
                        crate::card::Who::Any => true,
                        crate::card::Who::You => obj.owner == caster,
                        crate::card::Who::Opponents => obj.owner != caster,
                    };
                    let c = self.zone_characteristics(id, obj);
                    // "another target card": the source's card after it
                    // moved to the graveyard is the source still.
                    let filter = self.pool.filter(filter);
                    // "from defending player's graveyard": that player's,
                    // judged below by the filled-in filter.
                    let whose = whose || filter.defending;
                    // "with mana value less than or equal to this
                    // creature's power": its power as it is, or as it last
                    // existed on the battlefield (a dies trigger), not the
                    // card's in the graveyard.
                    let filled;
                    let filter = if filter
                        .same
                        .is_some_and(|s| s.what == crate::card::SameWhat::ManaValueAtMostPower)
                    {
                        filled = self.with_same_of(filter, source);
                        &filled
                    } else {
                        filter
                    };
                    // "of the chosen type": the source permanent's choice,
                    // before the source moves on to the graveyard.
                    let filled_chosen;
                    let filter = if filter.chosen
                        && let Some(s) = source
                    {
                        let chosen = self.source_choice(s);
                        // "of the creature type of your choice" (Selective
                        // Snare), not chosen yet: a target of any type.
                        filled_chosen = if chosen == crate::state::Chosen::None
                            && self
                                .objects
                                .get(s)
                                .is_some_and(|o| self.pool.get(o.def).type_on_cast)
                        {
                            crate::card::ObjFilter {
                                chosen: false,
                                ..filter.clone()
                            }
                        } else {
                            filter.with_chosen(chosen, &self.pool)
                        };
                        &filled_chosen
                    } else {
                        filter
                    };
                    let was = source;
                    let source = source.map(|s| self.current_object(s).unwrap_or(s));
                    // "with mana value equal to the number of coin counters
                    // on this artifact" (Wishing Well): counted on the
                    // source as it last existed, not on its card (CR
                    // 608.2b).
                    let counted = if filter.status.bound.is_some()
                        && was.is_some_and(|s| self.lki.contains_key(&s))
                    {
                        was
                    } else {
                        source
                    };
                    let f = self.source_filter(filter, counted, x);
                    return obj.zone == Zone::Graveyard
                        && whose
                        && f.matches(id, obj.owner, &c, source, None)
                        && self.status_ok(&f, id);
                }
                // "target permanent or suspended card": the permanent as
                // a filtered target, the card if it's suspended.
                // "target creature on the battlefield or creature card in a
                // graveyard": the card as a graveyard target, else the
                // permanent.
                if let TargetSpec::PermanentOrGraveyard(f) = spec {
                    let as_spec = if obj.zone == Zone::Graveyard {
                        TargetSpec::GraveyardCard {
                            filter: f,
                            who: crate::card::Who::Any,
                            graveyards: false,
                        }
                    } else {
                        TargetSpec::Filtered(f)
                    };
                    return self.spec_matches(caster, as_spec, target, source, x, targeting);
                }
                // "target instant or sorcery card from your graveyard or
                // exiled card with flashback you own": as a graveyard or an
                // exile target, by where it is.
                if let TargetSpec::GraveyardOrExile { grave, exile } = spec {
                    let as_spec = match obj.zone {
                        Zone::Graveyard => TargetSpec::GraveyardCard {
                            filter: grave,
                            who: crate::card::Who::You,
                            graveyards: false,
                        },
                        Zone::Exile => TargetSpec::ExileCard {
                            filter: exile,
                            who: crate::card::Who::You,
                            linked: false,
                        },
                        _ => return false,
                    };
                    return self.spec_matches(caster, as_spec, target, source, x, targeting);
                }
                // "target spell, nonland permanent, or card in a graveyard":
                // the permanent is judged below.
                if matches!(spec, TargetSpec::SpellNonlandOrGraveyard) {
                    match obj.zone {
                        Zone::Stack => return obj.kind != ObjKind::Ability,
                        Zone::Graveyard => return true,
                        _ => {}
                    }
                }
                if let TargetSpec::PermanentOrSuspended(f) = spec {
                    if obj.zone == Zone::Exile {
                        // "or suspended card you own" beside "permanent you
                        // control" (Jhoira's Timebug).
                        let yours = self.pool.filter(f).who == Some(crate::card::Who::You);
                        return self.is_suspended(obj) && (!yours || obj.owner == caster);
                    }
                    return self.spec_matches(
                        caster,
                        TargetSpec::Filtered(f),
                        target,
                        source,
                        x,
                        targeting,
                    );
                }
                // "target exiled card with warp", "target creature card
                // exiled with The Darkness Crystal" (CR 607.2a): a face-up
                // card in exile (a face-down one has no characteristics a
                // filter could match, CR 406.3a).
                if let TargetSpec::ExileCard {
                    filter,
                    who,
                    linked,
                } = spec
                {
                    let whose = match who {
                        crate::card::Who::Any => true,
                        crate::card::Who::You => obj.owner == caster,
                        crate::card::Who::Opponents => obj.owner != caster,
                    };
                    if obj.zone != Zone::Exile
                        || !whose
                        || obj.marks & OBJ_FACE_DOWN_EXILE != 0
                        || obj.kind != crate::state::ObjKind::Card
                    {
                        return false;
                    }
                    if linked
                        && !source.is_some_and(|s| {
                            self.linked_exiles
                                .iter()
                                .any(|l| l.source == s && l.card == id)
                        })
                    {
                        return false;
                    }
                    let c = self.zone_characteristics(id, obj);
                    let source = source.map(|s| self.current_object(s).unwrap_or(s));
                    let f = self.source_filter(self.pool.filter(filter), source, x);
                    return f.matches(id, obj.owner, &c, source, None) && self.status_ok(&f, id);
                }
                if let TargetSpec::OnStack {
                    spells,
                    activated,
                    triggered,
                    source: source_type,
                    yours,
                    single,
                    instant_sorcery,
                    noncreature,
                    quals,
                    targeting,
                    ..
                } = spec
                {
                    if obj.zone != Zone::Stack
                        || (yours && obj.controller != caster)
                        || (quals & crate::card::STACK_OTHERS != 0 && obj.controller == caster)
                    {
                        return false;
                    }
                    // "that targets a permanent you control".
                    if let Some(f) = targeting
                        && !self
                            .pool
                            .filter(f)
                            .targeting
                            .as_ref()
                            .is_some_and(|t| self.spell_targets(obj, t, caster, source))
                    {
                        return false;
                    }
                    if quals & crate::card::STACK_ONE_TARGET != 0 {
                        let mut chosen = obj.targets.iter().filter(|t| !t.is_none());
                        let Some(first) = chosen.next() else {
                            return false;
                        };
                        if chosen.any(|t| t != first)
                            || matches!(first, Target::Object(t)
                                if self.objects.get(*t).is_none_or(|o| o.zone != Zone::Battlefield))
                        {
                            return false;
                        }
                    }
                    // CR 115.9a: the times a target was chosen for it.
                    if single && obj.targets.iter().filter(|t| !t.is_none()).count() != 1 {
                        return false;
                    }
                    let Some(sa) = obj.ability else {
                        return spells
                            && (!instant_sorcery
                                || self.characteristics(id).is_some_and(|c| {
                                    c.types.contains(CardType::Instant)
                                        || c.types.contains(CardType::Sorcery)
                                }))
                            && (!noncreature
                                || self.characteristics(id).is_some_and(|c| !c.is_creature()))
                            // "or colorless spell", "or legendary spell".
                            && (quals & crate::card::STACK_COLORLESS == 0
                                || self.characteristics(id).is_some_and(|c| c.colors.count() == 0))
                            && (quals & crate::card::STACK_LEGENDARY == 0
                                || self.characteristics(id).is_some_and(|c| {
                                    c.supertypes.contains(crate::card::Supertype::Legendary)
                                }));
                    };
                    let kind_ok = match self.pool.ability(sa.ability) {
                        // "loyalty ability of a planeswalker".
                        crate::card::AbilityDef::Activated(a)
                            if quals & crate::card::STACK_LOYALTY != 0 =>
                        {
                            activated && a.is_loyalty()
                        }
                        crate::card::AbilityDef::Activated(_) => activated,
                        crate::card::AbilityDef::Triggered(_) => triggered,
                        _ => false,
                    };
                    // "from an artifact source": the source as it is, or as
                    // it last existed (CR 113.7a).
                    if kind_ok
                        && quals
                            & (crate::card::STACK_FROM_COLORLESS
                                | crate::card::STACK_FROM_NONCREATURE
                                | crate::card::STACK_FROM_PERMANENT)
                            != 0
                    {
                        // CR 113.8, 725.2, 728.1: a designation's or rad
                        // counters' ability has no source to be anything.
                        if self.desig.inherent.contains(&Some(sa.source)) {
                            return false;
                        }
                        return self.characteristics_or_lki(sa.source).is_some_and(|c| {
                            (quals & crate::card::STACK_FROM_COLORLESS == 0
                                || c.colors.count() == 0)
                                && (quals & crate::card::STACK_FROM_NONCREATURE == 0
                                    || !c.is_creature())
                                // A permanent (CR 109.2), as it is or last
                                // existed: not a card cycled from a hand.
                                && (quals & crate::card::STACK_FROM_PERMANENT == 0
                                    || self
                                        .objects
                                        .get(sa.source)
                                        .or_else(|| self.lki.get(&sa.source).map(|l| &l.object))
                                        .is_some_and(|o| o.zone == Zone::Battlefield)
                                        && [
                                            CardType::Artifact,
                                            CardType::Creature,
                                            CardType::Enchantment,
                                            CardType::Land,
                                        ]
                                        .iter()
                                        .any(|t| c.types.contains(*t)))
                        });
                    }
                    return kind_ok
                        && source_type.is_none_or(|t| {
                            self.characteristics_or_lki(sa.source)
                                .is_some_and(|c| c.types.contains(t))
                        });
                }
                // "target spell or creature": a spell, or a permanent
                // judged like `Filtered` below.
                // Its qualities other than the permanent's card types apply
                // to the spell too ("target spell or permanent with mana
                // value 1 or greater").
                if let TargetSpec::SpellOr(f) = spec
                    && obj.zone == Zone::Stack
                {
                    if obj.kind == ObjKind::Ability {
                        return false;
                    }
                    let mut f = self.pool.filter(f).clone();
                    f.types = crate::card::TypeSet::default();
                    let c = self.zone_characteristics(id, obj);
                    return f.matches(id, obj.controller, &c, source, Some(caster));
                }
                if spec.is_spell() {
                    if obj.zone != Zone::Stack || obj.kind == ObjKind::Ability {
                        return false;
                    }
                    let creature = self
                        .card_types(obj)
                        .contains(crate::card::CardType::Creature);
                    return match spec {
                        TargetSpec::CreatureSpell => creature,
                        TargetSpec::NoncreatureSpell => !creature,
                        TargetSpec::SpellFiltered(f) => {
                            let c = self.zone_characteristics(id, obj);
                            // "counter target spell with mana value X": X
                            // of the source spell (CR 107.3).
                            let f = self.source_filter(self.pool.filter(f), source, x);
                            f.matches(id, obj.controller, &c, source, Some(caster))
                                && self.status_ok(&f, id)
                                && self.its_controller_bound_ok(&f, id, source)
                                && f.targeting
                                    .as_ref()
                                    .is_none_or(|t| self.spell_targets(obj, t, caster, source))
                        }
                        _ => true,
                    };
                }
                if obj.zone != Zone::Battlefield {
                    return false;
                }
                let Some(c) = self.characteristics(id) else {
                    return false;
                };
                let type_ok = match spec {
                    // CR 115.4: "any target" is a creature, player,
                    // planeswalker, or battle.
                    TargetSpec::Any
                    | TargetSpec::AnyOtherTarget
                    | TargetSpec::AnyNotTriggering
                    | TargetSpec::AnyOpponentChooses
                    | TargetSpec::AnyTheirChoice => {
                        c.is_creature() || c.is_planeswalker() || c.is_battle()
                    }
                    TargetSpec::AnyOther => {
                        (c.is_creature() || c.is_planeswalker() || c.is_battle())
                            && Some(id) != source
                    }
                    TargetSpec::AnyOtherHost => {
                        (c.is_creature() || c.is_planeswalker() || c.is_battle())
                            && Some(id) != source
                            && source
                                .and_then(|s| self.objects.get(s))
                                .and_then(|s| s.attached_to)
                                != Some(id)
                    }
                    TargetSpec::AnyDamaged => {
                        (c.is_creature() || c.is_planeswalker() || c.is_battle())
                            && self.damaged_by_this_turn.iter().any(|(_, d)| *d == id)
                    }
                    TargetSpec::CreatureOrPlaneswalker => c.is_creature() || c.is_planeswalker(),
                    TargetSpec::PlayerOrBattle | TargetSpec::OpponentOrBattle => c.is_battle(),
                    TargetSpec::OtherBattleOrOpponent => c.is_battle() && Some(id) != source,
                    TargetSpec::PermanentOrPlayer | TargetSpec::Permanent => true,
                    TargetSpec::SpellNonlandOrGraveyard => !c.is_land(),
                    TargetSpec::NonlandOfPirated => {
                        !c.is_land()
                            && self
                                .pirate_hits_this_turn
                                .iter()
                                .filter(|(_, p)| *p == obj.controller)
                                .count()
                                >= 3
                    }
                    TargetSpec::PlayerPlaneswalkerOrSliver => {
                        c.is_planeswalker()
                            || c.is_creature()
                                && self
                                    .pool
                                    .subtype_lookup("Sliver")
                                    .is_some_and(|s| c.has_subtype(s))
                    }
                    TargetSpec::PlayerOrPlaneswalker | TargetSpec::OpponentOrPlaneswalker => {
                        c.is_planeswalker()
                    }
                    TargetSpec::ArtifactCreaturePlaneswalkerOrOpponent => {
                        c.types.contains(crate::card::CardType::Artifact)
                            || c.is_creature()
                            || c.is_planeswalker()
                    }
                    TargetSpec::OpponentOrTheirs => {
                        obj.controller != caster && (c.is_creature() || c.is_planeswalker())
                    }
                    TargetSpec::Land => c.is_land(),
                    TargetSpec::Creature | TargetSpec::CreatureOrPlayer => c.is_creature(),
                    TargetSpec::CreatureWithSubtype(s) => c.is_creature() && c.has_subtype(s),
                    TargetSpec::OtherCreature => c.is_creature() && Some(id) != source,
                    TargetSpec::TappedCreature => c.is_creature() && obj.tapped,
                    TargetSpec::CreatureYouControl => c.is_creature() && obj.controller == caster,
                    TargetSpec::NonlegendaryCreatureYouControl => {
                        c.is_creature()
                            && obj.controller == caster
                            && !c.supertypes.contains(crate::card::Supertype::Legendary)
                    }
                    TargetSpec::ArtifactCreatureOrLand => {
                        c.is_creature() || c.is_land() || c.types.contains(CardType::Artifact)
                    }
                    TargetSpec::ArtifactOrEnchantment => {
                        c.types.contains(CardType::Artifact)
                            || c.types.contains(CardType::Enchantment)
                    }
                    TargetSpec::Artifact => c.types.contains(CardType::Artifact),
                    TargetSpec::Enchantment => c.types.contains(CardType::Enchantment),
                    TargetSpec::OtherPermanent | TargetSpec::OtherPermanentOrOpponent => {
                        Some(id) != source
                    }
                    TargetSpec::ArtifactOrCreature => {
                        c.is_creature() || c.types.contains(CardType::Artifact)
                    }
                    TargetSpec::AttackingOrBlockingCreature => {
                        c.is_creature()
                            && self.combat.as_ref().is_some_and(|cb| cb.is_in_combat(id))
                    }
                    TargetSpec::AttackingCreature => {
                        c.is_creature()
                            && self
                                .combat
                                .as_ref()
                                .is_some_and(|cb| cb.attackers.iter().any(|a| a.id == id))
                    }
                    TargetSpec::BlockingCreature => {
                        c.is_creature() && self.combat.as_ref().is_some_and(|cb| cb.is_blocking(id))
                    }
                    TargetSpec::Filtered(f) | TargetSpec::SpellOr(f) => {
                        let f = self.source_filter(self.pool.filter(f), source, x);
                        let f = self.your_host_judged(f, id, caster);
                        f.matches(id, obj.controller, &c, source, Some(caster))
                            && self.status_ok(&f, id)
                            && self.its_controller_bound_ok(&f, id, source)
                            // "target creature you own".
                            && (!f.status.you_own || obj.owner == caster)
                            && (!f.status.not_own || obj.owner != caster)
                            && (!f.status.player_quals() || self.player_quals_ok(&f.status, id, caster))
                            && self.combat_with_ok(f.combat_with, source, id)
                            // "other than enchanted creature".
                            && !(f.not_attached
                                && source.and_then(|s| self.attached_or_was(s)) == Some(id))
                            && self.attached_to_source_ok(f.attached_to, obj, source)
                    }
                    TargetSpec::SpellFiltered(_)
                    | TargetSpec::GraveyardCard { .. }
                    | TargetSpec::ExileCard { .. }
                    | TargetSpec::PermanentOrSuspended(_)
                    | TargetSpec::PermanentOrGraveyard(_)
                    | TargetSpec::GraveyardOrExile { .. }
                    | TargetSpec::Player
                    | TargetSpec::OtherPlayer
                    | TargetSpec::PlayerNotEnchanted
                    | TargetSpec::PlayerLostLife
                    | TargetSpec::PlayerDamagedBySource
                    | TargetSpec::PlayerCombatDamagedBySource
                    | TargetSpec::Opponent
                    | TargetSpec::Spell
                    | TargetSpec::CreatureSpell
                    | TargetSpec::NoncreatureSpell
                    | TargetSpec::OnStack { .. }
                    | TargetSpec::UpTo(_)
                    | TargetSpec::Random(_)
                    | TargetSpec::Many(_)
                    | TargetSpec::CreatureCardInYourGraveyard => false,
                };
                if !targeting {
                    return type_ok;
                }
                // "as though they didn't have hexproof" (Nowhere to Run).
                let exposed = || {
                    c.is_creature() && self.creatures_exposed(obj.controller)
                        || self.exposed_to(obj.controller, caster, c.is_creature(), false)
                };
                let hexproof_ok = (!c.has(Keyword::Hexproof)
                    || obj.controller == caster
                    || exposed())
                    && !c.has(Keyword::Shroud)
                    // CR 702.11d: "hexproof from [quality]": not by spells
                    // or abilities an opponent controls from such sources.
                    && (!c.has(Keyword::HexproofFromFilter)
                        || exposed()
                        || !source
                            .and_then(|s| self.source_characteristics(s))
                            .is_some_and(|sc| {
                                let spell = self.source_is_spell(source);
                                c.abilities.iter().any(|a| match self.pool.ability(*a) {
                                    crate::card::AbilityDef::HexproofFrom(f) => {
                                        obj.controller != caster
                                            // "hexproof from each of its
                                            // colors": a source sharing one
                                            // (the filter has nothing else).
                                            && if f.same
                                                == Some(crate::card::Same {
                                                    of: crate::card::SameOf::Source,
                                                    what: crate::card::SameWhat::Color,
                                                })
                                            {
                                                sc.colors.intersects(c.colors)
                                            } else {
                                                f.matches_characteristics(&sc)
                                            }
                                    }
                                    // CR 115.4: "can't be the target of
                                    // blue or black spells".
                                    crate::card::AbilityDef::Untargetable(u) => {
                                        (!u.opponents || obj.controller != caster)
                                            && (if spell { u.spells } else { u.abilities })
                                            && u.from.matches_characteristics(&sc)
                                    }
                                    _ => false,
                                })
                            }));
                // CR 702.16b: protection from a quality forbids targeting by
                // spells and abilities from sources with it.
                let protection_ok = !c.keywords.intersects(crate::card::KeywordSet::PROTECTION)
                    || !source
                        .and_then(|s| self.source_characteristics(s))
                        .is_some_and(|sc| {
                            let spell = self.source_is_spell(source);
                            c.protected_from(
                                &sc,
                                self.protection_opposes(&c, id, caster),
                                &self.pool,
                                spell,
                                || source.map_or(0, |s| self.source_mana_value(s)),
                            ) || source.is_some_and(|s| self.cast_this_turn_protected(&c, s))
                        });
                type_ok && hexproof_ok && protection_ok && self.target_ban_ok(id, caster, source)
            }
        }
    }

    /// Players still in the game.
    pub fn players_in_game(&self) -> impl Iterator<Item = PlayerId> + '_ {
        (0..self.num_players())
            .map(|i| PlayerId(u8::try_from(i).unwrap_or(0)))
            .filter(move |p| self.player(*p).lost.is_none())
    }

    /// Players still in the game, from the active player in turn order:
    /// the order in which "each player" and "each opponent" act (CR 101.4,
    /// 121.2c).
    pub fn players_in_turn_order(&self) -> impl Iterator<Item = PlayerId> + '_ {
        let n = self.num_players();
        let first = self.active_player.index();
        (0..n)
            .map(move |i| PlayerId(u8::try_from((first + i) % n).unwrap_or(0)))
            .filter(move |p| self.player(*p).lost.is_none())
    }
}

/// One use of an ability with limited uses that a permanent had from
/// another object (`GameState::borrowed_uses`, CR 602.5c).
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub struct BorrowedUse {
    /// The permanent whose ability was activated.
    pub by: ObjId,
    pub ability: crate::card::AbilityId,
    /// The object it had the ability from.
    pub from: ObjId,
    /// Recorded in `activated_ever`, not `activated_once`.
    pub ever: bool,
}

/// The Aura or Equipment that granted an ability on the stack naming it
/// (`GameState::granters`).
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub struct GrantedBy {
    /// The ability's stack object.
    pub ability: ObjId,
    pub granter: ObjId,
    /// "unless it was unattached from a Ninja" (Shuriken): whether the
    /// creature it was unattached from for the cost was one as the cost was
    /// paid (CR 602.2b).
    pub from_ninja: bool,
}

/// An ability naming its granter, gained from another permanent until end
/// of turn (`GameState::lent_granters`).
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub struct LentGranter {
    /// The permanent that gained it.
    pub by: ObjId,
    pub ability: crate::card::AbilityId,
    pub granter: ObjId,
}

/// The kinds of event (`replace::Proposed`) a replacement effect of `r`
/// can apply to (`GameState::applies`), one bit each: damage, gaining
/// life, losing life, a draw, a move to a graveyard, entering the
/// battlefield, counters, destruction. "As this enters" applies from the
/// entering permanent only; any other (milling, drawing several, tokens,
/// mana) counts as meeting every kind.
fn replaces_kind(r: &crate::card::Replaces) -> u16 {
    use crate::card::Replaces as R;
    match r {
        R::Damage { .. } | R::DamageToAndBy { .. } => 1,
        R::GainLife { .. } | R::GainLifeByOwn => 1 << 1,
        R::LoseLife { .. } => 1 << 2,
        R::Draw { .. } | R::DrawByCycling => 1 << 3,
        R::ToGraveyard { .. }
        | R::FilteredToGraveyard { .. }
        | R::ThisToGraveyard
        | R::Dies { .. } => 1 << 4,
        R::OthersEnter { .. } | R::EntersUncast { .. } => 1 << 5,
        R::PlusCounters { .. } | R::AnyCounters { .. } => 1 << 5 | 1 << 6,
        R::Destroy { .. } => 1 << 7,
        R::Enters => 0,
        _ => u16::MAX,
    }
}

/// For a creature-type relation, whether it is "doesn't share"
/// (`SameWhat::SharesNoCreatureType`); `None` for other relations.
pub(crate) const fn creature_share_negate(w: crate::card::SameWhat) -> Option<bool> {
    match w {
        crate::card::SameWhat::SharesCreatureType => Some(false),
        crate::card::SameWhat::SharesNoCreatureType => Some(true),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    /// Each `CastInfo` fact has its own bit: casting from hand once shared
    /// a bit with paying the second additional cost.
    #[test]
    fn cast_info_facts_are_independent() {
        let mut c = CastInfo::default();
        c.set_cast_from(Zone::Hand);
        assert!(!c.other_cost());
        c.set_other_cost(true);
        assert_eq!(c.cast_from(), Some(Zone::Hand));
        c.set_other_cost(false);
        assert_eq!(c.cast_from(), Some(Zone::Hand));
    }

    use super::*;

    /// `GameObject` is cloned on every zone change and `Characteristics` on
    /// every rules query; keep them small (design §8).
    #[test]
    fn hot_structs_stay_small() {
        let (o, c) = (
            std::mem::size_of::<GameObject>(),
            std::mem::size_of::<Characteristics>(),
        );
        eprintln!(
            "GameObject {o} bytes, Characteristics {c} bytes, Flow {} bytes, Event {} bytes",
            std::mem::size_of::<Flow>(),
            std::mem::size_of::<Event>()
        );
        // 144 since `CastInfo` outgrew its four bytes: a byte each for the
        // times multikicker and replicate were paid (2026-12-26).
        assert!(o <= 144, "GameObject is {o} bytes");
        // 80 since the keyword set outgrew 64 bits (banding and "can't
        // crew Vehicles" took the last two; 2026-11-19).
        assert!(c <= 80, "Characteristics is {c} bytes");
    }
}
