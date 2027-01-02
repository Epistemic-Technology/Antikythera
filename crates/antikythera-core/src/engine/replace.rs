//! Replacement and prevention effects (CR 614–616): stage 1 of the event
//! pipeline (design §4.5). An event that is about to happen is a
//! [`Proposed`]; before it is performed, every applicable replacement or
//! prevention effect gets one chance to modify it (CR 614.5), the affected
//! player choosing the order when several apply (CR 616.1). The result is
//! zero or more events that happen instead (CR 614.6), each of which goes
//! through the same process for effects that have not yet applied
//! (CR 616.2).
//!
//! Effects come from three places: static abilities of permanents on the
//! battlefield, read from current characteristics (so Humility removes
//! Phantom Tiger's shield); the "enters with" abilities of the permanent
//! that is entering (CR 614.1c); and effects stored by resolved spells
//! (`GameState::replacements`: Fog, damage shields).
//!
//! Replacement and performance interleave: when one event becomes several
//! (draw two instead of one), each happens, with its own replacement
//! check, before the next is considered (CR 614.11a).
//!
//! The choice of CR 616.1 happens in the middle of applying an event, where
//! the engine cannot pause. `choose_mid` records the question and lets a
//! default stand; the `Engine` then rolls the action back and replays it
//! with the player's answer (see `Engine::advance`). If no snapshot was
//! taken because no choice looked possible, the default stands for good.

use smallvec::{SmallVec, smallvec};

use super::casting::EffectCtx;
use super::objects::PlayerCounter;
use crate::card::{
    AbilityDef, AbilityId, Affects, CardRef, CounterKind, Keyword, ObjFilter, RedirectTo,
    Replacement, ReplacementAbility, Replaces, RuleKind, Who,
};
use crate::decision::{Choice, Decision, DecisionKind};
use crate::event::Event;
use crate::ids::{ObjId, PlayerId};
use crate::state::{AfterDamage, GameState, LossReason, Target, Zone};

/// How deep the effects that follow prevented or replaced damage nest
/// before the rest wait their turn (`GameState::after_damage`).
const AFTER_DAMAGE_DEPTH: u8 = 4;
/// How many may wait their turn after one event before the loop they make
/// ends the game in a draw (CR 104.4b). Shields for a limited amount of
/// damage run out long before.
const MAX_AFTER_DAMAGE: u32 = 1000;
/// After this many, an optional one ("you may have ~ deal that much
/// damage") isn't offered again.
const MAX_AFTER_DAMAGE_MAY: u32 = 50;

/// How a permanent enters the battlefield, as modified by replacement
/// effects (CR 614.1c, 614.12).
/// What a replacement effect does to the number of counters a permanent
/// enters with by its own rules (`Enter::own_scales`).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum OwnScale {
    Double,
    PlusOne,
    /// Rounded down (Vorinclex, Monstrous Raider).
    Halve,
    /// Compleated's (CR 702.150a): two fewer loyalty counters for each
    /// Phyrexian symbol paid with life.
    Compleated,
}

/// One step of `Enter::own_scales`, `times` in a row.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct OwnScales {
    pub scale: OwnScale,
    /// The kinds it changes (`own_kind_bit`): one (Hardened Scales) or
    /// every one (Doubling Season). For `PlusOne`, not those the event gave
    /// it already as the effect was applied, where the one more went: the
    /// event puts all of a kind (CR 122.6), and the effect adds one to it
    /// once (CR 614.5).
    pub kinds: u8,
    pub times: u8,
}

/// The bit of `OwnScales::kinds` for a kind of counter a permanent can
/// enter with by its own rules (`entering_counters`); 0 for any other.
pub(crate) const fn own_kind_bit(kind: CounterKind) -> u8 {
    match kind {
        CounterKind::PlusOnePlusOne => 1,
        CounterKind::Loyalty => 1 << 1,
        CounterKind::Defense => 1 << 2,
        CounterKind::Lore => 1 << 3,
        CounterKind::Time => 1 << 4,
        CounterKind::Fade => 1 << 5,
        _ => 0,
    }
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // independent ways of entering
pub(crate) struct Enter {
    pub tapped: bool,
    /// A replacement effect made it enter tapped ("This land enters
    /// tapped."), not only an instruction to put it onto the battlefield
    /// tapped: "Lands you control enter untapped." is then ordered with
    /// it (CR 616.1).
    pub tapped_replaced: bool,
    pub counters: Option<(CounterKind, u32)>,
    /// Counters of other kinds ("two +1/+1 counters and a trample
    /// counter", Voidpouncer; a third kind from "enters with an additional
    /// +1/+1 counter", Dragonstorm Globe; the copied permanent's counters,
    /// Dominion Saboteur): at most fourteen kinds in all, the twelve
    /// keywords of Indominus Rex, Alpha and two more.
    pub more: [Option<(CounterKind, u32)>; 13],
    /// The +1/+1 counters the player who paid tribute puts on it (CR
    /// 702.104a), apart from those its controller does: what replaces
    /// counters "you put" or "an opponent puts" tells them apart
    /// (Vorinclex, Monstrous Raider).
    pub tribute: Option<(PlayerId, u32)>,
    /// Riot's haste was chosen (CR 702.136a).
    pub haste: bool,
    /// "This creature enters prepared." (CR 722.3a).
    pub prepared: bool,
    /// "instead it enters tapped and attacking" (Kira Nerys, Firebrand;
    /// CR 506.3a).
    pub attacking: bool,
    /// Ninjutsu's "tapped and attacking" (CR 702.49c): attacking this,
    /// already as it enters, so an intervening "if it's attacking" of its
    /// enters trigger holds (Thousand-Faced Shadow).
    pub attacking_at: Option<Target>,
    /// The counters it enters with by its own rules (a planeswalker's
    /// loyalty, a Saga's lore counter, modular's +1/+1 counters, ...) as
    /// replacement effects change them (CR 122.6), in the order they were
    /// applied (CR 616.1): `None`s last.
    pub own_scales: [Option<OwnScales>; 8],
    /// The lore counters read ahead's choice adds to a Saga's first, of the
    /// same one effect (CR 714.3b).
    pub read_ahead: u8,
    /// The kind of counter `own_kind_less` is about.
    pub own_kind: Option<CounterKind>,
    /// Then this many taken away ("prevent": all of them).
    pub own_kind_less: u32,
    /// "... and as a Mutant in addition to its other types" (Master
    /// Biomancer): a subtype it has from the moment it enters.
    pub subtype: Option<crate::card::Subtype>,
    /// Sent to its zone by another source's replacement effect (Rest in
    /// Peace), not by the resolving ability's instruction: a card exiled
    /// so isn't "exiled with" that ability's source (CR 607.2a).
    pub redirected: bool,
    /// Not entering: a merged permanent's card under the top one, or a
    /// melded permanent's second, held out of every zone until now, going
    /// where the permanent went from the battlefield (CR 730.3, 712.21).
    pub component: bool,
    /// Not yet entering: a card an opponent's spell or ability makes its
    /// owner discard, whose own "put it onto the battlefield instead of
    /// putting it into your graveyard" may still replace the move
    /// (Obstinate Baloth).
    pub discard_enters: bool,
    /// Not yet entering either: the resolving spell's own replacements of
    /// its move to the graveyard (`OwnWay` bits), unless another effect
    /// replaces the move first.
    pub own_ways: u8,
}

/// What may replace a resolving instant or sorcery's move to its owner's
/// graveyard (CR 608.2n) by its own rules, the way it was cast, or an effect
/// about it: its controller chooses among them and what else would replace
/// the move (CR 616.1). In the order offered.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum OwnWay {
    /// Cast as an Adventure, to exile (CR 715.3d), or as an Omen, shuffled
    /// into its owner's library (CR 720.3d).
    Adventure,
    /// To its owner's hand (CR 702.27a).
    Buyback,
    /// "Exile that card with a dream counter on it"
    /// (`GameState::exile_on_resolve`).
    Counter,
    /// Feather, the Redeemed (`GameState::exile_then_on_resolve`).
    Later,
    /// "Exile that spell ... it becomes plotted."
    Plot,
    /// CR 702.88a.
    Rebound,
    /// "If a spell cast this way would be put into your graveyard, exile it
    /// instead." (Kess, Dissident Mage), or flashback.
    Cast,
}

impl OwnWay {
    pub(crate) const ALL: [OwnWay; 7] = [
        OwnWay::Adventure,
        OwnWay::Buyback,
        OwnWay::Counter,
        OwnWay::Later,
        OwnWay::Plot,
        OwnWay::Rebound,
        OwnWay::Cast,
    ];

    pub(crate) const fn bit(self) -> u8 {
        1 << self as u8
    }

    const fn label(self) -> &'static str {
        match self {
            OwnWay::Adventure => "adventure or omen",
            OwnWay::Buyback => "buyback",
            OwnWay::Counter => "exile with a counter",
            OwnWay::Later => "exile and return later",
            OwnWay::Plot => "plot",
            OwnWay::Rebound => "rebound",
            OwnWay::Cast => "exile for the way it was cast",
        }
    }
}

impl Enter {
    /// One more change to the counters it enters with by its own rules, of
    /// one kind `only` or of each, leaving out the kinds `but`.
    fn scale_own(&mut self, scale: OwnScale, only: Option<CounterKind>, but: u8) {
        let kinds = only.map_or(u8::MAX, own_kind_bit) & !but;
        if kinds == 0 {
            return;
        }
        let used = self.own_scales.iter().flatten().count();
        // A run of the same change is one step; past eight steps, a
        // change joins the last one like it.
        let last = if used == self.own_scales.len() {
            0
        } else {
            used.saturating_sub(1)
        };
        if let Some(s) = self.own_scales[last..used]
            .iter_mut()
            .rev()
            .flatten()
            .find(|s| s.scale == scale && s.kinds == kinds)
        {
            s.times = s.times.saturating_add(1);
        } else if let Some(free) = self.own_scales.get_mut(used) {
            *free = Some(OwnScales {
                scale,
                kinds,
                times: 1,
            });
        }
    }

    /// `n` more counters of `kind`: with those of the same kind already,
    /// else in the first free slot (a fifteenth kind is not kept).
    pub(crate) fn add_counters(mut self, kind: CounterKind, n: u32) -> Self {
        if n == 0 {
            return self;
        }
        let same = self.slots().position(|s| s.is_some_and(|(k, _)| k == kind));
        let free = self.slots().position(|s| s.is_none());
        if let Some(i) = same {
            let s = self.slot_mut(i);
            *s = s.map(|(k, m)| (k, m + n));
        } else if let Some(i) = free {
            *self.slot_mut(i) = Some((kind, n));
        }
        self
    }

    /// `n` of the `kind` counters it would enter with, not after all.
    fn remove_counters(&mut self, kind: CounterKind, n: u32) {
        let at = self.slots().position(|s| s.is_some_and(|(k, _)| k == kind));
        if let Some(i) = at {
            let s = self.slot_mut(i);
            *s = s.and_then(|(k, m)| Some((k, m.checked_sub(n).filter(|m| *m > 0)?)));
        }
    }

    fn slots(&self) -> impl Iterator<Item = Option<(CounterKind, u32)>> + '_ {
        std::iter::once(self.counters).chain(self.more.iter().copied())
    }

    fn slot_mut(&mut self, i: usize) -> &mut Option<(CounterKind, u32)> {
        if i == 0 {
            &mut self.counters
        } else {
            &mut self.more[i - 1]
        }
    }

    /// The counters of each kind the event gives it; tribute's apart from
    /// the others of their kind.
    pub(crate) fn all_counters(&self) -> impl Iterator<Item = (CounterKind, u32)> + '_ {
        self.slots()
            .flatten()
            .chain(self.tribute.map(|(_, n)| (CounterKind::PlusOnePlusOne, n)))
    }

    /// Each kind's counters changed by `f`, but tribute's
    /// (`GameState::replace_tribute`).
    pub(crate) fn map_counters(
        self,
        mut f: impl FnMut(Option<(CounterKind, u32)>) -> Option<(CounterKind, u32)>,
    ) -> Self {
        Enter {
            counters: f(self.counters),
            more: self.more.map(&mut f),
            ..self
        }
    }
}

/// An event that is about to happen and may still be replaced.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Proposed {
    Damage {
        source: ObjId,
        target: Target,
        amount: u32,
        combat: bool,
    },
    GainLife {
        player: PlayerId,
        amount: u32,
    },
    /// A player would lose life, by paying it too (CR 119.4). `floor`: the loss
    /// comes from damage, so "damage that would reduce your life total to
    /// less than 1 reduces it to 1 instead" (Worship) caps it as it is
    /// applied, after the replacements that change the loss (CR 616.1:
    /// the affected player would apply the floor last).
    LoseLife {
        player: PlayerId,
        amount: u32,
        floor: bool,
    },
    Draw {
        player: PlayerId,
    },
    ZoneChange {
        obj: ObjId,
        to: Zone,
        to_top: bool,
        /// Controller once on the battlefield (the owner elsewhere).
        controller: PlayerId,
        enter: Enter,
    },
    AddCounters {
        obj: ObjId,
        kind: CounterKind,
        n: u32,
    },
    /// `obj` would be destroyed (CR 701.7); `regenerate` is false for "it
    /// can't be regenerated".
    Destroy {
        obj: ObjId,
        regenerate: bool,
        /// Destroyed by a state-based action (lethal damage, deathtouch),
        /// not as the result of an effect: shield counters don't apply
        /// (CR 122.1c).
        by_rule: bool,
    },
}

impl Proposed {
    /// An event of nothing does not happen at all (CR 120.8, 614.7a).
    fn is_nothing(&self) -> bool {
        matches!(
            self,
            Proposed::Damage { amount: 0, .. }
                | Proposed::GainLife { amount: 0, .. }
                | Proposed::LoseLife { amount: 0, .. }
                | Proposed::AddCounters { n: 0, .. }
        )
    }

    /// The player who chooses among several applicable effects (CR 616.1):
    /// the affected player, or the affected object's controller.
    fn affected_player(&self, state: &GameState) -> PlayerId {
        let controller_of = |id: ObjId| {
            state
                .objects
                .get(id)
                .map_or(state.active_player, |o| o.controller)
        };
        match self {
            Proposed::Damage {
                target: Target::Player(p),
                ..
            }
            | Proposed::GainLife { player: p, .. }
            | Proposed::LoseLife { player: p, .. }
            | Proposed::Draw { player: p } => *p,
            Proposed::Damage {
                target: Target::Object(id),
                ..
            }
            | Proposed::AddCounters { obj: id, .. }
            | Proposed::Destroy { obj: id, .. } => controller_of(*id),
            // A spell has a controller too, whoever owns it (CR 109.4:
            // one Aethersnatch took); entering, a permanent's is the player
            // it would enter under.
            Proposed::ZoneChange {
                obj,
                to,
                controller,
                ..
            } => {
                if state.objects.get(*obj).is_some_and(|o| {
                    o.zone == Zone::Battlefield
                        || (o.zone == Zone::Stack && *to != Zone::Battlefield)
                }) {
                    controller_of(*obj)
                } else {
                    *controller
                }
            }
        }
    }
}

/// Identity of a replacement effect, so that each applies once per event
/// (CR 614.5).
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub(crate) enum Key {
    Ability {
        source: ObjId,
        ability: AbilityId,
    },
    Stored(usize),
    /// The shield counters on a permanent (CR 122.1c): one replacement of
    /// its destruction and one prevention of damage dealt to it.
    Shield(ObjId),
    /// Compleated, on the planeswalker spell entering (CR 702.150a).
    Compleated,
    /// The discarded card's own (`Enter::discard_enters`).
    DiscardEnters,
    /// The exile the object brings itself (`GameState::own_exile`).
    OwnExile,
    /// One of the resolving spell's own (`Enter::own_ways`).
    Own(OwnWay),
    /// An instance of riot the entering spell gained, by its place in
    /// `TurnRare::riots`.
    Riot(usize),
}

/// What a stored effect was locked to as it was created: the spell's
/// target (CR 611.2c) and the damage source its controller chose
/// (CR 609.7a). Static abilities have neither.
#[derive(Copy, Clone, Default)]
struct Lock {
    target: Option<Target>,
    chosen: Option<ObjId>,
}

/// A replacement effect that applies to the event under consideration.
#[derive(Clone)]
struct Candidate {
    key: Key,
    def: CardRef,
    source: ObjId,
    controller: PlayerId,
    ability: ReplacementAbility,
}

/// What an applied effect made of the event.
enum Outcome {
    /// The event, modified; other effects may still apply.
    Event(Proposed),
    /// Several events instead (CR 614.6).
    Events(SmallVec<[Proposed; 2]>),
    /// The event does not happen.
    Nothing,
    /// The event, then its player shuffles their library (a card shuffled
    /// into its owner's library instead, CR 701.20a).
    ThenShuffle(Proposed, PlayerId),
}

type Applied = SmallVec<[Key; 4]>;

impl GameState {
    // ----- the pipeline --------------------------------------------------------------

    /// Propose an event: replacement and prevention effects apply (stage 1),
    /// then whatever remains happens (stage 2, `perform`) and triggers are
    /// detected as each resulting event is emitted (stage 3). For zone
    /// changes, the new object's id; for a draw nothing replaced, the card.
    #[inline]
    pub(super) fn propose(&mut self, ev: Proposed) -> Option<ObjId> {
        if !self.replaceable(&ev) {
            return self.perform(ev);
        }
        self.propose_replaceable(ev)
    }

    #[inline(never)]
    fn propose_replaceable(&mut self, ev: Proposed) -> Option<ObjId> {
        // "Creature cards in graveyards can't enter the battlefield.": no
        // choice is made for how such a card enters, a copy's included.
        if let Proposed::ZoneChange {
            obj,
            to: Zone::Battlefield,
            ..
        } = ev
            && self.player_static_sources > 0
            && self.enter_banned(obj)
        {
            return None;
        }
        let mut applied = Applied::new();
        self.propose_with(ev, &mut applied)
    }

    /// The resolving or countered `spell` leaves the stack for its owner's graveyard,
    /// which `ways` (`OwnWay` bits) and any other effect that sends it
    /// elsewhere (Magus of the Will, Rest in Peace) may replace: its
    /// controller chooses which applies (CR 616.1). The object it became,
    /// and the way applied, if one was.
    pub(super) fn leave_resolved(&mut self, spell: ObjId, ways: u8) -> (ObjId, Option<OwnWay>) {
        let controller = self.objects[spell].owner;
        let mut applied = Applied::new();
        let new = self.propose_with(
            Proposed::ZoneChange {
                obj: spell,
                to: Zone::Graveyard,
                to_top: true,
                controller,
                enter: Enter {
                    own_ways: ways,
                    ..Enter::default()
                },
            },
            &mut applied,
        );
        let way = applied.iter().find_map(|k| match k {
            Key::Own(w) => Some(*w),
            _ => None,
        });
        (new.unwrap_or(spell), way)
    }

    /// Cheap gate: could anything replace `ev`?
    #[inline]
    fn replaceable(&self, ev: &Proposed) -> bool {
        if self.replacement_sources > 0 || !self.replacements.is_empty() {
            return true;
        }
        // A replacement working from a graveyard (Dearly Departed).
        if self.graveyard_static_cards > 0 {
            return true;
        }
        // A "would die" effect of a permanent leaving in the same batch
        // (`candidates`).
        if self.lookback.is_some()
            && matches!(
                ev,
                Proposed::ZoneChange {
                    to: Zone::Graveyard,
                    ..
                }
            )
        {
            return true;
        }
        match ev {
            // (Compleated alone needs no order: `entering_counters`.)
            Proposed::ZoneChange {
                obj,
                to: Zone::Battlefield,
                ..
            } => self.objects.get(*obj).is_some_and(|o| {
                self.flags_of(o)
                    .has(crate::card::DefFlags::MODIFIES_ENTERING_FLAG)
                    || self.rare.as_ref().is_some_and(|r| !r.riots.is_empty())
            }),
            // "If this card would be put into a graveyard from anywhere"
            // functions in every zone (CR 113.6b).
            Proposed::ZoneChange {
                obj,
                to: Zone::Graveyard,
                enter,
                ..
            } => {
                enter.discard_enters
                    || enter.own_ways != 0
                    || self
                        .objects
                        .get(*obj)
                        .is_some_and(|o| self.flags_of(o).has_replacements())
            }
            // CR 122.1c: a shield counter on the damaged or destroyed
            // permanent.
            Proposed::Damage { .. } | Proposed::Destroy { .. } => Self::shield_object(ev)
                .and_then(|id| self.objects.get(id))
                .is_some_and(|o| {
                    o.counters(CounterKind::Shield) > 0 || self.shield_counter_applied(ev)
                }),
            _ => false,
        }
    }

    /// What may apply to `ev` next: `candidates`, but for a permanent
    /// entering only what changes its controller while anything does (CR
    /// 616.1b); what applies then, and who chooses, is as that player's
    /// (Gather Specimens). Then only what makes it a copy (CR 616.1c,
    /// Essence of the Wild), and then its back face, if it enters with that
    /// up (CR 616.1d, 702.145b): the rest judge what it has become.
    fn candidates_in_order(&mut self, ev: &Proposed, applied: &Applied) -> Vec<Candidate> {
        let mut candidates = self.candidates(ev, applied);
        if let Proposed::ZoneChange {
            obj,
            to: Zone::Battlefield,
            controller,
            ..
        } = *ev
        {
            let control = |c: &Candidate| {
                matches!(
                    c.ability.replacement,
                    Replacement::EnterUnderYou | Replacement::EnterUnderOpponent
                )
            };
            let copy = |c: &Candidate| {
                matches!(
                    c.ability.replacement,
                    Replacement::EnterAsCopy { .. } | Replacement::EnterAsCopyOfChosen
                )
            };
            if candidates.iter().any(control) {
                candidates.retain(control);
            } else if candidates.iter().any(copy) {
                candidates.retain(copy);
            } else {
                let turned = self.back_face_first(obj, controller);
                if self.choose_entering_early(obj, controller) || turned {
                    candidates = self.candidates(ev, applied);
                }
            }
        }
        candidates
    }

    #[allow(clippy::too_many_lines)] // one pass over the replacements
    fn propose_with(&mut self, mut ev: Proposed, applied: &mut Applied) -> Option<ObjId> {
        // CR 607.2a: a card a static "instead exile it" exiles is linked to
        // the permanent whose card refers to "cards exiled with" it (The
        // Darkness Crystal).
        let mut link: Option<ObjId> = None;
        // Put on the bottom by Wheel of Sun and Moon (`order_bottomed`).
        let mut bottomed = false;
        // A draw something replaced: a card drawn then isn't "that card".
        let mut redrawn = false;
        // What else applied to a permanent entering when one replacement
        // was chosen: that one may take its source off the battlefield.
        let mut others: Vec<Candidate> = Vec::new();
        loop {
            if ev.is_nothing() {
                return None;
            }
            let mut candidates = self.candidates_in_order(&ev, applied);
            self.add_departed(&mut candidates, &mut others, applied);
            let redirects = candidates.len() > 1 && self.keep_one_redirect(&ev, &mut candidates);
            if candidates.is_empty() {
                if let Some(instead) = self.sorcery_back_up(&ev) {
                    ev = instead;
                    continue;
                }
                let new = self.perform(ev);
                if let (Some(src), Some(new)) = (link, new)
                    && self.objects.get(new).is_some_and(|o| o.zone == Zone::Exile)
                {
                    self.link_exile(src, new, false);
                }
                if bottomed && let Some(new) = new {
                    self.bottomed.push(new);
                }
                return new.filter(|_| !redrawn);
            }
            // CR 616.1: the affected player chooses which applies next;
            // a permanent's own "enters tapped" and "enters with counters"
            // give the same result in either order ("This land enters
            // tapped with two depletion counters on it").
            let i = if candidates.len() == 1
                || self.commute(&candidates)
                // No question was foreseen (`own_exile_may_meet`): its own
                // exile stands.
                || (candidates[0].key == Key::OwnExile && !self.mid.armed)
            {
                0
            } else {
                let player = ev.affected_player(self);
                self.choose_replacement(player, &candidates)
            };
            self.note_others(&ev, &candidates, i, &mut others);
            let chosen = &candidates[i];
            if redirects
                && Self::redirects_all(chosen)
                && let Proposed::Damage { target, .. } = ev
            {
                self.combat_redirects.push((target, chosen.key));
            }
            applied.push(chosen.key);
            // "you may ... instead": declined, the effect doesn't apply to
            // this event (it has had its chance, CR 614.5).
            if chosen.ability.may
                && self.choose_mid(
                    chosen.controller,
                    DecisionKind::YouMay { def: chosen.def },
                    vec![Choice::Accept, Choice::Decline],
                ) != 0
            {
                continue;
            }
            // "The next time ... enter this turn": used by this event (and
            // the others before priority, `ReplacementEffect::next_batch`).
            let event = self.batch_from;
            if let Key::Stored(k) = chosen.key
                && let Some(e) = self.replacements.get_mut(k)
                && e.next_batch
            {
                e.remaining = 0;
                e.used_in = Some(event);
            }
            if chosen.ability.replacement == Replacement::Instead(Zone::Exile)
                && matches!(chosen.key, Key::Ability { .. })
                && self
                    .objects
                    .get(chosen.source)
                    .is_some_and(|o| self.pool.get(o.def).links_exile)
            {
                link = Some(chosen.source);
            }
            bottomed |= matches!(
                chosen.ability.replaces,
                Replaces::ToGraveyard {
                    enchanted: true,
                    ..
                }
            );
            let draw = matches!(ev, Proposed::Draw { .. });
            redrawn |= draw;
            // What applied to a draw gets no second chance at those its
            // replacement's effects make (CR 614.5): Thought Reflection,
            // then Blood Scrivener's "instead you draw two cards".
            let outer = self.replacing_draw.len();
            if draw {
                self.replacing_draw.extend(applied_abilities(applied));
            }
            let steals = draw && chosen.ability.replacement == Replacement::StealDraw;
            let mut outcome = self.apply_replacement(chosen, ev);
            self.replacing_draw.truncate(outer);
            // "you draw a card": an instruction to that player, whose own
            // "that many cards plus one" may apply (CR 616.1f).
            if steals && let Outcome::Event(Proposed::Draw { player }) = outcome {
                let n = self.draw_many(player, 1, applied);
                outcome = Outcome::Events((0..n).map(|_| Proposed::Draw { player }).collect());
            }
            match outcome {
                Outcome::Event(e) => {
                    if self.draw_prevented(&e) {
                        return None;
                    }
                    ev = e;
                }
                Outcome::Events(events) => {
                    // Each happens in turn (CR 614.11a). Effects already
                    // applied get no second chance at the events that replace
                    // this one (CR 614.5); others may now apply (CR 616.2).
                    let mut last = None;
                    for e in events {
                        if self.draw_prevented(&e) {
                            continue;
                        }
                        let mut a = applied.clone();
                        last = self.propose_with(e, &mut a).or(last);
                    }
                    return last.filter(|_| !redrawn);
                }
                Outcome::Nothing => return None,
                Outcome::ThenShuffle(e, p) => {
                    let mut a = applied.clone();
                    let new = self.propose_with(e, &mut a);
                    self.shuffle_library_around(p, new);
                    return new;
                }
            }
        }
    }
}

impl GameState {
    /// Whether `c` moves all of the damage to another recipient.
    fn redirects_all(c: &Candidate) -> bool {
        matches!(
            c.ability.replacement,
            Replacement::RedirectToAttached | Replacement::Redirect { next: None, .. }
        )
    }

    /// CR 510.2, 616.1: combat damage dealt to a player or permanent is
    /// dealt at once, and one redirection takes all of it: "You can't divide
    /// ... combat damage dealt by multiple creatures simultaneously"
    /// (Pariah's ruling). Leaves out of `candidates` the redirections not
    /// chosen for the damage before; whether one is still to be chosen.
    fn keep_one_redirect(&self, ev: &Proposed, candidates: &mut Vec<Candidate>) -> bool {
        let Proposed::Damage {
            target,
            combat: true,
            ..
        } = *ev
        else {
            return false;
        };
        if candidates.iter().filter(|c| Self::redirects_all(c)).count() < 2 {
            return false;
        }
        let Some(key) = self
            .combat_redirects
            .iter()
            .find(|(t, k)| *t == target && candidates.iter().any(|c| c.key == *k))
            .map(|(_, k)| *k)
        else {
            return true;
        };
        candidates.retain(|c| c.key == key || !Self::redirects_all(c));
        false
    }

    /// The `candidates` besides the `i`th, chosen to apply to a permanent
    /// entering, that are abilities of other permanents: applying it may
    /// take them off the battlefield (`add_departed`).
    fn note_others(
        &self,
        ev: &Proposed,
        candidates: &[Candidate],
        i: usize,
        others: &mut Vec<Candidate>,
    ) {
        let Proposed::ZoneChange {
            obj,
            to: Zone::Battlefield,
            ..
        } = ev
        else {
            return;
        };
        if candidates.len() < 2 {
            return;
        }
        others.extend(
            candidates
                .iter()
                .enumerate()
                .filter(|(k, c)| {
                    *k != i
                        && c.source != *obj
                        && matches!(c.key, Key::Ability { .. })
                        && self
                            .objects
                            .get(c.source)
                            .is_some_and(|o| o.zone == Zone::Battlefield)
                })
                .map(|(_, c)| c.clone()),
        );
    }

    /// Those of `others` whose source has left the battlefield as the
    /// permanent enters still apply: Rhythm of the Wild returned to hand by
    /// Rescuer Sphinx, or a creature devoured, leaves at the same time as
    /// the other enters, which still gets what it gives (Rhythm's ruling).
    fn add_departed(
        &self,
        candidates: &mut Vec<Candidate>,
        others: &mut Vec<Candidate>,
        applied: &Applied,
    ) {
        candidates.extend(others.drain(..).filter(|c| {
            !applied.contains(&c.key)
                && self
                    .objects
                    .get(c.source)
                    .is_none_or(|o| o.zone != Zone::Battlefield)
        }));
    }

    /// Dredge (CR 702.52a), asked before a draw's other replacements
    /// (`draw`), may still replace a draw one of them left or made
    /// (Thought Reflection; CR 616.1f, 616.2). Whether it did, or the
    /// player can't draw it at all ("can't draw more than one card each
    /// turn" is about each single draw, CR 121.2b).
    fn draw_prevented(&mut self, ev: &Proposed) -> bool {
        match ev {
            Proposed::Draw { player } => {
                self.cant_draw(*player) || self.dredge_cards > 0 && self.dredge(*player)
            }
            _ => false,
        }
    }

    /// CR 616.1d: a daybound card entering at night has its back face up
    /// before the other replacements look at it (Metallic Mimic naming
    /// Human misses Tavern Ruffian, who enters as a Werewolf). Whether it
    /// was turned now.
    fn back_face_first(&mut self, obj: ObjId, controller: PlayerId) -> bool {
        let Some(o) = self
            .objects
            .get(obj)
            .filter(|o| o.zone != Zone::Battlefield)
        else {
            return false;
        };
        let def = self.daybound_entering(o.def, o.card, self.daybound_lost(obj, controller));
        // A copy shows the same with its own card's back face up (CR 712.9;
        // `move_object_now`).
        if def == o.def || self.is_copy(obj) {
            return false;
        }
        self.objects[obj].def = def;
        self.cbump();
        true
    }

    /// CR 712.13a: a double-faced spell that would enter with its back face
    /// up, an instant or sorcery face, is put into its owner's graveyard
    /// instead: Invasion of Kylem entering at night as a copy of Bird
    /// Admirer, which has daybound (Mystic Reflection).
    fn sorcery_back_up(&self, ev: &Proposed) -> Option<Proposed> {
        let Proposed::ZoneChange {
            obj,
            to: Zone::Battlefield,
            controller,
            ..
        } = *ev
        else {
            return None;
        };
        if self.desig.day_night != crate::state::DayNight::Night {
            return None;
        }
        let o = self.objects.get(obj)?;
        if o.zone != Zone::Stack
            || !self.is_copy(obj)
            || self.pool.permanent_back(o.card).is_some()
            || self.daybound_entering(o.def, o.card, self.daybound_lost(obj, controller)) == o.def
        {
            return None;
        }
        Some(Proposed::ZoneChange {
            obj,
            to: Zone::Graveyard,
            to_top: true,
            controller: o.owner,
            enter: Enter::default(),
        })
    }

    /// CR 614.12, 616.1: a permanent's own "As this enters, choose a
    /// creature type" applied before the other replacements look at it,
    /// when its own static abilities read the choice ("This creature is
    /// the chosen type in addition to its other types.", Roaming Throne):
    /// Metallic Mimic set to Bear then sees a Bear entering. The zone
    /// change uses the answer (`GameState::entering_chosen`). Whether it
    /// was chosen now.
    #[cold]
    #[inline(never)]
    fn choose_entering_early(&mut self, obj: ObjId, controller: PlayerId) -> bool {
        let Some(o) = self.objects.get(obj) else {
            return false;
        };
        if o.zone == Zone::Battlefield
            || !self.flags_of(o).has_type_statics()
            || self.entering_chosen.is_some_and(|(x, _)| x == obj)
        {
            return false;
        }
        let def = o.def;
        // A chosen creature type or color only adds to what it is; a land
        // type set by the choice would take away the rules-text
        // replacements it enters with (CR 305.7; Multiversal Passage's
        // "enters tapped unless you pay 2 life"), so that one waits for
        // the zone change.
        let Some(
            k @ (crate::card::ChoiceKind::CreatureType { .. }
            | crate::card::ChoiceKind::CreatureTypeIn { .. }
            | crate::card::ChoiceKind::Color { .. }),
        ) = self.pool.get(def).enters_choice()
        else {
            return false;
        };
        if self.entering_choice_lost(obj, controller) {
            return false;
        }
        let ch = self.choose_kind(controller, k, def);
        self.entering_chosen = Some((obj, ch));
        // The replacements read it from the entering object.
        if let Some(o) = self.objects.get_mut(obj) {
            o.chosen = ch;
        }
        self.cbump();
        true
    }
}

/// A token-creation replacement found: (source definition, replacement,
/// creature tokens only, artifact tokens only, the source object).
type FoundTokenReplacement = (
    CardRef,
    Replacement,
    bool,
    (bool, Option<crate::card::TokenKind>),
    ObjId,
);

impl GameState {
    /// The tokens to create when `n` tokens of `def` would be created under
    /// `p`'s control (CR 111.1, 614.1a): "twice that many of those tokens"
    /// (Parallel Lives), "those tokens plus a 1/1 green Frog creature
    /// token" (Quina). One event per effect: each applicable static
    /// ability of a permanent `p` controls applies once. Of the orders the
    /// player may choose (CR 616.1), the added tokens come first, so a
    /// doubling effect doubles them too.
    /// Count a coin-flipping instruction of `p`'s (`TurnEvent::CoinFlips`)
    /// and say whether its coins come up heads and are won: "The first
    /// time you flip one or more coins each turn, those coins come up
    /// heads and you win those flips." (Edgar, King of Figaro; CR 705,
    /// 614.1a), only `p`'s first such instruction of the turn, even one
    /// before the replacement's source arrived.
    pub(super) fn first_flips_won(&mut self, p: PlayerId) -> bool {
        let first =
            self.turn_log.tally[crate::card::TurnEvent::CoinFlips as usize][p.index().min(3)] == 0;
        self.log_event(crate::card::TurnEvent::CoinFlips, p, 1);
        if !first || self.replacement_sources == 0 {
            return false;
        }
        let granted = self.grant_sources > 0;
        self.battlefield.iter().any(|id| {
            let o = &self.objects[*id];
            o.controller == p
                && (granted || self.flags_of(o).has_replacements())
                && self.characteristics(*id).is_some_and(|c| {
                    c.abilities.iter().any(|a| {
                        matches!(
                            self.pool.ability(*a),
                            AbilityDef::Replacement(ReplacementAbility {
                                replaces: Replaces::FlipCoins,
                                replacement: Replacement::WinFirstFlips,
                                ..
                            })
                        )
                    })
                })
        })
    }

    /// Whether extra turns are skipped instead of begun ("If a player
    /// would begin an extra turn, that player skips that turn instead.",
    /// Ugin's Nexus).
    pub(super) fn extra_turns_skipped(&self, p: PlayerId) -> bool {
        if self.replacement_sources == 0 {
            return false;
        }
        let granted = self.grant_sources > 0;
        self.battlefield.iter().any(|id| {
            let o = &self.objects[*id];
            (granted || self.flags_of(o).has_replacements())
                && self.characteristics(*id).is_some_and(|c| {
                    c.abilities.iter().any(|a| {
                        matches!(
                            self.pool.ability(*a),
                            AbilityDef::Replacement(ReplacementAbility {
                                replaces: Replaces::BeginExtraTurn { whose },
                                ..
                            }) if who_ok(*whose, o.controller, p)
                        )
                    })
                })
        })
    }

    /// How many times each proliferation of `p`'s happens (CR 701.27,
    /// 614.1a): twice for each "If you would proliferate, proliferate
    /// twice instead." (Tekuthal, Inquiry Dominus) `p` controls.
    pub(super) fn proliferate_factor(&self, p: PlayerId) -> u32 {
        if self.replacement_sources == 0 {
            return 1;
        }
        let granted = self.grant_sources > 0;
        let mut factor = 1u32;
        for id in &self.battlefield {
            let o = &self.objects[*id];
            if o.controller != p || (!granted && !self.flags_of(o).has_replacements()) {
                continue;
            }
            let Some(c) = self.characteristics(*id) else {
                continue;
            };
            for a in &c.abilities {
                if matches!(
                    self.pool.ability(*a),
                    AbilityDef::Replacement(ReplacementAbility {
                        replaces: Replaces::Proliferate,
                        replacement: Replacement::Double,
                        ..
                    })
                ) {
                    factor = factor.saturating_mul(2).min(1 << 10);
                }
            }
        }
        factor
    }

    /// One coin `p` flips (CR 705): heads (or a won call) half the time.
    /// "If you would flip a coin, instead flip two coins and ignore one."
    /// (Krark's Thumb): each such ability `p` controls doubles the coins
    /// flipped, and `p` chooses which to keep when they differ (CR 705.3:
    /// `YouMay` naming the Thumb, `Accept` keeping heads or the won flip,
    /// `Decline` tails or the lost one).
    pub(super) fn flip_one_coin(&mut self, p: PlayerId) -> bool {
        let thumbs = if self.replacement_sources == 0 {
            0
        } else {
            let granted = self.grant_sources > 0;
            self.battlefield
                .iter()
                .filter(|id| {
                    let o = &self.objects[**id];
                    o.controller == p && (granted || self.flags_of(o).has_replacements())
                })
                .map(|id| {
                    self.characteristics(*id).map_or(0, |c| {
                        c.abilities
                            .iter()
                            .filter(|a| {
                                matches!(
                                    self.pool.ability(**a),
                                    AbilityDef::Replacement(ReplacementAbility {
                                        replaces: Replaces::FlipCoins,
                                        replacement: Replacement::FlipTwoIgnoreOne,
                                        ..
                                    })
                                )
                            })
                            .count()
                    })
                })
                .sum::<usize>()
        };
        let coins = 1u32 << thumbs.min(10);
        let (mut heads, mut tails) = (false, false);
        for _ in 0..coins {
            if rand::Rng::random_bool(&mut self.rng, 0.5) {
                heads = true;
            } else {
                tails = true;
            }
        }
        if heads && tails {
            let def = self
                .battlefield
                .iter()
                .find(|id| {
                    self.objects[**id].controller == p
                        && self.characteristics(**id).is_some_and(|c| {
                            c.abilities.iter().any(|a| {
                                matches!(
                                    self.pool.ability(*a),
                                    AbilityDef::Replacement(ReplacementAbility {
                                        replacement: Replacement::FlipTwoIgnoreOne,
                                        ..
                                    })
                                )
                            })
                        })
                })
                .map(|id| self.objects[*id].def);
            if let Some(def) = def {
                let options = vec![Choice::Accept, Choice::Decline];
                return options.get(self.choose_mid(
                    p,
                    DecisionKind::YouMay { def },
                    options.clone(),
                )) == Some(&Choice::Accept);
            }
        }
        heads
    }

    pub(super) fn tokens_to_create(
        &mut self,
        p: PlayerId,
        def: CardRef,
        n: u32,
    ) -> SmallVec<[(CardRef, u32); 2]> {
        self.copies_to_create(p, def, None, n)
    }

    /// `tokens_to_create` for copies of `def` with the copy exceptions of
    /// `except`: "it's an artifact in addition to its other types" makes
    /// them artifact tokens (CR 707.9b).
    #[allow(clippy::too_many_lines)] // one arm per kind of replacement
    pub(super) fn copies_to_create(
        &mut self,
        p: PlayerId,
        def: CardRef,
        except: Option<CardRef>,
        n: u32,
    ) -> SmallVec<[(CardRef, u32); 2]> {
        let mut out: SmallVec<[(CardRef, u32); 2]> = smallvec![(def, n)];
        self.token_copy_host = None;
        if n == 0 {
            return out;
        }
        // "The first time you would create one or more tokens each turn"
        // (`Replacement::CopiesOfAttached`).
        let first = self.turn_log.tally[crate::card::TurnEvent::TokenEvents as usize]
            [p.index().min(3)]
            == 0;
        self.log_event(crate::card::TurnEvent::TokenEvents, p, 1);
        if self.replacement_sources == 0 && self.replacements.is_empty() {
            return out;
        }
        // (source, replacement, creature tokens only, artifact tokens only,
        // the source object)
        let mut found: SmallVec<[FoundTokenReplacement; 2]> = SmallVec::new();
        let granted = self.grant_sources > 0;
        if self.replacement_sources > 0 {
            for id in &self.battlefield {
                let o = &self.objects[*id];
                if !granted && !self.flags_of(o).has_replacements() {
                    continue;
                }
                let Some(c) = self.characteristics(*id) else {
                    continue;
                };
                for ability in c.abilities.iter().copied() {
                    if let AbilityDef::Replacement(ReplacementAbility {
                        replaces:
                            Replaces::CreateTokens {
                                creature,
                                artifact,
                                kind,
                                any,
                                ..
                            },
                        replacement,
                        ..
                    }) = self.pool.ability(ability)
                        && (*any || o.controller == p)
                    {
                        found.push((o.def, *replacement, *creature, (*artifact, *kind), *id));
                    }
                }
            }
        }
        // "Until end of turn, if one or more tokens would be created under
        // your control, twice that many of those tokens are created
        // instead." (Kaya, Geist Hunter): an effect a resolved spell or
        // ability created (CR 614.3), its controller's.
        for e in &self.replacements {
            if e.controller != p {
                continue;
            }
            if let Replaces::CreateTokens {
                creature,
                artifact,
                kind,
                ..
            } = e.ability.replaces
                && !matches!(e.ability.replacement, Replacement::CopiesOfAttached { .. })
                && let Some(source) = e.source
            {
                found.push((
                    e.def,
                    e.ability.replacement,
                    creature,
                    (artifact, kind),
                    source,
                ));
            }
        }
        if found.is_empty() {
            return out;
        }
        let copied = except
            .map(|x| self.printed_with_except(def, Some(x), crate::state::TokenSize::PRINTED));
        let covers = |state: &GameState,
                      d: CardRef,
                      creature: bool,
                      kind: (bool, Option<crate::card::TokenKind>)| {
            let (artifact, kind) = kind;
            if let Some(c) = &copied
                && d == def
            {
                return (!creature || c.is_creature())
                    && (!artifact || c.types.contains(crate::card::CardType::Artifact))
                    && kind.is_none_or(|k| {
                        c.subtypes
                            .iter()
                            .any(|s| state.pool.subtype_name(*s) == k.name())
                    });
            }
            let def = state.pool.get(d);
            (!creature || def.types.contains(crate::card::CardType::Creature))
                && (!artifact || def.types.contains(crate::card::CardType::Artifact))
                && kind.is_none_or(|k| def.subtypes.iter().any(|s| &**s == k.name()))
        };
        if !found
            .iter()
            .any(|(_, _, c, a, _)| covers(self, def, *c, *a))
        {
            return out;
        }
        // CR 616.1: the creating player chooses which applies next, of
        // those that apply to the event as it now is; each applies once.
        // The first option (the default): tokens instead of others first,
        // then added tokens, then doubling.
        found.sort_by_key(|(_, r, _, _, _)| match r {
            Replacement::TokensInstead { .. }
            | Replacement::TokensInsteadChoice { .. }
            | Replacement::CopiesOfAttached { .. } => 0,
            Replacement::Double | Replacement::Triple => 2,
            _ => 1,
        });
        loop {
            let live: SmallVec<[usize; 2]> = found
                .iter()
                .enumerate()
                .filter(|(_, (_, _, creature, artifact, _))| {
                    out.iter()
                        .any(|(d, k)| *k > 0 && covers(self, *d, *creature, *artifact))
                })
                .map(|(i, _)| i)
                .collect();
            let Some(&head) = live.first() else {
                break;
            };
            // Two of one kind (two Doubling Seasons) give one result in
            // either order: not asked.
            let pick = if live.iter().any(|i| found[*i].1 != found[head].1) {
                let options = live
                    .iter()
                    .enumerate()
                    .map(|(index, i)| Choice::Replacement {
                        index,
                        def: found[*i].0,
                    })
                    .collect();
                let k = self.choose_mid(p, DecisionKind::ChooseReplacement, options);
                live.get(k).copied().unwrap_or(head)
            } else {
                head
            };
            let (by, r, creature, artifact, source) = found.remove(pick);
            let total: u32 = out
                .iter()
                .filter(|(d, _)| covers(self, *d, creature, artifact))
                .map(|(_, k)| *k)
                .sum();
            match r {
                Replacement::Double | Replacement::Triple => {
                    let by = if r == Replacement::Triple { 3 } else { 2 };
                    for (d, k) in &mut out {
                        if covers(self, *d, creature, artifact) {
                            *k = k.saturating_mul(by);
                        }
                    }
                }
                Replacement::PlusToken { token, that_many } => {
                    out.push((token, if that_many { total } else { 1 }));
                }
                Replacement::TokensInstead { token } => {
                    for (d, _) in &mut out {
                        if covers(self, *d, creature, artifact) {
                            *d = token;
                        }
                    }
                }
                // "you may instead create that many 2/2 ... tokens ... or
                // that many 3/1 ... tokens" (Jinnie Fay): all of them become
                // the kind chosen, that many altogether (CR 614.1a).
                Replacement::TokensInsteadChoice { tokens } => {
                    if self.choose_mid(
                        p,
                        DecisionKind::YouMay { def: by },
                        vec![Choice::Accept, Choice::Decline],
                    ) != 0
                    {
                        continue;
                    }
                    let k = self.choose_mid(
                        p,
                        DecisionKind::ChooseOption { def: by },
                        vec![Choice::Mode(0), Choice::Mode(1)],
                    );
                    let token = tokens.get(k).copied().unwrap_or(tokens[0]);
                    out.retain(|(d, _)| !covers(self, *d, creature, artifact));
                    out.push((token, total));
                }
                // "If you would create a Clue, Food, or Treasure token,
                // instead create one of each." (Academy Manufactor): that
                // many of each kind (so a second one makes three times as
                // many of each).
                Replacement::OneOfEach { tokens } => {
                    let pool = &self.pool;
                    let of_kind = |d: CardRef| {
                        let subs = &pool.get(d).subtypes;
                        // "except it's a Treasure artifact".
                        let copied = copied.as_ref().filter(|_| d == def);
                        tokens.iter().any(|t| {
                            pool.get(*t).subtypes.iter().any(|s| {
                                copied.map_or_else(
                                    || subs.contains(s),
                                    |c| c.subtypes.iter().any(|k| pool.subtype_name(*k) == &**s),
                                )
                            })
                        })
                    };
                    let n: u32 = out
                        .iter()
                        .filter(|(d, _)| of_kind(*d))
                        .map(|(_, k)| *k)
                        .fold(0, u32::saturating_add);
                    if n == 0 {
                        continue;
                    }
                    out.retain(|(d, _)| !of_kind(*d));
                    for t in tokens {
                        out.push((t, n));
                    }
                }
                // "you may instead create that many tokens that are copies
                // of enchanted permanent": copies of its copiable values
                // (CR 707.2), its copy exceptions and size too (CR
                // 707.9b), made from it (`GameState::token_copy_host`).
                Replacement::CopiesOfAttached { creature: needs } => {
                    let Some(host) = self.objects[source]
                        .attached_to
                        .filter(|h| {
                            self.objects
                                .get(*h)
                                .is_some_and(|o| o.zone == Zone::Battlefield)
                        })
                        .filter(|h| {
                            !needs || self.characteristics(*h).is_some_and(|c| c.is_creature())
                        })
                    else {
                        continue;
                    };
                    if !first
                        || self.choose_mid(
                            p,
                            DecisionKind::YouMay { def: by },
                            vec![Choice::Accept, Choice::Decline],
                        ) != 0
                    {
                        continue;
                    }
                    let copy = self.objects[host].def;
                    for (d, _) in &mut out {
                        *d = copy;
                    }
                    self.token_copy_host = Some((copy, host));
                }
                _ => continue,
            }
            self.emit(Event::Replaced { by });
        }
        out
    }

    /// Under whose control `obj` would enter instead of `controller`'s, by
    /// "it enters under your control instead" effects (Gather Specimens),
    /// each applied once: for what is chosen before the event is proposed,
    /// which applies them itself.
    pub(super) fn enters_under(&self, obj: ObjId, controller: PlayerId) -> PlayerId {
        let mut applied = Applied::new();
        let mut controller = controller;
        loop {
            let ev = Proposed::ZoneChange {
                obj,
                to: Zone::Battlefield,
                to_top: true,
                controller,
                enter: Enter::default(),
            };
            let candidates = self.candidates(&ev, &applied);
            let Some(c) = candidates
                .iter()
                .find(|c| c.ability.replacement == Replacement::EnterUnderYou)
            else {
                return controller;
            };
            applied.push(c.key);
            controller = c.controller;
        }
    }

    /// Whether the copy exception of `except` has the permanent enter with X
    /// counters.
    fn excepts_with_x(&self, except: CardRef) -> bool {
        self.pool.get(except).copy_except.as_ref().is_some_and(|x| {
            x.abilities.iter().any(|a| {
                matches!(a, AbilityDef::Replacement(r)
                if matches!(r.replacement, Replacement::EnterWithCounters {
                    n: crate::card::Num::X,
                    ..
                }))
            })
        })
    }

    /// Every replacement or prevention effect that applies to `ev` and has
    /// not yet applied, in a stable order: battlefield statics, the
    /// entering permanent's own, then stored effects.
    #[allow(clippy::too_many_lines)] // one block per place effects come from
    /// Whether counters of `kind` can't be put on `obj`: it has "can't
    /// have counters put on it" (Solemnity), or a replacement prevents
    /// such counters (Melira's "can't have -1/-1 counters put on them").
    /// A cost of putting them can't be paid (CR 118.3: Devoted Druid
    /// under Melira).
    pub(super) fn counters_denied(&self, obj: ObjId, kind: CounterKind) -> bool {
        if self.counter_deniers > 0
            && self
                .characteristics(obj)
                .is_some_and(|c| c.has(Keyword::CantHaveCounters))
        {
            return true;
        }
        if self.replacement_sources == 0 {
            return false;
        }
        let ev = Proposed::AddCounters { obj, kind, n: 1 };
        self.candidates(&ev, &Applied::default())
            .iter()
            .any(|c| matches!(c.ability.replacement, Replacement::Prevent))
    }

    /// Whether `obj`, sacrificed or discarded by its owner `p`, would be a
    /// card in `p`'s graveyard: no token, another player's card, or one a
    /// replacement effect may send elsewhere (madness, Rest in Peace).
    pub(super) fn reaches_graveyard(&self, p: PlayerId, obj: ObjId) -> bool {
        let Some(o) = self.objects.get(obj) else {
            return false;
        };
        let ev = Proposed::ZoneChange {
            obj,
            to: Zone::Graveyard,
            to_top: true,
            controller: p,
            enter: Enter::default(),
        };
        o.kind == crate::state::ObjKind::Card
            && o.owner == p
            && !self.has_graveyard_exile(o)
            && !(o.zone == Zone::Battlefield
                && (o.exile_on_leave() || o.counters(CounterKind::Finality) > 0))
            && !(o.zone == Zone::Hand
                && (self.pool.get(o.def).madness.is_some() || self.granted_madness(obj)))
            && self.candidates(&ev, &Applied::default()).is_empty()
    }

    /// Whether another permanent's replacement effect (umbra armor) would
    /// apply to an effect, or a state-based action (`by_rule`), destroying
    /// `id`.
    pub(super) fn destruction_replaced_by_another(
        &self,
        id: ObjId,
        regenerate: bool,
        by_rule: bool,
    ) -> bool {
        let ev = Proposed::Destroy {
            obj: id,
            regenerate,
            by_rule,
        };
        self.candidates(&ev, &Applied::default())
            .iter()
            .any(|c| matches!(c.key, Key::Ability { source, .. } if source != id))
    }

    /// Whether a card whose static abilities work from the graveyard has
    /// left it for the battlefield in the event now being carried out
    /// (`GameState::entered_together`).
    fn graveyard_static_entering(&self) -> bool {
        self.held_enters.iter().flatten().any(|e| {
            matches!(e, Event::ZoneChange { def, from: Zone::Graveyard, .. }
                if self.pool.get(*def).graveyard_statics)
        })
    }

    /// The replacement abilities of cards in graveyards that apply to `ev`:
    /// one whose condition asks for the graveyard works there, its owner's
    /// (CR 113.6b).
    #[cold]
    #[inline(never)]
    fn graveyard_candidates(&self, ev: &Proposed) -> Vec<Candidate> {
        let mut out = Vec::new();
        for p in 0..self.num_players() {
            let p = PlayerId(u8::try_from(p).unwrap_or(0));
            for id in &self.player(p).graveyard {
                let o = &self.objects[*id];
                if !self.pool.get(o.def).graveyard_statics {
                    continue;
                }
                let Some(c) = self.characteristics(*id) else {
                    continue;
                };
                for ability in c.abilities.iter().copied() {
                    let AbilityDef::Replacement(r) = self.pool.ability(ability) else {
                        continue;
                    };
                    if r.condition.is_none() {
                        continue;
                    }
                    let key = Key::Ability {
                        source: *id,
                        ability,
                    };
                    if self.applies(r, ev, *id, o.owner, Lock::default()) {
                        out.push(Candidate {
                            key,
                            def: o.def,
                            source: *id,
                            controller: o.owner,
                            ability: r.clone(),
                        });
                    }
                }
            }
        }
        out
    }

    #[allow(clippy::too_many_lines)] // one block per place a replacement can come from
    fn candidates(&self, ev: &Proposed, applied: &Applied) -> Vec<Candidate> {
        let mut out = Vec::new();
        if self.replacement_sources > 0 {
            // A permanent may have a replacement ability granted to it
            // (absorb from Lymph Sliver).
            let granted = self.grant_sources > 0;
            // CR 614.12: a permanent entering at the same time isn't on
            // the battlefield yet for this one (Grumgully, Essence of the
            // Wild, Thalia, Heretic Cathar returned by Living End with
            // the others).
            let together = matches!(
                ev,
                Proposed::ZoneChange {
                    to: Zone::Battlefield,
                    ..
                }
            ) && self.entering_together();
            for id in &self.battlefield {
                let o = &self.objects[*id];
                if !granted && !self.flags_of(o).has_replacements() {
                    continue;
                }
                if together && self.entered_together(*id) {
                    continue;
                }
                let Some(c) = self.characteristics(*id) else {
                    continue;
                };
                for ability in c.abilities.iter().copied() {
                    let AbilityDef::Replacement(r) = self.pool.ability(ability) else {
                        continue;
                    };
                    let key = Key::Ability {
                        source: *id,
                        ability,
                    };
                    if applied.contains(&key)
                        || (!self.replacing_draw.is_empty()
                            && matches!(ev, Proposed::Draw { .. })
                            && self.replacing_draw.contains(&(*id, ability)))
                    {
                        continue;
                    }
                    if self.applies(r, ev, *id, o.controller, Lock::default()) {
                        out.push(Candidate {
                            key,
                            def: o.def,
                            source: *id,
                            controller: o.controller,
                            ability: r.clone(),
                        });
                    }
                }
            }
        }
        // "As long as this creature is in your graveyard, ..." (Dearly
        // Departed; CR 113.6b).
        if matches!(
            ev,
            Proposed::ZoneChange {
                to: Zone::Battlefield,
                ..
            }
        ) && self.graveyard_static_entering()
        {
            // One that left the graveyard to enter at the same time was
            // there just before the event (CR 614.12).
            let mut before = self.clone();
            let back = before.rewind_entering();
            let mut found = before.graveyard_candidates(ev);
            for c in &mut found {
                if let Some((_, was)) = back.iter().find(|(new, _)| *new == c.source) {
                    if let Key::Ability { source, .. } = &mut c.key {
                        *source = *was;
                    }
                    c.source = *was;
                }
            }
            out.extend(found.into_iter().filter(|c| !applied.contains(&c.key)));
        } else if self.graveyard_static_cards > 0 {
            let found = self.graveyard_candidates(ev);
            out.extend(found.into_iter().filter(|c| !applied.contains(&c.key)));
        }
        // CR 603.10a, 616.1: permanents leaving the battlefield at once
        // leave as one event, so a "would die" effect of one that has
        // already gone in this batch still applies to the others
        // (Kalitas, Traitor of Ghet destroyed by Damnation with the
        // creatures it exiles; Anafenza, the Foremost and the creature
        // blocking her).
        if let Some(lb) = &self.lookback
            && let Proposed::ZoneChange {
                obj,
                to: Zone::Graveyard,
                ..
            } = ev
            && self
                .objects
                .get(*obj)
                .is_some_and(|o| o.zone == Zone::Battlefield)
        {
            for l in lb {
                // "If this permanent would be put into a graveyard" granted
                // by one that has gone (Pulmonic Sliver's ruling: it
                // applies to any Slivers that would die with it).
                if l.id == *obj {
                    for ability in l.characteristics.abilities.iter().copied() {
                        let AbilityDef::Replacement(r) = self.pool.ability(ability) else {
                            continue;
                        };
                        let key = Key::Ability {
                            source: l.id,
                            ability,
                        };
                        if matches!(r.replaces, Replaces::ThisToGraveyard)
                            && !applied.contains(&key)
                            && !out.iter().any(|c: &Candidate| c.key == key)
                        {
                            out.push(Candidate {
                                key,
                                def: l.characteristics.def,
                                source: l.id,
                                controller: l.controller,
                                ability: r.clone(),
                            });
                        }
                    }
                }
                if self
                    .objects
                    .get(l.id)
                    .is_some_and(|o| o.zone == Zone::Battlefield)
                {
                    continue;
                }
                for ability in l.characteristics.abilities.iter().copied() {
                    let AbilityDef::Replacement(r) = self.pool.ability(ability) else {
                        continue;
                    };
                    if !matches!(
                        r.replaces,
                        Replaces::Dies { .. }
                            | Replaces::ToGraveyard { .. }
                            | Replaces::FilteredToGraveyard { .. }
                    ) {
                        continue;
                    }
                    let key = Key::Ability {
                        source: l.id,
                        ability,
                    };
                    if !applied.contains(&key)
                        && self.applies(r, ev, l.id, l.controller, Lock::default())
                    {
                        out.push(Candidate {
                            key,
                            def: l.characteristics.def,
                            source: l.id,
                            controller: l.controller,
                            ability: r.clone(),
                        });
                    }
                }
            }
        }
        // An emblem's replacement abilities (CR 114.4: "You get an emblem
        // with 'If a source would deal damage to you ..., prevent all but
        // 1 of that damage.'", Ajani Steadfast); counted in
        // `replacement_sources` by `create_emblem`.
        if self.replacement_sources > 0 && !self.emblems.is_empty() {
            for id in &self.emblems {
                let o = &self.objects[*id];
                if !self.flags_of(o).has_replacements() {
                    continue;
                }
                for ability in self.pool.get(o.def).ability_ids.iter().copied() {
                    let AbilityDef::Replacement(r) = self.pool.ability(ability) else {
                        continue;
                    };
                    let key = Key::Ability {
                        source: *id,
                        ability,
                    };
                    if !applied.contains(&key)
                        && self.applies(r, ev, *id, o.controller, Lock::default())
                    {
                        out.push(Candidate {
                            key,
                            def: o.def,
                            source: *id,
                            controller: o.controller,
                            ability: r.clone(),
                        });
                    }
                }
            }
        }
        // CR 614.1c: how the permanent itself enters, judged as it would
        // exist on the battlefield (CR 614.12): under Humility a Phantom
        // Tiger has no "enters with" ability, under Blood Moon a Guildgate
        // does not enter tapped. The printed flag gates the look-ahead.
        if let Proposed::ZoneChange {
            obj,
            to: Zone::Battlefield,
            controller,
            ..
        } = ev
            && let Some(o) = self.objects.get(*obj)
        {
            // A copy exception's "enters with" too (Altered Ego: "except
            // it enters with X additional +1/+1 counters on it").
            if self
                .flags_of(o)
                .has(crate::card::DefFlags::MODIFIES_ENTERING_FLAG)
            {
                let c = crate::layers::compute_entering(self, *obj, *controller);
                for ability in c.abilities.iter().copied() {
                    let AbilityDef::Replacement(r) = self.pool.ability(ability) else {
                        continue;
                    };
                    // "If one or more +1/+1 counters would be put on Mowu"
                    // counts those it enters with (CR 122.6).
                    let on_itself = r.replaces.counters_on_this();
                    if !(matches!(r.replaces, Replaces::Enters)
                        || on_itself && self.applies(r, ev, *obj, *controller, Lock::default()))
                    {
                        continue;
                    }
                    // "If this creature was kicked, it enters with ..."
                    // (Myriad Construct): the condition, judged for the
                    // entering object.
                    if let Some(k) = r.condition
                        && !self.enter_condition(k, *controller, *obj)
                    {
                        continue;
                    }
                    let key = Key::Ability {
                        source: *obj,
                        ability,
                    };
                    if !applied.contains(&key) {
                        out.push(Candidate {
                            key,
                            def: o.def,
                            source: *obj,
                            controller: *controller,
                            ability: r.clone(),
                        });
                    }
                }
            }
        }
        // CR 113.6b: "if this card would be put into a graveyard from
        // anywhere" works off the battlefield too (on it, it was found
        // above).
        if let Proposed::ZoneChange {
            obj,
            to: Zone::Graveyard,
            ..
        } = ev
            && let Some(o) = self.objects.get(*obj)
            && o.zone != Zone::Battlefield
            && self.flags_of(o).has_replacements()
            && let Some(c) = self.characteristics(*obj)
        {
            for ability in c.abilities.iter().copied() {
                let AbilityDef::Replacement(r) = self.pool.ability(ability) else {
                    continue;
                };
                let key = Key::Ability {
                    source: *obj,
                    ability,
                };
                if matches!(r.replaces, Replaces::ThisToGraveyard) && !applied.contains(&key) {
                    out.push(Candidate {
                        key,
                        def: o.def,
                        source: *obj,
                        controller: o.owner,
                        ability: r.clone(),
                    });
                }
            }
        }
        for (i, e) in self.replacements.iter().enumerate() {
            let key = Key::Stored(i);
            if applied.contains(&key) {
                continue;
            }
            // An exhausted shield prevents nothing more (CR 615.7); a used
            // regeneration shield is gone (CR 701.15a); so is a redirection
            // of the next N damage once N have been redirected.
            if matches!(
                e.ability.replacement,
                Replacement::PreventNext(_)
                    | Replacement::PreventNextTime
                    | Replacement::PreventHalfDownNextTime
                    | Replacement::DestroyNextTime
                    | Replacement::Regenerate
                    | Replacement::Redirect { next: Some(_), .. }
            ) && e.remaining == 0
                // The rest of the damage dealt at once with what used up a
                // "next time" shield is the same time (CR 510.2).
                && !self.next_time_batch.contains(&e.timestamp)
            {
                continue;
            }
            // "The next time you would draw a card this turn" (Words of
            // Wilding): one draw only.
            if matches!(e.ability.replaces, Replaces::Draw { next: true, .. }) && e.remaining == 0 {
                continue;
            }
            // "The next time ... enter": used by an earlier event (CR
            // 614.1c).
            if e.next_batch && e.remaining == 0 && e.used_in != Some(self.batch_from) {
                continue;
            }
            let source = e.source.unwrap_or_default();
            let lock = Lock {
                target: e.target,
                chosen: e.chosen,
            };
            if self.applies(&e.ability, ev, source, e.controller, lock) {
                out.push(Candidate {
                    key,
                    def: e.def,
                    source,
                    controller: e.controller,
                    ability: e.ability.clone(),
                });
            }
        }
        // Riot a spell gained from the mana spent on it (Domri, Chaos
        // Bringer): each instance applies by itself (CR 702.136b), unless
        // the creature would lose its abilities to a later effect.
        if let Some(rare) = &self.rare
            && let Proposed::ZoneChange {
                obj,
                to: Zone::Battlefield,
                controller,
                ..
            } = *ev
        {
            for (i, (_, at)) in rare.riots.iter().enumerate().filter(|(_, r)| r.0 == obj) {
                let key = Key::Riot(i);
                if applied.contains(&key)
                    || crate::layers::entering_loses_granted(self, obj, controller, *at)
                {
                    continue;
                }
                out.push(Candidate {
                    key,
                    def: self.objects[obj].def,
                    source: obj,
                    controller,
                    ability: ReplacementAbility {
                        replaces: Replaces::Enters,
                        replacement: Replacement::EnterWithCountersMay {
                            kind: CounterKind::PlusOnePlusOne,
                            n: 1,
                            haste: true,
                        },
                        then: Vec::new(),
                        condition: None,
                        joined: false,
                        may: false,
                    },
                });
            }
        }
        // CR 702.150a, 616.1: compleated is a replacement effect, ordered
        // with others on the loyalty counters (Doubling Season).
        if let Some(obj) = self.compleated_entering(ev)
            && !applied.contains(&Key::Compleated)
            && let Some(o) = self.objects.get(obj)
        {
            out.insert(
                0,
                Candidate {
                    key: Key::Compleated,
                    def: o.def,
                    source: obj,
                    controller: o.controller,
                    ability: ReplacementAbility {
                        replaces: Replaces::Enters,
                        replacement: Replacement::MinusOne,
                        then: Vec::new(),
                        condition: None,
                        joined: false,
                        may: false,
                    },
                },
            );
        }
        // CR 616.1: the exile it brings itself, the first option; alone, it
        // happens in the zone change (`move_object_now`).
        if let Proposed::ZoneChange {
            obj,
            to: Zone::Graveyard,
            enter,
            ..
        } = ev
            && !out.is_empty()
            && !enter.component
            && !applied.contains(&Key::OwnExile)
            && let Some(o) = self.objects.get(*obj)
            && (self.own_exile(o)
                && (o.zone == Zone::Battlefield
                    && (o.counters(CounterKind::Finality) > 0 || o.exile_on_leave())
                    || !self.graveyard_exile_lost(*obj))
                || self.gained_exile_on_leave(*obj))
        {
            out.insert(
                0,
                Candidate {
                    key: Key::OwnExile,
                    def: o.def,
                    source: *obj,
                    controller: o.controller,
                    ability: ReplacementAbility {
                        replaces: Replaces::ThisToGraveyard,
                        replacement: Replacement::Instead(Zone::Exile),
                        then: Vec::new(),
                        condition: None,
                        joined: false,
                        may: false,
                    },
                },
            );
        }
        // The discarded card's own, the first option.
        if let Proposed::ZoneChange {
            obj,
            to: Zone::Graveyard,
            controller,
            enter,
            ..
        } = ev
            && enter.discard_enters
            && !applied.contains(&Key::DiscardEnters)
            && let Some(o) = self.objects.get(*obj)
        {
            out.insert(
                0,
                Candidate {
                    key: Key::DiscardEnters,
                    def: o.def,
                    source: *obj,
                    controller: *controller,
                    ability: ReplacementAbility {
                        replaces: Replaces::ThisToGraveyard,
                        replacement: Replacement::Instead(Zone::Battlefield),
                        then: Vec::new(),
                        condition: None,
                        joined: false,
                        may: false,
                    },
                },
            );
        }
        // CR 616.1: the resolving spell's own ways, the first options.
        if let Proposed::ZoneChange {
            obj,
            to: Zone::Graveyard,
            enter,
            ..
        } = ev
            && enter.own_ways != 0
            && !applied.iter().any(|k| matches!(k, Key::Own(_)))
            && let Some(o) = self.objects.get(*obj)
        {
            let own = OwnWay::ALL
                .into_iter()
                .filter(|w| enter.own_ways & w.bit() != 0)
                .map(|w| Candidate {
                    key: Key::Own(w),
                    // Feather's name, for its effect.
                    def: self
                        .later_source(*obj)
                        .filter(|_| w == OwnWay::Later)
                        .unwrap_or(o.def),
                    source: *obj,
                    controller: o.controller,
                    ability: ReplacementAbility {
                        replaces: Replaces::ThisToGraveyard,
                        replacement: Replacement::Instead(match w {
                            OwnWay::Buyback => Zone::Hand,
                            OwnWay::Adventure
                                if self.pool.get(o.card).layout == crate::card::Layout::Omen =>
                            {
                                Zone::Library
                            }
                            _ => Zone::Exile,
                        }),
                        then: Vec::new(),
                        condition: None,
                        joined: false,
                        may: false,
                    },
                });
            out.splice(0..0, own.collect::<Vec<_>>());
        }
        // CR 122.1c: shield counters protect the permanent they're on.
        if let Some(obj) = Self::shield_object(ev)
            && !applied.contains(&Key::Shield(obj))
            && let Some(o) = self.objects.get(obj)
            && o.zone == Zone::Battlefield
            && (o.counters(CounterKind::Shield) > 0 || self.shield_counter_applied(ev))
        {
            out.push(Candidate {
                key: Key::Shield(obj),
                def: o.def,
                source: obj,
                controller: o.controller,
                ability: ReplacementAbility {
                    replaces: Replaces::Destroy { to: Affects::This },
                    replacement: Replacement::Prevent,
                    then: Vec::new(),
                    condition: None,
                    joined: false,
                    may: false,
                },
            });
        }
        out
    }

    /// The spell `ev` puts onto the battlefield whose compleated applies: a
    /// planeswalker for which its caster paid a Phyrexian symbol with life
    /// (CR 702.150a).
    fn compleated_entering(&self, ev: &Proposed) -> Option<ObjId> {
        if self.phyrexian_life.is_empty() {
            return None;
        }
        let Proposed::ZoneChange {
            obj,
            to: Zone::Battlefield,
            ..
        } = ev
        else {
            return None;
        };
        (self.phyrexian_life.iter().any(|(s, n)| s == obj && *n > 0)
            && self
                .objects
                .get(*obj)
                .is_some_and(|o| self.pool.get(o.def).compleated))
        .then_some(*obj)
    }

    /// Whether a shield counter has applied to the damage being dealt at
    /// once to `ev`'s permanent: that is one event (CR 122.1c, 615.13), so
    /// the rest of it is prevented too, with no other counter removed.
    fn shield_counter_applied(&self, ev: &Proposed) -> bool {
        matches!(
            ev,
            Proposed::Damage {
                target: Target::Object(id),
                ..
            } if self.shield_counter_batch.contains(id)
        )
    }

    /// The permanent a shield counter would protect from `ev`: one dealt
    /// damage, or destroyed as the result of an effect (CR 122.1c).
    fn shield_object(ev: &Proposed) -> Option<ObjId> {
        match ev {
            Proposed::Damage {
                target: Target::Object(id),
                ..
            }
            | Proposed::Destroy {
                obj: id,
                by_rule: false,
                ..
            } => Some(*id),
            _ => None,
        }
    }

    /// Whether effect `r` of `source` (controlled by `controller`, locked to
    /// `lock` if stored by a spell or ability) applies to `ev`.
    #[allow(clippy::too_many_lines)] // one arm per replaced event
    fn applies(
        &self,
        r: &ReplacementAbility,
        ev: &Proposed,
        source: ObjId,
        controller: PlayerId,
        lock: Lock,
    ) -> bool {
        let whose_ok = |w: Who, p: PlayerId| match w {
            Who::Any => true,
            Who::You => p == controller,
            Who::Opponents => p != controller,
        };
        if let Some(c) = r.condition
            && !self.condition_now(self.pool.condition(c), controller, source)
            // CR 615.13: it has applied to this event already.
            && !self.shield_batch.iter().any(|(s, a)| {
                *s == source
                    && matches!(
                        self.pool.ability(*a),
                        AbilityDef::Replacement(x) if std::ptr::eq(x, r)
                    )
            })
        {
            return false;
        }
        // Applied where their events happen (`enters_untapped` in
        // `perform`), not in the pipeline.
        if r.replacement == Replacement::EnterUntapped {
            return false;
        }
        match (&r.replaces, ev) {
            (
                Replaces::Damage { from, to, combat },
                Proposed::Damage {
                    source: src,
                    target,
                    combat: c,
                    amount,
                },
            ) => {
                combat.is_none_or(|k| k == *c)
                    && from
                        .as_ref()
                        .is_none_or(|f| self.source_is(f, *src, source, controller, lock))
                    && self.affects(to, *target, source, controller, lock)
                    // "an amount of noncombat damage less than Ojer
                    // Axonil's power" (CR 614.1a): no greater amount.
                    && match r.replacement {
                        Replacement::RaiseTo(n) => *amount < self.eval_num_of(n, source, controller),
                        _ => true,
                    }
            }
            (
                Replaces::DamageToAndBy { what, combat },
                Proposed::Damage {
                    source: src,
                    target,
                    combat: c,
                    ..
                },
            ) => {
                combat.is_none_or(|k| k == *c)
                    && (self.affects(what, *target, source, controller, lock)
                        || self.source_is(what, *src, source, controller, lock))
            }
            (Replaces::DrawByCycling, Proposed::Draw { player }) => {
                *player == controller
                    && self.resolving_cycled_card().is_some_and(|(card, types)| {
                        card != source && !types.contains(crate::card::CardType::Land)
                    })
            }
            (Replaces::GainLifeByOwn, Proposed::GainLife { player, .. }) => {
                self.effect_controller == Some(*player)
            }
            (Replaces::GainLife { whose }, Proposed::GainLife { player, .. })
            | (Replaces::LoseLife { whose }, Proposed::LoseLife { player, .. }) => {
                whose_ok(*whose, *player)
            }
            (
                Replaces::Draw {
                    whose,
                    library_empty,
                    except_first,
                    target,
                    next: _,
                },
                Proposed::Draw { player },
            ) => {
                whose_ok(*whose, *player)
                    && (target.is_none() || lock.target == Some(Target::Player(*player)))
                    && (!*library_empty || self.player(*player).library.is_empty())
                    // "except the first one you draw in each of your draw
                    // steps" (Bard, King of Dale).
                    && !(*except_first
                        && self.step == crate::turn::Step::Draw
                        && *player == self.active_player
                        && self.tallied(crate::card::TurnEvent::Drew, *player)
                            == self.drawn_before_draw_step)
            }
            (
                Replaces::ToGraveyard {
                    whose,
                    from_battlefield,
                    tokens,
                    not_yours,
                    enchanted,
                    creature,
                },
                Proposed::ZoneChange {
                    obj,
                    to: Zone::Graveyard,
                    ..
                },
            ) => self.objects.get(*obj).is_some_and(|o| {
                whose_ok(*whose, o.owner)
                    && (!*creature
                        || (o.kind == crate::state::ObjKind::Card
                            && if o.zone == Zone::Battlefield {
                                self.characteristics(*obj).is_some_and(|c| c.is_creature())
                            } else {
                                self.base_characteristics(o)
                                    .types
                                    .contains(crate::card::CardType::Creature)
                            }))
                    && (!*enchanted || self.attached_player_of(source) == Some(o.owner))
                    && (!*from_battlefield || o.zone == Zone::Battlefield)
                    && !(*not_yours && o.controller == controller)
                    // "If a card would be put into your graveyard", "into
                    // enchanted player's graveyard" (Wheel of Sun and Moon):
                    // a token or a copy of a spell isn't a card (CR 108.2).
                    && (*tokens
                        || *whose == crate::card::Who::Any && !*enchanted
                        || o.kind == crate::state::ObjKind::Card)
            }),
            (
                Replaces::ThisToGraveyard,
                Proposed::ZoneChange {
                    obj,
                    to: Zone::Graveyard,
                    ..
                },
            ) => *obj == source,
            (
                Replaces::FilteredToGraveyard { filter, objects },
                Proposed::ZoneChange {
                    obj,
                    to: Zone::Graveyard,
                    ..
                },
            ) => self.objects.get(*obj).is_some_and(|o| {
                // "a black or red permanent, spell, or card" (Sanctifier
                // en-Vec): a permanent's or a spell's color as it is now
                // (its rulings: the color in the zone it moves from).
                if *objects {
                    let chars = match o.zone {
                        Zone::Battlefield | Zone::Stack => self.characteristics(*obj),
                        _ => None,
                    }
                    .unwrap_or_else(|| self.base_characteristics(o));
                    return filter.matches(
                        *obj,
                        o.controller,
                        &chars,
                        Some(source),
                        Some(controller),
                    );
                }
                // A token isn't a card (CR 108.2).
                o.kind == crate::state::ObjKind::Card
                    && filter.matches(
                        *obj,
                        o.controller,
                        &self.base_characteristics(o),
                        Some(source),
                        Some(controller),
                    )
                    // "a card that has a cycling ability ... and it wasn't
                    // cycled" (Abandoned Sarcophagus).
                    && (!filter.status.you_own || o.owner == controller)
                    && (!filter.status.any() || self.status_ok(filter, *obj))
            }),
            (
                Replaces::PlusCounters { on, you, modular },
                Proposed::AddCounters {
                    obj,
                    kind: CounterKind::PlusOnePlusOne,
                    n,
                },
            ) => {
                *n > 0
                    && (!*modular || self.modular_putting)
                    && (!*you
                        || self
                            .effect_controller
                            .or_else(|| self.objects.get(*obj).map(|o| o.controller))
                            == Some(controller))
                    && self.filter_matches(on, *obj, source, controller)
            }
            // "If one or more counters would be put on a permanent you
            // control" (Doubling Season, Loading Zone): any kind.
            (
                Replaces::AnyCounters { on, by, kind },
                Proposed::AddCounters {
                    obj, n, kind: k, ..
                },
            ) => {
                *n > 0
                    && kind.is_none_or(|kind| kind == *k)
                    && match by {
                        crate::card::CountersBy::Any => true,
                        crate::card::CountersBy::Effect => {
                            self.effect_controller.is_some()
                                && !self.paying_cost
                                && !self.damage_counters
                        }
                        crate::card::CountersBy::You | crate::card::CountersBy::YouOrPlayers => {
                            self.effect_controller
                                .or_else(|| self.objects.get(*obj).map(|o| o.controller))
                                == Some(controller)
                        }
                        crate::card::CountersBy::OpponentsOrPlayers => self
                            .effect_controller
                            .or_else(|| self.objects.get(*obj).map(|o| o.controller))
                            .is_some_and(|p| p != controller),
                    }
                    && self.filter_matches(on, *obj, source, controller)
            }
            (
                Replaces::AnyCounters { on, kind, .. },
                Proposed::ZoneChange {
                    obj,
                    to: Zone::Battlefield,
                    controller: ctl,
                    enter,
                    ..
                },
            ) => {
                // CR 122.6: counters it enters with count as being put on
                // it, by the replacement effect that has it enter so (or
                // by its own rules: a planeswalker's loyalty).
                (kind.is_none_or(|k| k == CounterKind::PlusOnePlusOne)
                    && Self::tribute_covered(&r.replaces, controller, enter)
                    || match kind {
                        // One kind only (Lt. Cmdr. Geordi La Forge): the
                        // counters a replacement has it enter with.
                        Some(k) => {
                            enter.slots().flatten().any(|(c, n)| c == *k && n > 0)
                                || self
                                    .objects
                                    .get(*obj)
                                    .is_some_and(|o| self.enters_with_own_counters_of(o.def, *k))
                                    && !self.own_counters_lost(*obj, *ctl)
                        }
                        None => {
                            enter.slots().flatten().any(|(_, n)| n > 0)
                                || self
                                    .objects
                                    .get(*obj)
                                    .is_some_and(|o| self.enters_with_own_counters(o.def))
                                    && !self.own_counters_lost(*obj, *ctl)
                        }
                    } && Self::covers_putter(
                        &r.replaces,
                        controller,
                        *ctl, // CR 122.6a
                    ))
                    && self.objects.contains_key(*obj)
                    && on.matches(
                        *obj,
                        *ctl,
                        &self.characteristics_entering_with(*obj, *ctl, enter),
                        Some(source),
                        Some(controller),
                    )
            }
            // "Each Dragon you control enters with an additional +1/+1
            // counter on it" (CR 614.1c).
            (
                Replaces::OthersEnter { what },
                Proposed::ZoneChange {
                    obj,
                    to: Zone::Battlefield,
                    controller: ctl,
                    enter,
                    ..
                },
            ) => {
                // "Each other creature you control of the chosen type
                // enters with an additional +1/+1 counter on it" (Metallic
                // Mimic): the type the source chose as it entered.
                let chosen = self.with_source_chosen(what, source);
                // "Creatures enchanted player controls enter tapped."
                // (Radiant Restraints): the player the Aura enchants.
                let filled;
                let what: &crate::card::ObjFilter = if chosen.enchanted_player {
                    filled = chosen.with_enchanted_player(self.attached_player_of(source));
                    &filled
                } else {
                    &chosen
                };
                *obj != source
                    // "Nontoken creatures you control have riot.": lost to
                    // a later "Creatures lose all abilities." (Dress Down;
                    // CR 613.7, 614.12), as the creature would exist on
                    // the battlefield.
                    && !(matches!(
                        r.replacement,
                        Replacement::EnterWithCountersMay { haste: true, .. }
                    ) && {
                        let granted = self.effect_timestamp(source);
                        crate::layers::entering_loses_granted(self, *obj, *ctl, granted)
                    })
                    && self.objects.get(*obj).is_some_and(|o| {
                        if o.zone == Zone::Battlefield {
                            return false;
                        }
                        // A mana value ("if its mana value is 4 or less",
                        // Thunderous Velocipede) isn't a characteristic
                        // `matches` reads: each side checks its own, by
                        // the card's mana cost. The rest: the permanent it
                        // would be (CR 614.12; Leyline of Transformation's
                        // ruling, a Warrior entering beside Bramblewood
                        // Paragon; Xenograft's type).
                        let c = self.characteristics_entering_with(*obj, *ctl, enter);
                        let mv = self.mana_value(o);
                        let mut side = Some(what);
                        while let Some(g) = side {
                            let mut one = g.clone();
                            one.or = None;
                            if one.matches(*obj, *ctl, &c, Some(source), Some(controller))
                                // "nontoken" (a status, not a
                                // characteristic).
                                && one.status.token.is_none_or(|t| {
                                    (o.kind == crate::state::ObjKind::Token) == t
                                })
                                && one
                                    .mana_value
                                    .is_none_or(|(cmp, n)| cmp.holds(mv, u32::from(n)))
                                // "Each creature you control that has an
                                // Adventure" (Mysterious Pathlighter, CR
                                // 715.2a): the card's own qualifiers.
                                && (!one.status.adventure
                                    || crate::state::GameState::card_quals_ok(
                                        &one.status,
                                        self.pool.get(o.def),
                                    ))
                            {
                                return true;
                            }
                            side = g.or.as_deref();
                        }
                        false
                    })
            }
            // "If a nontoken creature would enter and it wasn't cast"
            // (Containment Priest): not a permanent spell resolving (CR
            // 608.3); a copy of a spell (a token) wasn't cast either.
            (
                Replaces::EntersUncast { what },
                Proposed::ZoneChange {
                    obj,
                    to: Zone::Battlefield,
                    controller: ctl,
                    enter,
                    ..
                },
            ) => self.objects.get(*obj).is_some_and(|o| {
                o.zone != Zone::Battlefield
                    && !(o.zone == Zone::Stack && o.kind == crate::state::ObjKind::Card)
                    // "nontoken" (a status, not a characteristic).
                    && what
                        .status
                        .token
                        .is_none_or(|t| (o.kind == crate::state::ObjKind::Token) == t)
                    && what.matches(
                        *obj,
                        *ctl,
                        &self.characteristics_entering_with(*obj, *ctl, enter),
                        Some(source),
                        Some(controller),
                    )
            }),
            (
                Replaces::PlusCounters {
                    on, modular: false, ..
                },
                Proposed::ZoneChange {
                    obj,
                    to: Zone::Battlefield,
                    controller: ctl,
                    enter,
                    ..
                },
            ) => {
                // CR 122.6: counters it enters with count as being put on
                // it, those the event gives and those by its own rules
                // (modular, CR 702.43a).
                (Self::tribute_covered(&r.replaces, controller, enter)
                    || (enter
                        .slots()
                        .flatten()
                        .any(|(k, n)| k == CounterKind::PlusOnePlusOne && n > 0)
                        || self.objects.get(*obj).is_some_and(|o| {
                            self.enters_with_own_counters_of(o.def, CounterKind::PlusOnePlusOne)
                        }) && !self.own_counters_lost(*obj, *ctl))
                        && Self::covers_putter(
                            &r.replaces,
                            controller,
                            *ctl, // CR 122.6a
                        ))
                    && self.objects.contains_key(*obj)
                    && on.matches(
                        *obj,
                        *ctl,
                        &self.characteristics_entering_with(*obj, *ctl, enter),
                        Some(source),
                        Some(controller),
                    )
            }
            // Umbra armor (CR 702.89a) isn't regeneration: it applies to a
            // permanent that can't be regenerated. (One that is
            // indestructible never gets here: `can_be_destroyed`.)
            (Replaces::Destroy { to }, Proposed::Destroy { obj, .. })
                if matches!(
                    r.replacement,
                    Replacement::UmbraArmor | Replacement::ShedCountersHeal
                ) =>
            {
                self.affects(to, Target::Object(*obj), source, controller, lock)
            }
            // A regeneration shield, or another "would be destroyed"
            // replacement.
            (
                Replaces::Destroy { to },
                Proposed::Destroy {
                    obj,
                    regenerate: true,
                    ..
                },
            ) => self.affects(to, Target::Object(*obj), source, controller, lock),
            (
                Replaces::Dies { to },
                Proposed::ZoneChange {
                    obj,
                    to: Zone::Graveyard,
                    ..
                },
            ) => {
                self.objects
                    .get(*obj)
                    .is_some_and(|o| o.zone == Zone::Battlefield)
                    // CR 700.4: a planeswalker dies too; a targeted one
                    // ("If that creature or planeswalker would die") counts.
                    && self.characteristics(*obj).is_some_and(|c| {
                        c.is_creature()
                            || (c.is_planeswalker()
                                && matches!(
                                    to,
                                    Affects::Target(_) | Affects::PermanentsDamagedThisWay
                                ))
                            // "If Ugin's Nexus would be put into a graveyard
                            // from the battlefield": a noncreature card's
                            // own (printed "dies" only for a creature).
                            || (matches!(to, Affects::This)
                                && !self.pool.get(self.objects[*obj].card).is_creature())
                    })
                    && self.affects(to, Target::Object(*obj), source, controller, lock)
            }
            // `Enters` effects apply only from the entering permanent itself
            // (handled in `candidates`), never from the battlefield.
            _ => false,
        }
    }

    /// Whether the counter replacement `r` of `controller`'s covers
    /// counters `by` puts.
    fn covers_putter(r: &Replaces, controller: PlayerId, by: PlayerId) -> bool {
        use crate::card::CountersBy;
        match r {
            Replaces::PlusCounters { you, .. } => !*you || by == controller,
            Replaces::AnyCounters { by: whose, .. } => match whose {
                CountersBy::Any | CountersBy::Effect => true,
                CountersBy::You | CountersBy::YouOrPlayers => by == controller,
                CountersBy::OpponentsOrPlayers => by != controller,
            },
            _ => false,
        }
    }

    /// Whether `r` of `controller`'s covers the counters tribute gives
    /// (`Enter::tribute`), put by the player who paid it (CR 702.104a).
    fn tribute_covered(r: &Replaces, controller: PlayerId, enter: &Enter) -> bool {
        enter
            .tribute
            .is_some_and(|(p, n)| n > 0 && Self::covers_putter(r, controller, p))
    }

    /// The counter replacement `c` applied to tribute's share of the
    /// counters in `ev` (`Enter::tribute`). Whether that is all of it: the
    /// others are put by a player it doesn't cover.
    fn replace_tribute(c: &Candidate, ev: &mut Proposed) -> bool {
        let Proposed::ZoneChange {
            to: Zone::Battlefield,
            controller,
            enter,
            ..
        } = ev
        else {
            return false;
        };
        let r = &c.ability.replaces;
        let Some((p, n)) = enter.tribute else {
            return false;
        };
        let of_kind = match r {
            Replaces::PlusCounters { .. } => true,
            Replaces::AnyCounters { kind, .. } => {
                kind.is_none_or(|k| k == CounterKind::PlusOnePlusOne)
            }
            _ => return false,
        };
        let others = Self::covers_putter(
            r,
            c.controller,
            *controller, // CR 122.6a
        );
        if of_kind && Self::covers_putter(r, c.controller, p) {
            // "That many plus one" is one more of the kind in all.
            let shared = others
                && enter
                    .slots()
                    .flatten()
                    .any(|(k, n)| k == CounterKind::PlusOnePlusOne && n > 0);
            let n = match c.ability.replacement {
                Replacement::Prevent => 0,
                Replacement::HalfDown => n / 2,
                Replacement::PlusOne | Replacement::MinusOne if shared => n,
                Replacement::MinusOne => n.saturating_sub(1),
                r => many(r, n),
            };
            enter.tribute = (n > 0).then_some((p, n));
        }
        !others
    }

    /// Whether `target` is among what `to` covers.
    fn affects(
        &self,
        to: &Affects,
        target: Target,
        source: ObjId,
        controller: PlayerId,
        lock: Lock,
    ) -> bool {
        let locked = lock.target;
        let whose_ok = |w: Who, p: PlayerId| match w {
            Who::Any => true,
            Who::You => p == controller,
            Who::Opponents => p != controller,
        };
        match to {
            Affects::Any => true,
            Affects::This => target == Target::Object(source),
            Affects::You => target == Target::Player(controller),
            Affects::Players(w) => matches!(target, Target::Player(p) if whose_ok(*w, p)),
            // "If a source would deal damage to enchanted player" (Curse of
            // Bloodletting, CR 303.4): an Aura with enchant player.
            Affects::Objects(f) if f.enchanted && matches!(target, Target::Player(_)) => {
                matches!(target, Target::Player(p) if self.attached_player_of(source) == Some(p))
            }
            // A shield locked to each permanent (and player) as it was
            // created (`create_replacement`, CR 615.7).
            Affects::Objects(_) if locked.is_some() => locked == Some(target),
            Affects::Objects(f) | Affects::Permanents(f) | Affects::SpellsAndPermanents(f) => {
                matches!(target, Target::Object(id) if self.filter_matches(f, id, source, controller))
            }
            Affects::YouAnd(f) => {
                target == Target::Player(controller)
                    || matches!(target, Target::Object(id) if self.filter_matches(f, id, source, controller))
            }
            Affects::OpponentsAnd(f) => match target {
                Target::Player(p) => p != controller,
                Target::Object(id) => self.filter_matches(f, id, source, controller),
            },
            Affects::PlayersAnd(f) => match target {
                Target::Player(_) => true,
                Target::Object(id) => self.filter_matches(f, id, source, controller),
            },
            Affects::Target(_)
            | Affects::Targets(..)
            | Affects::TargetAndGroup(..)
            | Affects::DamagedThisWay
            | Affects::PermanentsDamagedThisWay => locked == Some(target),
            Affects::TriggerPlayerAnd => {
                locked == Some(target)
                    || matches!(target, Target::Object(id)
                        if self.objects.get(id).is_some_and(|o| locked == Some(Target::Player(o.controller))))
            }
            Affects::OtherThanTarget(f, _) => {
                locked != Some(target)
                    && matches!(target, Target::Object(id) if self.filter_matches(f, id, source, controller))
            }
            // A chosen source is never a recipient.
            Affects::Chosen(_) => false,
            Affects::Except(f) => {
                !matches!(target, Target::Object(id) if self.filter_matches(f, id, source, controller))
            }
        }
    }

    /// Whether `src`, the source of damage, is among what `from` covers
    /// (CR 609.7). Players never deal damage.
    fn source_is(
        &self,
        from: &Affects,
        src: ObjId,
        source: ObjId,
        controller: PlayerId,
        lock: Lock,
    ) -> bool {
        let locked = lock.target;
        match from {
            Affects::Any => true,
            Affects::This => src == source,
            Affects::You | Affects::Players(_) | Affects::TriggerPlayerAnd => false,
            Affects::Objects(f)
            | Affects::YouAnd(f)
            | Affects::OpponentsAnd(f)
            | Affects::PlayersAnd(f) => self.source_matches(f, src, source, controller),
            // CR 109.2: not a spell, nor a card discarded for its ability
            // (Twinshot Sniper); a permanent sacrificed for it still.
            Affects::Permanents(f) => {
                self.objects
                    .get(src)
                    .or_else(|| self.lki.get(&src).map(|l| &l.object))
                    .is_some_and(|o| o.zone == Zone::Battlefield)
                    && self.source_matches(f, src, source, controller)
            }
            Affects::SpellsAndPermanents(f) => {
                self.objects
                    .get(src)
                    .or_else(|| self.lki.get(&src).map(|l| &l.object))
                    .is_some_and(|o| matches!(o.zone, Zone::Battlefield | Zone::Stack))
                    && self.source_matches(f, src, source, controller)
            }
            Affects::Target(_)
            | Affects::Targets(..)
            | Affects::TargetAndGroup(..)
            | Affects::DamagedThisWay
            | Affects::PermanentsDamagedThisWay => locked == Some(Target::Object(src)),
            Affects::OtherThanTarget(f, _) => {
                locked != Some(Target::Object(src))
                    && self.source_matches(f, src, source, controller)
            }
            // CR 609.7a: the source chosen as the effect was created; CR
            // 609.7b: only while it still has the properties asked for.
            Affects::Chosen(f) => {
                lock.chosen == Some(src) && self.source_matches(f, src, source, controller)
            }
            Affects::Except(f) => !self.source_matches(f, src, source, controller),
        }
    }

    /// How many of `count` counters `by` (if a player puts them) gives `to`
    /// arrive, after the replacements of the event (CR 616.1), in the
    /// order `to`, the affected player, chooses, one at a time
    /// (`Choice::Replacement`, `apply` in a scenario): twice that many for
    /// each "If you would put one or more counters on a permanent or
    /// player, put twice that many ..." `by` controls (Innkeeper's Talent,
    /// Vorinclex, Monstrous Raider); half that many, rounded down, for
    /// each such halving an opponent of `by` controls (Vorinclex); one
    /// more for each "If you would get one or more counters, you get that
    /// many plus one ..." of `to`'s (Winding Constrictor), and for `energy`
    /// each "one more {E}" (Izzet Generatorium). The first option, the
    /// default: the doublings, then the halvings, then the additions.
    /// Poison and energy counters are kept as numbers, not proposed
    /// events, so they are scaled here as they are given.
    pub(super) fn counters_to_player(
        &mut self,
        by: Option<PlayerId>,
        to: PlayerId,
        count: u32,
        what: PlayerCounter,
    ) -> u32 {
        if count == 0 || (self.replacement_sources == 0 && self.player_static_sources == 0) {
            return count;
        }
        // Each replacement that applies, by kind: 0 doubles, 1 halves, 2
        // adds one.
        let mut each: SmallVec<[(u8, CardRef); 4]> = SmallVec::new();
        if let Some(by) = by
            && self.replacement_sources > 0
        {
            let granted = self.grant_sources > 0;
            for id in &self.battlefield {
                let obj = &self.objects[*id];
                if !granted && !self.flags_of(obj).has_replacements() {
                    continue;
                }
                let Some(chars) = self.characteristics(*id) else {
                    continue;
                };
                for ability in chars.abilities.iter().copied() {
                    let AbilityDef::Replacement(r) = self.pool.ability(ability) else {
                        continue;
                    };
                    match (&r.replaces, r.replacement) {
                        (
                            Replaces::AnyCounters {
                                by: crate::card::CountersBy::YouOrPlayers,
                                ..
                            },
                            Replacement::Double,
                        ) if obj.controller == by => each.push((0, obj.def)),
                        (
                            Replaces::AnyCounters {
                                by: crate::card::CountersBy::OpponentsOrPlayers,
                                ..
                            },
                            Replacement::HalfDown,
                        ) if obj.controller != by => each.push((1, obj.def)),
                        _ => {}
                    }
                }
            }
        }
        if self.player_static_sources > 0 {
            for (who, kind, src) in self.player_statics_of() {
                use crate::card::PlayerStaticKind as K;
                let order = match kind {
                    K::GetCountersPlusOne => 2,
                    K::EnergyPlusOne if what == PlayerCounter::Energy => 2,
                    K::PoisonOnce if what == PlayerCounter::Poison => 3,
                    _ => continue,
                };
                if who == to {
                    let def = self.objects.get(src).map_or(CardRef(0), |o| o.def);
                    each.push((order, def));
                }
            }
        }
        each.sort_by_key(|(kind, _)| *kind);
        let mut got = count;
        while got > 0 && !each.is_empty() {
            // One option for each kind left: two of a kind give one
            // result in either order.
            let mut kinds: SmallVec<[usize; 3]> = SmallVec::new();
            for (at, (kind, _)) in each.iter().enumerate() {
                if kinds.iter().all(|seen| each[*seen].0 != *kind) {
                    kinds.push(at);
                }
            }
            let pick = if kinds.len() > 1 {
                let options = kinds
                    .iter()
                    .enumerate()
                    .map(|(index, at)| Choice::Replacement {
                        index,
                        def: each[*at].1,
                    })
                    .collect();
                let answer = self.choose_mid(to, DecisionKind::ChooseReplacement, options);
                kinds.get(answer).copied().unwrap_or(kinds[0])
            } else {
                kinds[0]
            };
            let (kind, by) = each.remove(pick);
            got = match kind {
                0 => got.saturating_mul(2),
                1 => got / 2,
                // "instead you get one poison counter and you can't get
                // additional poison counters this turn" (Melira, the Living
                // Cure).
                3 => {
                    self.rare.get_or_insert_default().poisoned.push(to);
                    1
                }
                _ => got.saturating_add(1),
            };
            self.emit(Event::Replaced { by });
        }
        got
    }

    /// Whether battlefield object `id` matches `f`, judged for `source`.
    pub(crate) fn filter_matches(
        &self,
        f: &ObjFilter,
        id: ObjId,
        source: ObjId,
        controller: PlayerId,
    ) -> bool {
        let Some(o) = self.objects.get(id) else {
            return false;
        };
        if o.zone != Zone::Battlefield || (f.enchanted && !self.enchants(source, id)) {
            return false;
        }
        let f = &*self.with_source_chosen(f, source);
        self.characteristics(id)
            .is_some_and(|c| f.matches(id, o.controller, &c, Some(source), Some(controller)))
            && self.status_ok(f, id)
            // "a creature dealt damage by this creature this turn"
            // (Frostwielder): the source dealt it damage this turn.
            && (!f.status.damaged_by_source || self.damaged_by_this_turn.contains(&(source, id)))
            // "a creature dealt damage this turn by a source you
            // controlled" (Etching of Kumano).
            && (!f.status.damaged_by_yours
                || self
                    .damaged_by_player_this_turn
                    .contains(&(controller, id)))
            // "a creature dealt damage by enchanted creature this turn"
            // (Kumano's Blessing).
            && (!f.status.damaged_by_attached
                || self
                    .objects
                    .get(source)
                    .and_then(|s| s.attached_to)
                    .is_some_and(|a| self.damaged_by_this_turn.contains(&(a, id))))
    }

    /// `f` with "of the chosen color" filled in from what `source` chose as
    /// it entered (CR 607.2a: Prismatic Ward).
    pub(super) fn with_source_chosen<'f>(
        &self,
        f: &'f ObjFilter,
        source: ObjId,
    ) -> std::borrow::Cow<'f, ObjFilter> {
        // "Whenever an opponent casts a spell with the same name as a card
        // exiled with this enchantment" (CR 607.2a).
        if f.same
            .is_some_and(|s| matches!(s.of, crate::card::SameOf::Exiled(_)))
        {
            let g = self.with_same_of(f, Some(source));
            if !g.chosen {
                return std::borrow::Cow::Owned(g);
            }
            return std::borrow::Cow::Owned(self.with_source_chosen(&g, source).into_owned());
        }
        if !f.chosen {
            return std::borrow::Cow::Borrowed(f);
        }
        // A delayed trigger being matched: what its creator chose as it
        // resolved, when the source chose nothing itself (The Clone Saga).
        let chosen = self.source_choice(source);
        std::borrow::Cow::Owned(f.with_chosen(chosen, &self.pool))
    }

    /// Whether `source` (or its last known information) is attached to
    /// `id`: "enchanted creature".
    fn enchants(&self, source: ObjId, id: ObjId) -> bool {
        self.objects
            .get(source)
            .map(|a| a.attached_to)
            .or_else(|| self.lki.get(&source).map(|l| l.object.attached_to))
            .flatten()
            == Some(id)
    }

    /// Whether the source of damage matches `f` (CR 609.7b–c), using last
    /// known information for a source that has left the battlefield.
    pub(super) fn source_matches(
        &self,
        f: &ObjFilter,
        src: ObjId,
        source: ObjId,
        controller: PlayerId,
    ) -> bool {
        let Some(c) = self.characteristics_or_lki(src) else {
            return false;
        };
        let Some(ctl) = self
            .objects
            .get(src)
            .map(|o| o.controller)
            .or_else(|| self.lki.get(&src).map(|l| l.object.controller))
        else {
            return false;
        };
        if f.enchanted && !self.enchants(source, src) {
            return false;
        }
        let f = &*self.with_source_chosen(f, source);
        // State ("attacking", "tapped") is judged as the source is on the
        // battlefield, or as it last was there (CR 608.2h).
        let on_battlefield = self
            .objects
            .get(src)
            .is_some_and(|o| o.zone == Zone::Battlefield);
        // "a source you control with an odd mana value" (Obosh, the
        // Preypiercer): a mana value is a spell's too (CR 202.3), judged
        // on the stack as on the battlefield.
        let mana_value_only = f.or.is_none()
            && f.mana_value.is_some()
            && !(ObjFilter {
                mana_value: None,
                ..f.clone()
            })
            .needs_state_own();
        f.matches(src, ctl, &c, Some(source), Some(controller))
            && (!f.needs_state_any()
                || ((on_battlefield || mana_value_only) && self.status_ok(f, src))
                || (!on_battlefield
                    && self.lki.get(&src).is_some_and(|l| {
                        l.object.zone == Zone::Battlefield && self.lki_status_ok(f, src, l)
                    })))
            // "by creatures blocking it" (Armored Transport).
            && self.combat_with_ok(f.combat_with, Some(source), src)
    }

    /// Whether damage (combat damage, with `combat`) dealt now can't be
    /// prevented (CR 615.12): "Damage can't be prevented.", "Combat damage
    /// can't be prevented.", or a resolving spell's "the damage can't be
    /// prevented". Protection's prevention is stopped too (CR 702.16d).
    pub(super) fn damage_unpreventable(&self, combat: bool, source: ObjId) -> bool {
        self.this_way.as_ref().is_some_and(|l| l.unpreventable)
            || self.rule_in_force(RuleKind::DamageCantBePrevented)
            || self.unpreventable_turn
            || (combat && self.rule_in_force(RuleKind::CombatDamageCantBePrevented))
            || self.player_static_sources > 0 && self.source_unpreventable(combat, source)
    }

    /// "Damage that would be dealt by this creature can't be prevented."
    /// (Excruciator), "Combat damage that would be dealt by creatures you
    /// control can't be prevented." (Questing Beast).
    #[cold]
    #[inline(never)]
    fn source_unpreventable(&self, combat: bool, source: ObjId) -> bool {
        self.player_statics_of().any(|(who, kind, src)| match kind {
            crate::card::PlayerStaticKind::Unpreventable { from, combat: c } if combat || !c => {
                match from {
                    None => src == source,
                    Some(f) => self.source_matches(self.pool.filter(f), source, src, who),
                }
            }
            _ => false,
        })
    }

    /// Whether `r` prevents or redirects a limited amount of damage: "the
    /// next 3 damage that would be dealt to any target", or "to you and/or
    /// permanents you control".
    fn limited_shield(r: &ReplacementAbility) -> bool {
        matches!(r.replaces, Replaces::Damage { .. })
            && match r.replacement {
                Replacement::PreventNext(_) => true,
                Replacement::Redirect { next: Some(n), .. } => n != crate::card::REDIRECT_NEXT_TIME,
                _ => false,
            }
    }

    /// Whether such a shield is up (`limited_shield`).
    #[inline]
    pub(crate) fn limited_shield_up(&self) -> bool {
        !self.replacements.is_empty()
            && self
                .replacements
                .iter()
                .any(|e| e.remaining > 0 && Self::limited_shield(&e.ability))
    }

    /// How much of the `amount` damage to `target` the `i`th stored shield
    /// takes: all it can, unless it can't take all that several sources deal
    /// at the same time, or one deals to several recipients. Then the player
    /// dealt it, or the permanent's controller, chooses how much of this it
    /// takes (CR 615.7; Harm's Way's and Divine Deflection's rulings), no
    /// less than leaves the rest of the shield something to take.
    fn shield_takes(
        &mut self,
        c: &Candidate,
        i: usize,
        (source, target): (ObjId, Target),
        amount: u32,
        combat: bool,
    ) -> u32 {
        let e = &self.replacements[i];
        let left = e.remaining;
        let most = amount.min(left);
        if self.damage_ahead.is_empty() || !Self::limited_shield(&c.ability) {
            return most;
        }
        let lock = Lock {
            target: e.target,
            chosen: e.chosen,
        };
        let redirects = matches!(c.ability.replacement, Replacement::Redirect { .. });
        // To one recipient, it is a choice among the sources.
        let several = matches!(
            c.ability.replaces,
            Replaces::Damage {
                to: Affects::YouAnd(_) | Affects::OpponentsAnd(_) | Affects::PlayersAnd(_),
                ..
            }
        );
        if !several && self.damage_ahead.iter().all(|d| d.source == source) {
            return most;
        }
        let ahead = self
            .damage_ahead
            .iter()
            .filter(|d| {
                let ev = Proposed::Damage {
                    source: d.source,
                    target: d.target,
                    amount: d.amount,
                    combat,
                };
                self.applies(&c.ability, &ev, c.source, c.controller, lock)
                    && (redirects || !self.damage_unpreventable(combat, d.source))
            })
            .fold(0u32, |n, d| n.saturating_add(d.amount));
        let least = left.saturating_sub(ahead).min(most);
        if least == most {
            return most;
        }
        let (player, to) = match target {
            Target::Player(p) => (p, "you".to_owned()),
            Target::Object(id) => (
                self.objects.get(id).map_or(c.controller, |o| o.controller),
                self.name_of(id).to_owned(),
            ),
        };
        let verb = if redirects { "redirect" } else { "prevent" };
        let from = if several {
            String::new()
        } else {
            format!(" from {}", self.name_of(source))
        };
        let (options, labels) = (least..=most)
            .rev()
            .map(|n| {
                (
                    Choice::X(n),
                    format!("{verb} {n} of the {amount} damage to {to}{from}"),
                )
            })
            .unzip();
        let k = self.choose_mid_labeled(
            player,
            DecisionKind::ChooseOption { def: c.def },
            options,
            labels,
        );
        most - u32::try_from(k).unwrap_or(0).min(most - least)
    }

    /// Apply one effect to the event (CR 614.6, 615.6), then its additional
    /// effects (CR 615.5).
    #[allow(clippy::too_many_lines)] // one arm per (replacement, event) pair
    fn apply_replacement(&mut self, c: &Candidate, ev: Proposed) -> Outcome {
        let unpreventable = match &ev {
            Proposed::Damage { combat, source, .. } => self.damage_unpreventable(*combat, *source),
            _ => false,
        };
        // "Prevent that damage and each opponent mills that many cards":
        // the replaced event's damage is the follow-up's "that much".
        let that_much = match &ev {
            Proposed::Damage { amount, .. } => *amount,
            _ => 0,
        };
        let ev_target = match &ev {
            Proposed::Damage { target, .. } => Some(*target),
            _ => None,
        };
        // "If a player would draw a card, that player ...".
        let ev_drawer = match &ev {
            Proposed::Draw { player } => Some(*player),
            _ => None,
        };
        let ev_source = match &ev {
            Proposed::Damage { source, .. } => Some(*source),
            _ => None,
        };
        // The damaged permanent, "that creature" in what follows ("Put a
        // +1/+1 counter on that creature for each 1 damage prevented this
        // way", Vigor).
        // Damage to a player: the source instead, "that source's
        // controller" in what follows ("When damage is prevented this way,
        // New Way Forward deals that much damage to that source's
        // controller").
        let damaged = match &ev {
            Proposed::Damage {
                target: Target::Object(id),
                ..
            } => Some(*id),
            Proposed::Damage {
                source,
                target: Target::Player(_),
                ..
            } => Some(*source),
            Proposed::Destroy { obj, .. } => Some(*obj),
            _ => None,
        };
        // CR 122.1c: "If this permanent would be destroyed as the result
        // of an effect, instead remove a shield counter from it" and "If
        // damage would be dealt to this permanent, prevent that damage and
        // remove a shield counter from it" (the counter is removed even
        // where the damage can't be prevented, CR 615.12).
        if let Key::Shield(obj) = c.key {
            if !self.shield_counter_applied(&ev) {
                self.remove_counters(obj, CounterKind::Shield, 1);
                if matches!(ev, Proposed::Damage { .. }) {
                    self.shield_counter_batch.push(obj);
                }
            }
            return match ev {
                Proposed::Damage {
                    source,
                    target,
                    amount,
                    ..
                } if !unpreventable => {
                    self.emit(Event::Prevented {
                        source,
                        target,
                        amount,
                        by: c.def,
                    });
                    Outcome::Nothing
                }
                Proposed::Damage { .. } => Outcome::Event(ev),
                _ => {
                    self.emit(Event::Replaced { by: c.def });
                    Outcome::Nothing
                }
            };
        }
        if c.key == Key::DiscardEnters {
            // "with two +1/+1 counters on it" (Dodecapod).
            let n = self.pool.get(c.def).opponent_discard_counters;
            let enter = Enter {
                counters: (n > 0).then(|| (CounterKind::PlusOnePlusOne, u32::from(n))),
                ..Enter::default()
            };
            self.put_onto_battlefield_with(c.source, c.controller, enter);
            return Outcome::Nothing;
        }
        if c.key == Key::Compleated {
            if let Proposed::ZoneChange {
                obj,
                to,
                to_top,
                controller,
                mut enter,
            } = ev
            {
                enter.scale_own(OwnScale::Compleated, None, 0);
                return Outcome::Event(Proposed::ZoneChange {
                    obj,
                    to,
                    to_top,
                    controller,
                    enter,
                });
            }
            return Outcome::Event(ev);
        }
        let mut ev = ev;
        if Self::replace_tribute(c, &mut ev) {
            self.emit(Event::Replaced { by: c.def });
            return Outcome::Event(ev);
        }
        let outcome = match (c.ability.replacement, ev) {
            (
                Replacement::Prevent,
                Proposed::Damage {
                    source,
                    target,
                    amount,
                    combat,
                },
            ) => {
                // CR 615.12: unpreventable damage is still "applied to", but
                // nothing is prevented.
                if unpreventable {
                    Outcome::Event(Proposed::Damage {
                        source,
                        target,
                        amount,
                        combat,
                    })
                } else {
                    self.emit(Event::Prevented {
                        source,
                        target,
                        amount,
                        by: c.def,
                    });
                    Outcome::Nothing
                }
            }
            (
                Replacement::PreventNext(_),
                Proposed::Damage {
                    source,
                    target,
                    amount,
                    combat,
                },
            ) => {
                let prevented = match (c.key, c.ability.replacement) {
                    (Key::Stored(i), _) if !unpreventable => {
                        let p = self.shield_takes(c, i, (source, target), amount, combat);
                        self.replacements[i].remaining -= p;
                        p
                    }
                    // A static ability prevents N of each damage event, not
                    // a shield (absorb, CR 702.64a).
                    // Another instance prevents that much more (CR 702.64b).
                    (
                        Key::Ability { source, ability },
                        Replacement::PreventNext(crate::card::Num::N(n)),
                    ) if !unpreventable => {
                        let instances = self.characteristics(source).map_or(1, |c| {
                            c.abilities.iter().filter(|a| **a == ability).count().max(1)
                        });
                        amount.min(n.saturating_mul(u32::try_from(instances).unwrap_or(u32::MAX)))
                    }
                    // "prevent X of that damage, where X is the number of
                    // creatures you control" (Shield of the Avatar): the
                    // source's count, as the damage would be dealt.
                    (Key::Ability { .. }, Replacement::PreventNext(n)) if !unpreventable => {
                        amount.min(self.eval_num_of(n, c.source, c.controller))
                    }
                    _ => 0,
                };
                if prevented > 0 {
                    self.emit(Event::Prevented {
                        source,
                        target,
                        amount: prevented,
                        by: c.def,
                    });
                }
                Outcome::Event(Proposed::Damage {
                    source,
                    target,
                    amount: amount - prevented,
                    combat,
                })
            }
            // "destroy that creature instead": the damage isn't dealt, and
            // the shield is used up (CR 614.1a).
            (
                Replacement::DestroyNextTime,
                Proposed::Damage {
                    target: Target::Object(id),
                    ..
                },
            ) => {
                // Damage from several sources at once destroys it once.
                if !self.use_next_time(c.key) {
                    self.emit(Event::Replaced { by: c.def });
                    self.destroy(id);
                }
                Outcome::Nothing
            }
            (
                Replacement::PreventNextTime,
                Proposed::Damage {
                    source,
                    target,
                    amount,
                    ..
                },
            ) => {
                // CR 615.7: the shield applies to one damage event (to all
                // it deals at once) and is used up, but not by damage that
                // can't be prevented (CR 609.7b, 615.12).
                if unpreventable {
                    Outcome::Event(ev)
                } else {
                    self.use_next_time(c.key);
                    self.emit(Event::Prevented {
                        source,
                        target,
                        amount,
                        by: c.def,
                    });
                    Outcome::Nothing
                }
            }
            (
                Replacement::Redirect { to, next },
                Proposed::Damage {
                    source,
                    target,
                    amount,
                    combat,
                },
            ) => {
                let dest = match (to, c.key) {
                    (RedirectTo::This, _) => Some(Target::Object(c.source)),
                    (RedirectTo::You, _) => Some(Target::Player(c.controller)),
                    (RedirectTo::SourceController, _) => self
                        .objects
                        .get(source)
                        .or_else(|| self.lki.get(&source).map(|l| &l.object))
                        .map(|o| Target::Player(o.controller)),
                    (
                        RedirectTo::Target(_) | RedirectTo::ChosenCreatureOrPlaneswalker,
                        Key::Stored(i),
                    ) => self.replacements[i].redirect,
                    (
                        RedirectTo::Target(_) | RedirectTo::ChosenCreatureOrPlaneswalker,
                        Key::Ability { .. }
                        | Key::Shield(_)
                        | Key::Compleated
                        | Key::Riot(_)
                        | Key::DiscardEnters
                        | Key::OwnExile
                        | Key::Own(_),
                    ) => None,
                };
                // CR 614.9: the effect does nothing if the new recipient has
                // left the battlefield, is no longer a creature or
                // planeswalker, or is a player who has left the game.
                match dest.filter(|d| self.can_be_redirected_to(*d)) {
                    None => Outcome::Event(ev),
                    Some(d) => {
                        let moved = match (next, c.key) {
                            // "The next time ...": all of this event, and
                            // the effect is used up.
                            (Some(crate::card::REDIRECT_NEXT_TIME), Key::Stored(_)) => {
                                self.use_next_time(c.key);
                                amount
                            }
                            (Some(_), Key::Stored(i)) => {
                                let m =
                                    self.shield_takes(c, i, (source, target), amount, combat);
                                if m == 0 {
                                    return Outcome::Event(ev);
                                }
                                self.replacements[i].remaining -= m;
                                m
                            }
                            _ => amount,
                        };
                        self.emit(Event::Redirected {
                            from: target,
                            to: d,
                            amount: moved,
                            by: c.def,
                        });
                        let redirected = Proposed::Damage {
                            source,
                            target: d,
                            amount: moved,
                            combat,
                        };
                        if moved == amount {
                            Outcome::Event(redirected)
                        } else {
                            // The rest is still dealt to the original
                            // recipient.
                            Outcome::Events(smallvec![
                                redirected,
                                Proposed::Damage {
                                    source,
                                    target,
                                    amount: amount - moved,
                                    combat,
                                }
                            ])
                        }
                    }
                }
            }
            // "instead that damage is dealt, but all other damage already
            // dealt to him is healed" (Wolverine, Fierce Fighter).
            (
                Replacement::HealFirst,
                ev @ Proposed::Damage {
                    target: Target::Object(id),
                    ..
                },
            ) => {
                // Damage dealt at the same time isn't "already dealt" (CR
                // 510.2): only the first of it finds damage to heal.
                let applied = match c.key {
                    Key::Ability { source, ability } => {
                        let k = (source, ability);
                        let again = self.shield_batch.contains(&k);
                        if !again {
                            self.shield_batch.push(k);
                        }
                        again
                    }
                    _ => false,
                };
                if !applied && let Some(o) = self.objects.get_mut(id) {
                    o.damage = 0;
                    o.deathtouch_damage = false;
                }
                self.emit(Event::Replaced { by: c.def });
                Outcome::Event(ev)
            }
            (Replacement::UmbraArmor, Proposed::Destroy { obj, .. }) => {
                // CR 702.89a: remove all damage from it and destroy this
                // Aura instead.
                if let Some(o) = self.objects.get_mut(obj) {
                    o.damage = 0;
                    o.deathtouch_damage = false;
                }
                self.sba_touch();
                // An indestructible Aura stays (CR 702.12b).
                if !self.can_be_destroyed(c.source) {
                    return Outcome::Nothing;
                }
                Outcome::Event(Proposed::Destroy {
                    obj: c.source,
                    regenerate: true,
                    by_rule: false,
                })
            }
            // Dr. McCoy, Surly Surgeon: remove all +1/+1 counters from
            // it and heal it instead (CR 614.8: not regeneration).
            (Replacement::ShedCountersHeal, Proposed::Destroy { obj, .. }) => {
                let n = self
                    .objects
                    .get(obj)
                    .map_or(0, |o| o.counters(CounterKind::PlusOnePlusOne));
                if n > 0 {
                    self.remove_counters(obj, CounterKind::PlusOnePlusOne, n);
                }
                if let Some(o) = self.objects.get_mut(obj) {
                    o.damage = 0;
                    o.deathtouch_damage = false;
                }
                self.sba_touch();
                self.emit(Event::Replaced { by: c.def });
                Outcome::Nothing
            }
            (Replacement::Regenerate, Proposed::Destroy { obj, .. }) => {
                // CR 701.15a: remove all damage, tap, remove from combat.
                if let Key::Stored(i) = c.key {
                    self.replacements[i].remaining = 0;
                }
                if let Some(o) = self.objects.get_mut(obj) {
                    o.damage = 0;
                    o.deathtouch_damage = false;
                }
                self.tap(obj);
                // CR 506.4: an attacking or blocking creature; one that is
                // a planeswalker being attacked too then isn't any more.
                if self.combat.as_ref().is_some_and(|c| c.is_in_combat(obj)) {
                    self.remove_from_combat(obj);
                    self.stop_being_attacked(obj);
                }
                self.sba_touch();
                self.emit(Event::Regenerated { obj, by: c.def });
                Outcome::Nothing
            }
            (
                Replacement::RedirectToAttached,
                Proposed::Damage {
                    source,
                    target,
                    amount,
                    combat,
                },
            ) => {
                // An effect that lasts the turn goes on once the Aura has
                // left, to the creature it last enchanted (Saving Grace's
                // ruling; CR 608.2h). Neither redirects to what is no
                // creature any more (CR 614.9).
                let to = self
                    .objects
                    .get(c.source)
                    .or_else(|| self.lki.get(&c.source).map(|l| &l.object))
                    .and_then(|aura| aura.attached_to)
                    .filter(|t| self.can_be_redirected_to(Target::Object(*t)));
                match to {
                    Some(t) => {
                        self.emit(Event::Redirected {
                            from: target,
                            to: Target::Object(t),
                            amount,
                            by: c.def,
                        });
                        Outcome::Event(Proposed::Damage {
                            source,
                            target: Target::Object(t),
                            amount,
                            combat,
                        })
                    }
                    None => Outcome::Event(Proposed::Damage {
                        source,
                        target,
                        amount,
                        combat,
                    }),
                }
            }
            // "Skip that draw instead." (Living Conundrum, CR 614.10).
            // "Creatures your opponents control can't have +1/+1 counters
            // put on them." (Blightbeetle). "If you would draw a card,
            // instead reveal ..." (Sages of the Anima): the effects, below.
            // "put that many +1/+1 counters on it instead" (Phytohydra):
            // the damage isn't dealt, the effects in `then` are.
            (Replacement::Prevent, Proposed::GainLife { .. } | Proposed::AddCounters { .. })
            | (Replacement::SkipDraw | Replacement::DrawEffects { .. }, Proposed::Draw { .. })
            // "If enchanted land would be destroyed, instead sacrifice this
            // Aura and that land gains indestructible until end of turn."
            // (Crackling Emergence): the permanent isn't destroyed; the
            // effects in `then` happen, "that land" the permanent.
            | (
                Replacement::DamageInstead,
                Proposed::Damage { .. } | Proposed::Destroy { .. },
            ) => {
                self.emit(Event::Replaced { by: c.def });
                Outcome::Nothing
            }
            (
                r @ (Replacement::Double
                | Replacement::Triple
                | Replacement::TripleToThat
                | Replacement::HalfDown),
                Proposed::Damage {
                    source,
                    target,
                    amount,
                    combat,
                },
            ) => {
                self.emit(Event::Replaced { by: c.def });
                let amount = match r {
                    Replacement::Double => amount.saturating_mul(2),
                    // CR 614.1a: "half that damage, rounded down" (Ghosts
                    // of the Innocent); none of 1 is no event (CR 120.8).
                    Replacement::HalfDown => amount / 2,
                    _ => amount.saturating_mul(3),
                };
                Outcome::Event(Proposed::Damage {
                    source,
                    target,
                    amount,
                    combat,
                })
            }
            // "prevent half that damage, rounded up" (Gisela, Blade of
            // Goldnight): what is left is the smaller half (CR 615.12:
            // nothing of damage that can't be prevented).
            (
                r @ (Replacement::PreventHalfUp | Replacement::PreventHalfDownNextTime),
                Proposed::Damage {
                    source,
                    target,
                    amount,
                    combat,
                },
            ) => {
                let down = r == Replacement::PreventHalfDownNextTime;
                let prevented = if down { amount / 2 } else { amount.div_ceil(2) };
                if unpreventable || prevented == 0 {
                    Outcome::Event(Proposed::Damage {
                        source,
                        target,
                        amount,
                        combat,
                    })
                } else {
                    // One that prevents nothing isn't used up (CR 609.7b).
                    if down {
                        self.use_next_time(c.key);
                    }
                    self.emit(Event::Prevented {
                        source,
                        target,
                        amount: prevented,
                        by: c.def,
                    });
                    let left = amount - prevented;
                    if left == 0 {
                        Outcome::Nothing
                    } else {
                        Outcome::Event(Proposed::Damage {
                            source,
                            target,
                            amount: left,
                            combat,
                        })
                    }
                }
            }
            // "prevent all but 1 of that damage" (Temple Altisaur, CR
            // 615.1): a prevention, so it prevents nothing of damage that
            // can't be prevented (CR 615.12).
            (
                Replacement::PreventAllBut(n),
                Proposed::Damage {
                    source,
                    target,
                    amount,
                    combat,
                },
            ) => {
                if amount > n && !unpreventable {
                    self.emit(Event::Prevented {
                        source,
                        target,
                        amount: amount - n,
                        by: c.def,
                    });
                    Outcome::Event(Proposed::Damage {
                        source,
                        target,
                        amount: n,
                        combat,
                    })
                } else {
                    Outcome::Event(Proposed::Damage {
                        source,
                        target,
                        amount,
                        combat,
                    })
                }
            }
            // "If an opponent would gain life, that player loses that much
            // life instead." (Tainted Remedy).
            (Replacement::LoseInstead, Proposed::GainLife { player, amount }) => {
                self.emit(Event::Replaced { by: c.def });
                Outcome::Event(Proposed::LoseLife {
                    player,
                    amount,
                    floor: false,
                })
            }
            // "instead that player skips that draw and you draw a card"
            // (Notion Thief): the controller's draw is a new event, which
            // other effects may still replace (CR 616.2).
            (Replacement::StealDraw, Proposed::Draw { .. }) => {
                self.emit(Event::Replaced { by: c.def });
                Outcome::Event(Proposed::Draw {
                    player: c.controller,
                })
            }
            (
                Replacement::PlusN { n, .. },
                Proposed::Damage {
                    source,
                    target,
                    amount,
                    combat,
                },
            ) => {
                self.emit(Event::Replaced { by: c.def });
                Outcome::Event(Proposed::Damage {
                    source,
                    target,
                    amount: amount.saturating_add(n),
                    combat,
                })
            }
            // "that source deals damage equal to Ojer Axonil's power
            // instead": only less damage was proposed (`applies`).
            (
                Replacement::RaiseTo(n),
                Proposed::Damage {
                    source,
                    target,
                    amount,
                    combat,
                },
            ) => {
                let to = self.eval_num_of(n, c.source, c.controller);
                self.emit(Event::Replaced { by: c.def });
                Outcome::Event(Proposed::Damage {
                    source,
                    target,
                    amount: amount.max(to),
                    combat,
                })
            }
            (
                Replacement::PlusCount(n),
                Proposed::Damage {
                    source,
                    target,
                    amount,
                    combat,
                },
            ) => {
                let more = self.eval_num_of(n, c.source, c.controller);
                self.emit(Event::Replaced { by: c.def });
                Outcome::Event(Proposed::Damage {
                    source,
                    target,
                    amount: amount.saturating_add(more),
                    combat,
                })
            }
            // "they put half that many of each of those kinds of counters
            // on that permanent or player instead, rounded down"
            // (Vorinclex, Monstrous Raider): none of 1.
            (Replacement::HalfDown, Proposed::AddCounters { obj, kind, n }) => {
                self.emit(Event::Replaced { by: c.def });
                if n / 2 == 0 {
                    Outcome::Nothing
                } else {
                    Outcome::Event(Proposed::AddCounters {
                        obj,
                        kind,
                        n: n / 2,
                    })
                }
            }
            (
                Replacement::HalfDown,
                Proposed::ZoneChange {
                    obj,
                    to,
                    to_top,
                    controller,
                    enter,
                },
            ) => {
                self.emit(Event::Replaced { by: c.def });
                let half = |(k, n): (CounterKind, u32)| (k, n / 2);
                let mut enter = enter.map_counters(|c| c.map(half));
                enter.scale_own(OwnScale::Halve, None, 0);
                Outcome::Event(Proposed::ZoneChange {
                    obj,
                    to,
                    to_top,
                    controller,
                    enter,
                })
            }
            // "twice that many +1/+1 counters are put on that creature
            // instead" (Branching Evolution), also as it enters (CR 122.6).
            (Replacement::Double, Proposed::AddCounters { obj, kind, n }) => {
                self.emit(Event::Replaced { by: c.def });
                Outcome::Event(Proposed::AddCounters {
                    obj,
                    kind,
                    n: n.saturating_mul(2),
                })
            }
            (
                Replacement::Double,
                Proposed::ZoneChange {
                    obj,
                    to,
                    to_top,
                    controller,
                    enter,
                },
            ) => {
                self.emit(Event::Replaced { by: c.def });
                // One kind only (Lt. Cmdr. Geordi La Forge): the others,
                // and its own rules' counters, stay as they are.
                let only = match c.ability.replaces {
                    Replaces::PlusCounters { .. } => Some(CounterKind::PlusOnePlusOne),
                    Replaces::AnyCounters { kind, .. } => kind,
                    _ => None,
                };
                let any = matches!(c.ability.replaces, Replaces::AnyCounters { .. });
                let double = |(k, n): (CounterKind, u32)| {
                    (
                        k,
                        if only.is_none_or(|o| o == k) {
                            n.saturating_mul(2)
                        } else {
                            n
                        },
                    )
                };
                let mut enter = enter.map_counters(|c| c.map(double));
                // Its own rules' counters too (CR 122.6).
                if any || only.is_some() {
                    enter.scale_own(OwnScale::Double, only, 0);
                }
                Outcome::Event(Proposed::ZoneChange {
                    obj,
                    to,
                    to_top,
                    controller,
                    enter,
                })
            }
            // "they lose twice that much life instead".
            (
                Replacement::Double,
                Proposed::LoseLife {
                    player,
                    amount,
                    floor,
                },
            ) => {
                self.emit(Event::Replaced { by: c.def });
                Outcome::Event(Proposed::LoseLife {
                    player,
                    floor,
                    amount: amount.saturating_mul(2),
                })
            }
            (Replacement::Double, Proposed::GainLife { player, amount }) => {
                self.emit(Event::Replaced { by: c.def });
                Outcome::Event(Proposed::GainLife {
                    player,
                    amount: amount.saturating_mul(2),
                })
            }
            // "you gain that much life plus 1 instead" (Angel of Vitality).
            (Replacement::PlusOne, Proposed::GainLife { player, amount }) => {
                self.emit(Event::Replaced { by: c.def });
                Outcome::Event(Proposed::GainLife {
                    player,
                    amount: amount.saturating_add(1),
                })
            }
            // "that many -1/-1 counters minus one are put on it instead"
            // (Vizier of Remedies).
            (Replacement::MinusOne, Proposed::AddCounters { obj, kind, n }) => {
                self.emit(Event::Replaced { by: c.def });
                if n <= 1 {
                    Outcome::Nothing
                } else {
                    Outcome::Event(Proposed::AddCounters {
                        obj,
                        kind,
                        n: n - 1,
                    })
                }
            }
            // The same as it enters (CR 122.6): the counters of the
            // replacement's kind it would enter with.
            (
                Replacement::Prevent | Replacement::MinusOne,
                Proposed::ZoneChange {
                    obj,
                    to,
                    to_top,
                    controller,
                    enter,
                },
            ) if matches!(
                c.ability.replaces,
                Replaces::PlusCounters { .. } | Replaces::AnyCounters { kind: Some(_), .. }
            ) =>
            {
                self.emit(Event::Replaced { by: c.def });
                let only = match c.ability.replaces {
                    Replaces::AnyCounters { kind: Some(k), .. } => k,
                    _ => CounterKind::PlusOnePlusOne,
                };
                let minus = c.ability.replacement == Replacement::MinusOne;
                let less = |kn: Option<(CounterKind, u32)>| match kn {
                    Some((k, n)) if k == only => {
                        let n = if minus { n.saturating_sub(1) } else { 0 };
                        (n > 0).then_some((k, n))
                    }
                    other => other,
                };
                // Its own counters of that kind too (CR 122.6): all of them
                // prevented, or one fewer if the event gives none of them.
                let in_event = enter.all_counters().any(|(k, n)| k == only && n > 0);
                let mut enter = enter.map_counters(less);
                if enter.own_kind.is_none_or(|o| o == only) {
                    enter.own_kind = Some(only);
                    if !minus {
                        enter.own_kind_less = u32::MAX;
                    } else if !in_event {
                        enter.own_kind_less = enter.own_kind_less.saturating_add(1);
                    }
                }
                Outcome::Event(Proposed::ZoneChange {
                    obj,
                    to,
                    to_top,
                    controller,
                    enter,
                })
            }
            (Replacement::PlusOne, Proposed::AddCounters { obj, kind, n }) => {
                self.emit(Event::Replaced { by: c.def });
                Outcome::Event(Proposed::AddCounters {
                    obj,
                    kind,
                    n: n + 1,
                })
            }
            (
                Replacement::PlusOne,
                Proposed::ZoneChange {
                    obj,
                    to,
                    to_top,
                    controller,
                    enter,
                },
            ) => {
                self.emit(Event::Replaced { by: c.def });
                // "that many plus one of each of those kinds": of one kind
                // only for "+1/+1 counters" (Hardened Scales) and the like.
                let only = match c.ability.replaces {
                    Replaces::PlusCounters { .. } => Some(CounterKind::PlusOnePlusOne),
                    Replaces::AnyCounters { kind, .. } => kind,
                    _ => None,
                };
                let plus = |kn: Option<(CounterKind, u32)>| {
                    kn.map(|(k, n)| {
                        (
                            k,
                            if only.is_none_or(|o| o == k) && n > 0 {
                                n + 1
                            } else {
                                n
                            },
                        )
                    })
                };
                let any = matches!(c.ability.replaces, Replaces::AnyCounters { .. });
                // Of a kind the event gives it already, the one more is
                // there; its own counters of the other kinds get theirs,
                // even if another effect adds to the event later (riot's
                // counter on Arcbound Slasher).
                let but = enter
                    .all_counters()
                    .filter(|(_, n)| *n > 0)
                    .fold(0, |b, (k, _)| b | own_kind_bit(k));
                let mut enter = Enter {
                    counters: plus(enter.counters),
                    more: if any || only.is_some() {
                        enter.more.map(plus)
                    } else {
                        enter.more
                    },
                    ..enter
                };
                if any || only.is_some() {
                    enter.scale_own(OwnScale::PlusOne, only, but);
                }
                Outcome::Event(Proposed::ZoneChange {
                    obj,
                    to,
                    to_top,
                    controller,
                    enter,
                })
            }
            (
                Replacement::Instead(zone),
                Proposed::ZoneChange {
                    obj,
                    to_top,
                    controller,
                    mut enter,
                    ..
                },
            ) => {
                // (A spell's own way shows in where it goes.)
                if !matches!(c.key, Key::Own(_)) {
                    self.emit(Event::Replaced { by: c.def });
                }
                enter.redirected |= self.linking.is_some_and(|l| l != c.source);
                Outcome::Event(Proposed::ZoneChange {
                    obj,
                    to: zone,
                    to_top,
                    controller,
                    enter,
                })
            }
            // "instead exile it with a void counter on it" (Dauthi
            // Voidwalker): the counter comes with the card (CR 122.1).
            (
                Replacement::ExileWithCounter(kind),
                Proposed::ZoneChange {
                    obj,
                    to_top,
                    controller,
                    ..
                },
            ) => {
                self.emit(Event::Replaced { by: c.def });
                Outcome::Event(Proposed::ZoneChange {
                    obj,
                    to: Zone::Exile,
                    to_top,
                    controller,
                    enter: Enter {
                        redirected: self.linking.is_some_and(|l| l != c.source),
                        ..Enter::default()
                    }
                    .add_counters(kind, 1),
                })
            }
            (
                Replacement::ExileWithCounters(kind, n),
                Proposed::ZoneChange {
                    obj,
                    to_top,
                    controller,
                    ..
                },
            ) => {
                self.emit(Event::Replaced { by: c.def });
                Outcome::Event(Proposed::ZoneChange {
                    obj,
                    to: Zone::Exile,
                    to_top,
                    controller,
                    enter: Enter::default().add_counters(kind, n),
                })
            }
            // "put it on top of its owner's library instead" (Gravebane
            // Zombie) or "on the bottom" (Nissa's Chosen).
            (
                Replacement::IntoLibrary { top },
                Proposed::ZoneChange {
                    obj,
                    controller,
                    enter,
                    ..
                },
            ) => {
                self.emit(Event::Replaced { by: c.def });
                Outcome::Event(Proposed::ZoneChange {
                    obj,
                    to: Zone::Library,
                    to_top: top,
                    controller,
                    enter,
                })
            }
            // "reveal this card and shuffle it into its owner's library
            // instead" (Darksteel Colossus).
            (
                Replacement::ShuffleIntoLibrary,
                Proposed::ZoneChange {
                    obj,
                    controller,
                    enter,
                    ..
                },
            ) => {
                self.emit(Event::Replaced { by: c.def });
                let owner = self.objects[obj].owner;
                Outcome::ThenShuffle(
                    Proposed::ZoneChange {
                        obj,
                        to: Zone::Library,
                        to_top: true,
                        controller,
                        enter,
                    },
                    owner,
                )
            }
            (Replacement::DrawTwo, Proposed::Draw { player }) => {
                self.emit(Event::Replaced { by: c.def });
                Outcome::Events(smallvec![
                    Proposed::Draw { player },
                    Proposed::Draw { player }
                ])
            }
            (Replacement::WinGame, Proposed::Draw { player }) => {
                self.emit(Event::Replaced { by: c.def });
                self.win_game(player);
                Outcome::Nothing
            }
            (
                Replacement::EnterWithCountersIf {
                    cond,
                    kind,
                    n,
                    more,
                },
                Proposed::ZoneChange {
                    obj,
                    to,
                    to_top,
                    controller,
                    enter,
                },
            ) => {
                let enter = if self.enter_condition(cond, controller, obj) {
                    let enter = enter.add_counters(kind, n);
                    more.map_or(enter, |(kind, n)| enter.add_counters(kind, n))
                } else {
                    enter
                };
                Outcome::Event(Proposed::ZoneChange {
                    obj,
                    to,
                    to_top,
                    controller,
                    enter,
                })
            }
            (
                Replacement::EnterTappedUnless(cond),
                Proposed::ZoneChange {
                    obj,
                    to,
                    to_top,
                    controller,
                    enter,
                },
            ) => {
                let taps = !self.enter_condition(cond, controller, obj);
                Outcome::Event(Proposed::ZoneChange {
                    obj,
                    to,
                    to_top,
                    controller,
                    enter: Enter {
                        tapped: enter.tapped || taps,
                        tapped_replaced: enter.tapped_replaced || taps,
                        ..enter
                    },
                })
            }
            (
                Replacement::EnterTappedUnlessPay(life),
                Proposed::ZoneChange {
                    obj,
                    to,
                    to_top,
                    controller,
                    enter,
                },
            ) => {
                // "As this land enters, choose a basic land type. Then you
                // may pay 2 life." (Multiversal Passage): its own choice
                // comes first, kept for the zone change (not set on the
                // card yet, whose land type would take this replacement
                // away, CR 305.7).
                let def = self.objects[obj].def;
                if self.entering_chosen.is_none_or(|(o, _)| o != obj)
                    && let Some(k @ crate::card::ChoiceKind::LandType(_)) =
                        self.pool.get(def).enters_choice()
                {
                    let ch = self.choose_kind(controller, k, def);
                    self.entering_chosen = Some((obj, ch));
                }
                // CR 119.4: only a player with that much life can pay it.
                let paid = self.payable_life(controller) >= i32::try_from(life).unwrap_or(i32::MAX)
                    && self.choose_mid(
                        controller,
                        DecisionKind::YouMay { def },
                        vec![Choice::Accept, Choice::Decline],
                    ) == 0;
                if paid {
                    // What enters with it is judged by the life total from
                    // before (`rewind_entering`).
                    if self.held_enters.is_some()
                        && self.entering_life.iter().all(|(p, _)| *p != controller)
                    {
                        let before = self.player(controller).life;
                        self.entering_life.push((controller, before));
                    }
                    self.pay_life(controller, i32::try_from(life).unwrap_or(i32::MAX));
                }
                Outcome::Event(Proposed::ZoneChange {
                    obj,
                    to,
                    to_top,
                    controller,
                    enter: Enter {
                        tapped: enter.tapped || !paid,
                        tapped_replaced: enter.tapped_replaced || !paid,
                        ..enter
                    },
                })
            }
            (
                Replacement::EnterTappedUnlessReveal { filter, or, behold },
                Proposed::ZoneChange {
                    obj,
                    to,
                    to_top,
                    controller,
                    enter,
                },
            ) => {
                // CR 701.20a: a matching card in the hand (not the land
                // itself, still there while it is played), judged as
                // printed; the player chooses which, once they reveal.
                let f = self.pool.filter(filter).clone();
                let mut cards: Vec<ObjId> = Vec::new();
                for &id in &self.player(controller).hand {
                    if id != obj
                        && !cards.iter().any(|&c| self.objects[c].def == self.objects[id].def)
                        && {
                            let c = self.base_characteristics(&self.objects[id]);
                            f.matches(id, controller, &c, Some(obj), Some(controller))
                        }
                    {
                        cards.push(id);
                    }
                }
                let card = cards.first().copied();
                // "you may behold a Jace": a Jace they control will do
                // (chosen, not revealed).
                let permanent = behold && card.is_none() && {
                    let f = &f;
                    self.permanents_of(controller).any(|id| {
                        self.characteristics(id).is_some_and(|c| {
                            f.matches(id, controller, &c, Some(obj), Some(controller))
                        })
                    })
                };
                let def = self.objects[obj].def;
                let revealed = (card.is_some() || permanent)
                    && self.choose_mid(
                        controller,
                        DecisionKind::YouMay { def },
                        vec![Choice::Accept, Choice::Decline],
                    ) == 0;
                if revealed && let Some(first) = card {
                    // Which card: one of each name is offered, the first
                    // in hand first.
                    let id = if cards.len() > 1 {
                        let options: Vec<Choice> = cards
                            .iter()
                            .map(|id| Choice::Target(Target::Object(*id)))
                            .collect();
                        let k = self.choose_mid(controller, DecisionKind::ChooseCard, options);
                        cards[k.min(cards.len() - 1)]
                    } else {
                        first
                    };
                    self.reveal_in_hand(id);
                }
                // "unless you revealed a Dragon card this way or you
                // control a Dragon".
                let untapped = revealed
                    || or.is_some_and(|c| self.enter_condition(c, controller, obj));
                Outcome::Event(Proposed::ZoneChange {
                    obj,
                    to,
                    to_top,
                    controller,
                    enter: Enter {
                        tapped: enter.tapped || !untapped,
                        tapped_replaced: enter.tapped_replaced || !untapped,
                        ..enter
                    },
                })
            }
            (
                Replacement::EnterPrepared,
                Proposed::ZoneChange {
                    obj,
                    to,
                    to_top,
                    controller,
                    enter,
                },
            ) => Outcome::Event(Proposed::ZoneChange {
                obj,
                to,
                to_top,
                controller,
                enter: Enter {
                    prepared: true,
                    ..enter
                },
            }),
            (
                Replacement::EnterTapped,
                Proposed::ZoneChange {
                    obj,
                    to,
                    to_top,
                    controller,
                    enter,
                },
            ) => Outcome::Event(Proposed::ZoneChange {
                obj,
                to,
                to_top,
                controller,
                enter: Enter {
                    tapped: true,
                    tapped_replaced: true,
                    ..enter
                },
            }),
            (
                Replacement::EnterTappedAttacking,
                Proposed::ZoneChange {
                    obj,
                    to,
                    to_top,
                    controller,
                    enter,
                },
            ) => {
                self.emit(Event::Replaced { by: c.def });
                Outcome::Event(Proposed::ZoneChange {
                    obj,
                    to,
                    to_top,
                    controller,
                    enter: Enter {
                        tapped: true,
                        attacking: true,
                        ..enter
                    },
                })
            }
            (
                Replacement::EnterWithCounters { kind, n }
                | Replacement::EnterWithCountersAndType { kind, n, .. },
                Proposed::ZoneChange {
                    obj,
                    to,
                    to_top,
                    controller,
                    enter,
                },
            ) => {
                // X of the entering spell (Endless One, CR 107.3); a count
                // ("for each other creature you control", converge's "for
                // each color of mana spent to cast it") judged for the
                // entering object as it enters.
                // Another permanent's "Each other Angel you control enters
                // with ... for each Angel you already control" (Giada):
                // counted for that permanent, by its card's counts.
                let other = c.source != obj;
                // CR 614.12: its own "As this enters, choose ..." comes
                // before a count that reads the choice ("for each creature
                // you control of the chosen type", Banner of Kinship).
                if !other
                    && matches!(n, crate::card::Num::Count(_))
                    && self.entering_chosen.is_none_or(|(o, _)| o != obj)
                    && let Some(def) = self.objects.get(obj).map(|o| o.def)
                    && let Some(k) = self.pool.get(def).enters_choice()
                {
                    let ch = self.choose_kind(controller, k, def);
                    self.entering_chosen = Some((obj, ch));
                    // The count reads it from the entering object.
                    if let Some(o) = self.objects.get_mut(obj) {
                        o.chosen = ch;
                    }
                }
                let n = match n {
                    crate::card::Num::Count(_) => {
                        let ctx = EffectCtx {
                            // "for each mana from a Treasure spent to cast them" (Kalain,
                            // Reclusive Painter): the entering object.
                            trigger_obj: other.then_some(obj),
                            x: self.x_of(obj),
                            counts: other.then_some(c.def),
                            ..EffectCtx::new(if other { c.source } else { obj }, if other { c.controller } else { controller })
                        };
                        self.before_entering(|st| st.eval_num(n, &ctx))
                    }
                    // "If the chosen creature has {X} in its mana cost, that
                    // X is considered to be 0. The value of X in Altered
                    // Ego's last ability will be whatever value was chosen
                    // for X while casting Altered Ego." (its rulings): X is
                    // the spell's only for the copy exception's ability.
                    crate::card::Num::X
                        if self.objects.get(obj).is_some_and(|o| {
                            self.excepts(o.except).any(|e| self.excepts_with_x(e))
                                && matches!(c.key, Key::Ability { ability, .. }
                                    if self.pool.get(o.def).ability_ids.contains(&ability))
                        }) =>
                    {
                        0
                    }
                    n => n.eval(self.x_of(obj)),
                };
                let subtype = match c.ability.replacement {
                    Replacement::EnterWithCountersAndType { subtype, .. } => Some(subtype),
                    _ => enter.subtype,
                };
                Outcome::Event(Proposed::ZoneChange {
                    obj,
                    to,
                    to_top,
                    controller,
                    enter: Enter {
                        subtype,
                        ..enter.add_counters(kind, n)
                    },
                })
            }
            // CR 702.98a: "You may have this permanent enter with an
            // additional +1/+1 counter on it."
            // CR 702.136a: riot, "If you don't, it gains haste." Nor can
            // the counter be chosen where it can't be put (Solemnity).
            (
                Replacement::EnterWithCountersMay { kind, n, haste },
                Proposed::ZoneChange {
                    obj,
                    to,
                    to_top,
                    controller,
                    enter,
                },
            ) => {
                let def = self.objects[obj].def;
                // Asked of the layers whatever is on the battlefield: the
                // entering creature may say so of itself (Tatterkite).
                let denied = crate::layers::compute_entering(self, obj, controller)
                    .has(Keyword::CantHaveCounters);
                let take = !denied
                    && self.choose_mid(
                        controller,
                        DecisionKind::YouMay { def },
                        vec![Choice::Accept, Choice::Decline],
                    ) == 0;
                let haste = enter.haste || (haste && !take);
                let enter = if take {
                    enter.add_counters(kind, n)
                } else {
                    enter
                };
                Outcome::Event(Proposed::ZoneChange {
                    obj,
                    to,
                    to_top,
                    controller,
                    enter: Enter { haste, ..enter },
                })
            }
            (
                Replacement::EnterWithCounterChoice { kinds, cond },
                Proposed::ZoneChange {
                    obj,
                    to,
                    to_top,
                    controller,
                    enter,
                },
            ) => {
                let applies = cond
                    .is_none_or(|c| self.enter_condition(c, controller, obj));
                let enter = if applies {
                    let def = self.objects[obj].def;
                    let labels = kinds
                        .iter()
                        .map(|k| format!("enter with a {}", crate::decision::counter_label(*k)))
                        .collect();
                    let i = self.choose_mid_labeled(
                        controller,
                        DecisionKind::ChooseOption { def },
                        vec![Choice::Mode(0), Choice::Mode(1)],
                        labels,
                    );
                    enter.add_counters(kinds[i.min(1)], 1)
                } else {
                    enter
                };
                Outcome::Event(Proposed::ZoneChange {
                    obj,
                    to,
                    to_top,
                    controller,
                    enter,
                })
            }
            // "your choice of two different counters on it from among
            // menace, deathtouch, and lifelink" (Grimdancer).
            (
                Replacement::EnterWithTwoCountersOf { kinds },
                Proposed::ZoneChange {
                    obj,
                    to,
                    to_top,
                    controller,
                    enter,
                },
            ) => {
                const PAIRS: [(usize, usize); 3] = [(0, 1), (0, 2), (1, 2)];
                let def = self.objects[obj].def;
                let labels = PAIRS
                    .iter()
                    .map(|(a, b)| {
                        format!(
                            "enter with a {} and a {}",
                            crate::decision::counter_label(kinds[*a]),
                            crate::decision::counter_label(kinds[*b])
                        )
                    })
                    .collect();
                let i = self.choose_mid_labeled(
                    controller,
                    DecisionKind::ChooseOption { def },
                    vec![Choice::Mode(0), Choice::Mode(1), Choice::Mode(2)],
                    labels,
                );
                let (a, b) = PAIRS[i.min(2)];
                let enter = enter.add_counters(kinds[a], 1).add_counters(kinds[b], 1);
                Outcome::Event(Proposed::ZoneChange {
                    obj,
                    to,
                    to_top,
                    controller,
                    enter,
                })
            }
            // CR 702.82a: devour, "you may sacrifice any number of
            // creatures. This permanent enters with N times that many +1/+1
            // counters on it."
            (
                Replacement::EnterDevour { kind, n, also },
                Proposed::ZoneChange {
                    obj,
                    to,
                    to_top,
                    controller,
                    enter,
                },
            ) => {
                let eaten = self.as_before_entering(|st| {
                    let mut cands: Vec<ObjId> = st
                        .battlefield
                        .iter()
                        .copied()
                        .filter(|id| {
                            *id != obj
                                && st.objects[*id].controller == controller
                                // CR 701.21a: "This token can't be sacrificed."
                                && st.can_be_sacrificed(*id)
                                && st.characteristics(*id).is_some_and(|c| {
                                    c.types.contains(kind)
                                        || also.is_some_and(|a| c.types.contains(a))
                                })
                        })
                        .collect();
                    let eaten = st.choose_some(controller, &mut cands, Choice::Sacrifice);
                    // Sacrificed at once: each sees the others die (CR 603.10a).
                    let together = st.begin_together(eaten.len());
                    for id in &eaten {
                        st.sacrifice(*id);
                        st.enter_notes
                            .push((obj, crate::state::EnterNote::Devoured(*id)));
                    }
                    st.end_together(together);
                    eaten
                });
                let m = n * u32::try_from(eaten.len()).unwrap_or(0);
                Outcome::Event(Proposed::ZoneChange {
                    obj,
                    to,
                    to_top,
                    controller,
                    enter: enter.add_counters(CounterKind::PlusOnePlusOne, m),
                })
            }
            // CR 702.38a: amplify, "reveal any number of cards from your
            // hand that share a creature type with it. This permanent
            // enters with N +1/+1 counters on it for each card revealed
            // this way."
            (
                Replacement::EnterAmplify(n),
                Proposed::ZoneChange {
                    obj,
                    to,
                    to_top,
                    controller,
                    enter,
                },
            ) => {
                // As it will be on the battlefield (CR 614.12: a Bear too
                // under Xenograft naming Bear).
                let me = self.characteristics_entering_with(obj, controller, &enter);
                let mut cands: Vec<ObjId> = self
                    .player(controller)
                    .hand
                    .iter()
                    .copied()
                    .filter(|id| {
                        !self.entering.contains(id) && {
                            let c = self.base_characteristics(&self.objects[*id]);
                            c.subtypes
                                .iter()
                                .any(|t| t.is_creature_type() && me.has_subtype(*t))
                                || me
                                    .subtypes
                                    .iter()
                                    .any(|t| t.is_creature_type() && c.has_subtype(*t))
                        }
                    })
                    .collect();
                let shown = self.choose_some(controller, &mut cands, |card| Choice::Discard {
                    card,
                    def: crate::card::CardRef(0),
                });
                for id in &shown {
                    self.reveal_in_hand(*id);
                }
                let m = n * u32::try_from(shown.len()).unwrap_or(0);
                Outcome::Event(Proposed::ZoneChange {
                    obj,
                    to,
                    to_top,
                    controller,
                    enter: enter.add_counters(CounterKind::PlusOnePlusOne, m),
                })
            }
            // "As Mimeoplasm enters, exile up to X creature cards from your
            // graveyard. It enters with three +1/+1 counters on it for each
            // creature card exiled this way." (CR 614.1c, 607.2a).
            (
                Replacement::EnterExileGraveyard { kind, n },
                Proposed::ZoneChange {
                    obj,
                    to,
                    to_top,
                    controller,
                    enter,
                },
            ) => {
                let max = self.x_of(obj) as usize;
                let mut cands: Vec<ObjId> = self
                    .player(controller)
                    .graveyard
                    .iter()
                    .copied()
                    .filter(|id| {
                        !self.entering.contains(id)
                            && self
                                .base_characteristics(&self.objects[*id])
                                .types
                                .contains(kind)
                    })
                    .collect();
                let mut exiled = 0u32;
                while (exiled as usize) < max && !cands.is_empty() {
                    let mut options = vec![Choice::Done];
                    options.extend(cands.iter().map(|id| Choice::Target(Target::Object(*id))));
                    let k = self.choose_mid(controller, DecisionKind::ChooseCard, options.clone());
                    let Choice::Target(Target::Object(id)) = options[k] else {
                        break;
                    };
                    cands.retain(|c| *c != id);
                    let new = self.move_object(id, Zone::Exile, false);
                    // Linked to the entering object, then to the
                    // permanent it becomes (`move_object_now`).
                    self.link_exile(obj, new, false);
                    exiled += 1;
                }
                Outcome::Event(Proposed::ZoneChange {
                    obj,
                    to,
                    to_top,
                    controller,
                    enter: enter.add_counters(CounterKind::PlusOnePlusOne, n * exiled),
                })
            }
            // "As this creature enters, exile an instant or sorcery card
            // from your graveyard." (Living Lore), "exile any number of
            // creature cards" (Sutured Ghoul; CR 614.1c, 607.2a). The
            // entering card itself can't be chosen (ruling).
            (
                Replacement::EnterExileGraveyardCards { types, many, any },
                Proposed::ZoneChange {
                    obj, controller, ..
                },
            ) => {
                let mut cands: Vec<ObjId> = self
                    .players_in_game()
                    .filter(|p| any || *p == controller)
                    .flat_map(|p| self.player(p).graveyard.iter().copied())
                    .filter(|id| {
                        !self.entering.contains(id)
                            && self
                                .base_characteristics(&self.objects[*id])
                                .types
                                .intersects(types)
                    })
                    .collect();
                while !cands.is_empty() {
                    let mut options: Vec<Choice> = Vec::new();
                    if many {
                        options.push(Choice::Done);
                    }
                    options.extend(cands.iter().map(|id| Choice::Target(Target::Object(*id))));
                    let k = if options.len() == 1 {
                        0
                    } else {
                        self.choose_mid(controller, DecisionKind::ChooseCard, options.clone())
                    };
                    let Choice::Target(Target::Object(id)) = options[k] else {
                        break;
                    };
                    cands.retain(|c| *c != id);
                    let new = self.move_object(id, Zone::Exile, false);
                    self.link_exile(obj, new, false);
                    if !many {
                        break;
                    }
                }
                Outcome::Event(ev)
            }
            // "As this creature enters, mill four cards.", "As this
            // creature enters, you may return a nonland permanent you
            // control to its owner's hand. If you do, this creature enters
            // with a +1/+1 counter on it." (CR 614.1c, 614.12): the effects
            // happen now, the entering object their source; what
            // `Effect::EntersWith` gave it is taken up here.
            (
                Replacement::EnterDoing,
                Proposed::ZoneChange {
                    obj,
                    to,
                    to_top,
                    controller,
                    mut enter,
                },
            ) => {
                let mut ctx = EffectCtx {
                    x: self.x_of(obj),
                    ..EffectCtx::new(obj, controller)
                };
                // "Shimatsu enters with that many +1/+1 counters on it": what
                // these effects did "this way", apart from the resolving
                // spell's record (CR 608.2c).
                let outer = self.this_way.replace(crate::state::ThisWayLog {
                    controller: Some(controller),
                    ..Default::default()
                });
                self.as_before_entering(|st| {
                    for effect in &c.ability.then {
                        st.apply_effect(&mut ctx, effect);
                    }
                });
                self.this_way = outer;
                // "If you don't, put it into its owner's graveyard."
                // (Lotus Vale): it never enters.
                if let [crate::card::Effect::Procedure { what, .. }] = c.ability.then[..]
                    && what.instead().is_some()
                    && !ctx.did
                {
                    return Outcome::Event(Proposed::ZoneChange {
                        obj,
                        to: Zone::Graveyard,
                        to_top,
                        controller: self.objects[obj].owner,
                        enter: Enter::default(),
                    });
                }
                if !self.copy_counters.is_empty() {
                    for (_, k, n) in self.copy_counters.iter().filter(|e| e.0 == obj) {
                        enter = enter.add_counters(*k, *n);
                    }
                    self.copy_counters.retain(|e| e.0 != obj);
                }
                Outcome::Event(Proposed::ZoneChange {
                    obj,
                    to,
                    to_top,
                    controller,
                    enter,
                })
            }
            // "Creatures you control enter as a copy of this creature."
            // (Essence of the Wild), "... of enchanted creature" (Infinite
            // Reflection): its copiable values, as a Clone's (CR 707.2).
            (Replacement::EnterAsCopy { .. } | Replacement::EnterAsCopyOfChosen, ev) => {
                let there = |id: ObjId| {
                    self.objects
                        .get(id)
                        .filter(|o| o.zone == Zone::Battlefield)
                        .map(|o| (id, o))
                };
                let of = match c.ability.replacement {
                    Replacement::EnterAsCopy { attached: true } => {
                        let host = self.objects.get(c.source).and_then(|o| o.attached_to);
                        host.and_then(there)
                    }
                    // The spell's chosen creature (Mystic Reflection), or
                    // once it has left "the copiable values of the target
                    // creature as it last existed on the battlefield" (its
                    // ruling), not those of an object it has become since.
                    Replacement::EnterAsCopyOfChosen => match c.key {
                        Key::Stored(k) => match self.replacements.get(k).and_then(|e| e.redirect) {
                            Some(Target::Object(id)) => there(id)
                                .or_else(|| self.lki.get(&id).map(|l| (id, &l.object))),
                            _ => None,
                        },
                        _ => None,
                    },
                    _ => there(c.source),
                };
                let mut ev = ev;
                if let Proposed::ZoneChange {
                    obj,
                    controller,
                    enter,
                    ..
                } = &mut ev
                    && let Some((of, t)) = of
                    && of != *obj
                {
                    let (obj, controller) = (*obj, *controller);
                    let (def, except, sized) = (t.def, t.except, t.sized);
                    let def = self.undesignated_def(def, Some(obj));
                    for (k, n) in self.drop_copy_extras(obj) {
                        enter.remove_counters(k, n);
                    }
                    self.emit(Event::Replaced { by: c.def });
                    self.mark_copy(obj);
                    if self.pool.is_face_down(self.objects[obj].def) {
                        // CR 708.10: it enters as the face-down creature,
                        // and is the copy once it is turned face up.
                        self.face_status_mut(obj).under = Some(crate::state::Copiable {
                            def,
                            except,
                            sized,
                        });
                    } else {
                        let s = &mut self.objects[obj];
                        s.def = def;
                        s.except = except;
                        s.sized = sized;
                        // "... until end of turn" (Cursed Mirror): this
                        // copy effect outlasts it.
                        self.copy_eot_pending.retain(|p| p.0 != obj);
                    }
                    self.mark_back_copy(obj);
                    self.bump();
                    self.emit(Event::BecameCopy { obj, of: def });
                    self.copy_as_what_it_became(obj, controller, of, enter);
                }
                Outcome::Event(ev)
            }
            // "... it enters under your control instead." (Gather
            // Specimens).
            (
                Replacement::EnterUnderYou,
                Proposed::ZoneChange {
                    obj,
                    to,
                    to_top,
                    enter,
                    ..
                },
            ) => {
                self.emit(Event::Replaced { by: c.def });
                Outcome::Event(Proposed::ZoneChange {
                    obj,
                    to,
                    to_top,
                    controller: c.controller,
                    enter,
                })
            }
            // "This enchantment enters under the control of an opponent of
            // your choice." (Captive Audience).
            (
                Replacement::EnterUnderOpponent,
                Proposed::ZoneChange {
                    obj,
                    to,
                    to_top,
                    controller,
                    enter,
                },
            ) => {
                let opponents: Vec<PlayerId> = self
                    .players_in_game()
                    .filter(|p| *p != controller)
                    .collect();
                let def = self.objects[obj].def;
                let chosen = match opponents.as_slice() {
                    [] => controller,
                    [one] => *one,
                    many => {
                        let options = many
                            .iter()
                            .map(|p| Choice::Target(crate::state::Target::Player(*p)))
                            .collect();
                        let k = self.choose_mid(
                            controller,
                            DecisionKind::ChooseOption { def },
                            options,
                        );
                        many.get(k).copied().unwrap_or(controller)
                    }
                };
                Outcome::Event(Proposed::ZoneChange {
                    obj,
                    to,
                    to_top,
                    controller: chosen,
                    enter,
                })
            }
            // CR 702.104a: tribute, "As this creature enters, choose an
            // opponent. That player may put an additional N +1/+1 counters
            // on it as it enters."
            (
                Replacement::EnterTribute(n),
                Proposed::ZoneChange {
                    obj,
                    to,
                    to_top,
                    controller,
                    enter,
                },
            ) => {
                let opponents: Vec<PlayerId> = self
                    .players_in_game()
                    .filter(|p| *p != controller)
                    .collect();
                let def = self.objects[obj].def;
                // The opponent can't pay tribute for a creature that can't
                // have counters put on it (Solemnity's ruling).
                // Asked of the layers whatever is on the battlefield: the
                // entering creature may say so of itself (Tatterkite).
                let denied = crate::layers::compute_entering(self, obj, controller)
                    .has(Keyword::CantHaveCounters);
                let chosen = match opponents.as_slice() {
                    _ if denied => None,
                    [] => None,
                    [one] => Some(*one),
                    many => {
                        let options = many
                            .iter()
                            .map(|p| Choice::Target(crate::state::Target::Player(*p)))
                            .collect();
                        let k = self.choose_mid(
                            controller,
                            DecisionKind::ChooseOption { def },
                            options,
                        );
                        many.get(k).copied()
                    }
                };
                // "The player chosen to pay tribute puts those counters on
                // it, not the creature's controller" (its rulings).
                let tribute = chosen.filter(|p| {
                    self.choose_mid(
                        *p,
                        DecisionKind::YouMay { def },
                        vec![Choice::Accept, Choice::Decline],
                    ) == 0
                });
                if tribute.is_some() {
                    self.enter_notes
                        .push((obj, crate::state::EnterNote::TributePaid));
                }
                Outcome::Event(Proposed::ZoneChange {
                    obj,
                    to,
                    to_top,
                    controller,
                    enter: Enter {
                        tribute: tribute.map(|p| (p, n)),
                        ..enter
                    },
                })
            }
            // CR 702.155a: read ahead, the chapter to start at.
            (
                Replacement::EnterReadAhead,
                Proposed::ZoneChange {
                    obj,
                    to,
                    to_top,
                    controller,
                    enter,
                },
            ) => {
                let def = self.objects[obj].def;
                let last = self.pool.get(def).final_chapter;
                let k = if last > 1 {
                    let options = (0..usize::from(last)).map(Choice::Mode).collect();
                    let labels = (1..=last)
                        .map(|n| format!("start at chapter {n}"))
                        .collect();
                    self.choose_mid_labeled(
                        controller,
                        DecisionKind::ChooseOption { def },
                        options,
                        labels,
                    )
                } else {
                    0
                };
                // One more comes with every Saga (CR 714.3a).
                let more = u8::try_from(k).unwrap_or(0);
                Outcome::Event(Proposed::ZoneChange {
                    obj,
                    to,
                    to_top,
                    controller,
                    enter: Enter {
                        read_ahead: more,
                        ..enter
                    },
                })
            }
            // `applies` only offers matching pairs.
            (_, ev) => Outcome::Event(ev),
        };
        // CR 615.13: damage dealt at once by several sources is one event
        // to a prevention with a fixed rider (Phantom Wurm, Undergrowth
        // Champion): the rider happens once.
        let fixed_rider = match c.key {
            Key::Ability { source, ability }
                if c.ability.replacement == Replacement::Prevent
                    && matches!(
                        c.ability.then.as_slice(),
                        [crate::card::Effect::RemoveCounters {
                            count: crate::card::Num::N(_),
                            ..
                        }]
                    ) =>
            {
                Some((source, ability))
            }
            _ => None,
        };
        // "... and remove that many +1/+1 counters" (Ugin's Conjurant): once
        // too, for all that damage (`damage_riders`). So does "When damage
        // is prevented this way, ..." trigger (Phyrexian Vindicator).
        let counted_rider = match c.key {
            Key::Ability { source, ability }
                if fixed_rider.is_none()
                    && c.ability.replacement == Replacement::Prevent
                    && ev_target.is_some()
                    && self.lifelink_batch.is_some()
                    && matches!(
                        c.ability.then.first(),
                        Some(
                            crate::card::Effect::RemoveCounters { .. }
                                | crate::card::Effect::Reflexive(_)
                        )
                    ) =>
            {
                Some((source, ability))
            }
            _ => None,
        };
        // "Prevent that damage. You gain life equal to the damage prevented
        // this way." (Awe Strike): one gain for all that one source deals
        // at once.
        let life_rider = matches!(c.key, Key::Stored(_))
            && ev_target.is_some()
            && self.lifelink_batch.is_some()
            && matches!(
                c.ability.replacement,
                Replacement::Prevent | Replacement::PreventNext(_) | Replacement::PreventNextTime
            )
            && matches!(
                c.ability.then.as_slice(),
                [crate::card::Effect::GainLife { .. }]
            );
        if let Some(k) = fixed_rider
            && self.shield_batch.contains(&k)
        {
            return outcome;
        }
        if !c.ability.then.is_empty() && c.ability.replacement != Replacement::EnterDoing {
            // CR 615.5: a prevention effect's additional effects see "the
            // damage prevented this way": what the event lost (a shield
            // prevents only part, CR 615.7; unpreventable damage, none,
            // CR 615.12).
            // "Prevent that damage and <do something> that many": the
            // damage the event would have dealt, prevented or not.
            let that_much = match (c.ability.replacement, &outcome) {
                _ if c.ability.joined => that_much,
                (
                    Replacement::Prevent
                    | Replacement::PreventNext(_)
                    | Replacement::PreventNextTime,
                    Outcome::Event(Proposed::Damage { amount, .. }),
                ) => that_much.saturating_sub(*amount),
                _ => that_much,
            };
            // A spell's prevention locked to its target: "that creature"
            // in what follows is that target (Test of Faith: "For each 1
            // damage prevented this way, put a +1/+1 counter on that
            // creature").
            let targets = match (c.key, &c.ability.replaces) {
                (Key::Stored(i), _) if !self.replacements[i].then_targets.is_empty() => self
                    .replacements[i]
                    .then_targets
                    .iter()
                    .map(|(t, _)| *t)
                    .collect(),
                (
                    Key::Stored(i),
                    crate::card::Replaces::Damage {
                        to: Affects::Target(n),
                        ..
                    },
                ) => self.replacements[i]
                    .target
                    .map(|t| vec![t; n + 1])
                    .unwrap_or_default(),
                _ => Vec::new(),
            };
            let legal = match c.key {
                Key::Stored(i) if !self.replacements[i].then_targets.is_empty() => self
                    .replacements[i]
                    .then_targets
                    .iter()
                    .map(|(_, l)| *l)
                    .collect(),
                _ => vec![true; targets.len()],
            };
            let after = AfterDamage {
                source: c.source,
                controller: c.controller,
                targets,
                legal,
                damaged,
                // "... and that player mills that many cards" (Szadek,
                // Lord of Secrets): the damaged player.
                player: match &ev_target {
                    Some(Target::Player(p)) => Some(*p),
                    _ => ev_drawer,
                },
                // The damage's source: "that source's controller"
                // (`Recipient::DamageSourceController`).
                by: ev_source,
                amount: that_much,
                effects: c.ability.then.clone(),
                instead: c.ability.replacement == Replacement::DamageInstead,
            };
            if counted_rider.is_some() || life_rider {
                let ability = counted_rider.map(|k| k.1);
                match self.damage_riders.iter_mut().find(|(a, r)| {
                    *a == ability
                        && r.source == after.source
                        && if life_rider {
                            r.by == after.by
                        } else {
                            r.damaged == damaged
                        }
                }) {
                    Some((_, r)) => r.amount = r.amount.saturating_add(after.amount),
                    None => self.damage_riders.push((ability, after)),
                }
            } else if ev_target.is_some() {
                self.after_damage(after);
            } else {
                if let (Key::Stored(i), Replaces::Draw { next: true, .. }) =
                    (c.key, &c.ability.replaces)
                {
                    self.replacements[i].remaining = 0;
                }
                self.after_damage_now(after);
            }
        }
        if let Some(k) = fixed_rider.or(counted_rider)
            && !self.shield_batch.contains(&k)
        {
            self.shield_batch.push(k);
        }
        outcome
    }

    /// The life gained for damage a shield prevented, which the damage event
    /// holds beside the rest's results (CR 120.4d, Worship and Awe Strike):
    /// before the life that damage costs.
    #[cold]
    pub(super) fn follow_life_riders(&mut self) {
        let (life, others): (Vec<_>, Vec<_>) = std::mem::take(&mut self.damage_riders)
            .into_iter()
            .partition(|(a, _)| a.is_none());
        self.damage_riders = others;
        for (_, after) in life {
            self.after_damage(after);
        }
    }

    /// The damage dealt at once is done: what follows its prevention, once
    /// for all of it (`GameState::damage_riders`).
    pub(super) fn follow_damage_riders(&mut self) {
        for (_, after) in std::mem::take(&mut self.damage_riders) {
            self.after_damage(after);
        }
    }

    /// The effects that follow replaced or prevented damage (CR 615.5).
    /// Damage they deal may be prevented in turn, with effects of its own
    /// that deal damage (two Channel Harms, each aimed at the other
    /// player's creature): past `AFTER_DAMAGE_DEPTH` of these inside one
    /// another they wait here for the outermost to finish instead of
    /// recursing, so no number of them can exhaust the native stack.
    fn after_damage(&mut self, after: AfterDamage) {
        // A question is open: the action is rolled back to ask it, and
        // nothing from here on is kept.
        if self.mid.pending.is_some() {
            return;
        }
        if self.after_damage_depth >= AFTER_DAMAGE_DEPTH {
            self.after_damage_waiting.push_back(after);
            return;
        }
        self.after_damage_depth += 1;
        self.after_damage_now(after);
        self.after_damage_depth -= 1;
        if self.after_damage_depth > 0 {
            return;
        }
        let mut done = 0;
        while let Some(next) = self.after_damage_waiting.pop_front() {
            if self.mid.pending.is_some() {
                self.after_damage_waiting.clear();
                break;
            }
            done += 1;
            // CR 104.4b: a loop of mandatory actions is a draw.
            if done > MAX_AFTER_DAMAGE {
                self.after_damage_waiting.clear();
                self.resolutions_this_turn = crate::state::MAX_RESOLUTIONS_PER_TURN;
                break;
            }
            // CR 732.2a: a loop a player can leave is repeated a finite
            // number of times. They have said yes that often: it stops.
            if done > MAX_AFTER_DAMAGE_MAY
                && matches!(next.effects.as_slice(), [crate::card::Effect::YouMay(_)])
            {
                continue;
            }
            self.after_damage_depth = AFTER_DAMAGE_DEPTH;
            self.after_damage_now(next);
            self.after_damage_depth = 0;
        }
    }

    /// Carry out what follows a replaced event (`after_damage`; a replaced
    /// draw's too).
    fn after_damage_now(&mut self, after: AfterDamage) {
        let AfterDamage {
            source,
            controller,
            targets,
            legal,
            damaged,
            player,
            by,
            amount,
            effects,
            instead,
        } = after;
        // These see what has changed, unlike the rest of the damage dealt at
        // once (`GameState::damage_frozen`).
        let judging = std::mem::replace(&mut self.damage_judging, false);
        let mut ctx = EffectCtx {
            targets,
            legal,
            trigger_obj: damaged,
            trigger_player: player,
            trigger_other: by,
            trigger_amount: amount,
            ..EffectCtx::new(source, controller)
        };
        // Damage these deal is another event: what has applied to the rest
        // of the damage being dealt at once (CR 615.13) is kept aside.
        let batch = std::mem::take(&mut self.shield_batch);
        let counters = std::mem::take(&mut self.shield_counter_batch);
        let next_time = std::mem::take(&mut self.next_time_batch);
        let ahead = std::mem::take(&mut self.damage_ahead);
        let riders = std::mem::take(&mut self.damage_riders);
        // While damage is dealt at once: what these effects sacrifice
        // (`GameState::damage_sacrificed`).
        let there: Vec<ObjId> = if instead && self.lifelink_batch.is_some() {
            self.battlefield.clone()
        } else {
            Vec::new()
        };
        for effect in &effects {
            self.next_time_batch.clear();
            // "... remove that many +1/+1 counters from it. When one or
            // more counters are removed from this creature this way,
            // it deals that much damage to any target." (Magma
            // Pummeler): the reflexive ability triggers only if a counter
            // was removed, and "that much" stays the damage (its
            // ruling: more damage than counters still deals all of it).
            if let crate::card::Effect::RemoveCounters { kind, to, .. } = effect
                && let Some(id) = self.recipients(&ctx, *to).first().and_then(|t| match t {
                    Target::Object(id) => Some(*id),
                    Target::Player(_) => None,
                })
            {
                let before = self.objects.get(id).map_or(0, |o| o.counters(*kind));
                self.apply_effect(&mut ctx, effect);
                let after = self.objects.get(id).map_or(0, |o| o.counters(*kind));
                ctx.did = after < before;
                continue;
            }
            self.apply_effect(&mut ctx, effect);
        }
        self.shield_batch = batch;
        self.shield_counter_batch = counters;
        self.next_time_batch = next_time;
        self.damage_ahead = ahead;
        self.damage_judging = judging;
        self.damage_riders = riders;
        // "instead put that many +1/+1 counters on Szadek" in the middle
        // of combat damage: what the effects changed is read afresh.
        if instead {
            self.cbump();
            let objects = &self.objects;
            self.damage_sacrificed
                .extend(there.into_iter().filter(|id| !objects.contains_key(*id)));
        }
    }

    /// The stored "next time" shield `key` is used up by the damage being
    /// dealt now (`GameState::next_time_batch`). Whether it had applied to
    /// some of it already.
    fn use_next_time(&mut self, key: Key) -> bool {
        let Key::Stored(i) = key else {
            return false;
        };
        let e = &mut self.replacements[i];
        e.remaining = 0;
        let id = e.timestamp;
        if self.next_time_batch.contains(&id) {
            return true;
        }
        self.next_time_batch.push(id);
        false
    }

    /// Whether damage can be redirected to `t` (CR 614.9): a creature,
    /// planeswalker or battle on the battlefield, or a player still in the
    /// game.
    fn can_be_redirected_to(&self, t: Target) -> bool {
        match t {
            Target::Player(p) => self.player(p).lost.is_none(),
            Target::Object(id) => self.can_be_dealt_damage(id),
        }
    }

    /// Whether these candidates are all plain "enters tapped" (also
    /// conditional: the condition reads no other replacement's result)
    /// and "enters with counters" effects, whose order changes nothing;
    /// nor does compleated's among them (it takes from the counters the
    /// planeswalker's own rules give).
    /// An object's own exile and others that only exile it (Rest in Peace)
    /// do the same too, but for one that keeps track of the card.
    fn commute(&self, candidates: &[Candidate]) -> bool {
        if candidates[0].key == Key::OwnExile
            && candidates[1..].iter().all(|c| {
                c.ability.replacement == Replacement::Instead(Zone::Exile)
                    && c.ability.then.is_empty()
                    && !c.ability.may
                    && !self.pool.get(c.def).links_exile
            })
        {
            return true;
        }
        // Two doublings of a loss of life (two Bloodletters of Aclazotz):
        // nothing to ask, also while a cost is being paid.
        if candidates.iter().all(|c| {
            c.ability.then.is_empty()
                && !c.ability.may
                && matches!(c.ability.replaces, Replaces::LoseLife { .. })
                && c.ability.replacement == Replacement::Double
        }) {
            return true;
        }
        candidates
            .iter()
            .filter(|c| c.key != Key::Compleated)
            .all(|c| {
                c.ability.then.is_empty()
                    && matches!(
                        c.ability.replaces,
                        crate::card::Replaces::Enters | crate::card::Replaces::OthersEnter { .. }
                    )
                    && matches!(
                        c.ability.replacement,
                        crate::card::Replacement::EnterTapped
                            | crate::card::Replacement::EnterTappedAttacking
                            | crate::card::Replacement::EnterTappedUnless(_)
                            | crate::card::Replacement::EnterPrepared
                            | crate::card::Replacement::EnterWithCounters { .. }
                            | crate::card::Replacement::EnterWithCountersAndType { .. }
                            | crate::card::Replacement::EnterWithCountersIf { .. }
                            | crate::card::Replacement::EnterWithCountersMay { .. }
                    )
            })
    }

    // ----- decisions in the middle of an event ------------------------------------

    /// The card whose effect exiles the resolving `spell` to do something
    /// with it later (Feather, the Redeemed).
    fn later_source(&self, spell: ObjId) -> Option<CardRef> {
        let e = self
            .exile_then_on_resolve
            .iter()
            .find(|e| e.spell == spell)?;
        self.objects
            .get(e.source)
            .map(|o| o.def)
            .or_else(|| self.lki.get(&e.source).map(|l| l.object.def))
    }

    /// CR 616.1: the affected player chooses which of several applicable
    /// effects applies next.
    fn choose_replacement(&mut self, player: PlayerId, candidates: &[Candidate]) -> usize {
        let options = candidates
            .iter()
            .enumerate()
            .map(|(index, c)| Choice::Replacement { index, def: c.def })
            .collect();
        // Several of the spell's own ways have only its name.
        let labels = if candidates.iter().any(|c| matches!(c.key, Key::Own(_))) {
            candidates
                .iter()
                .map(|c| match c.key {
                    Key::Own(w) => w.label().to_owned(),
                    _ => self.pool.get(c.def).name.clone(),
                })
                .collect()
        } else {
            Vec::new()
        };
        self.choose_mid_labeled(player, DecisionKind::ChooseReplacement, options, labels)
    }

    /// "Any number of" `cands`, chosen one at a time as an event is
    /// applied (devour, amplify): the first option, the default, is to
    /// stop.
    fn choose_some(
        &mut self,
        player: PlayerId,
        cands: &mut Vec<ObjId>,
        option: impl Fn(ObjId) -> Choice,
    ) -> Vec<ObjId> {
        let mut out = Vec::new();
        while !cands.is_empty() {
            let mut options = vec![Choice::Done];
            options.extend(cands.iter().map(|id| match option(*id) {
                Choice::Discard { card, .. } => Choice::Discard {
                    card,
                    def: self.objects[card].def,
                },
                c => c,
            }));
            let k = self.choose_mid(player, DecisionKind::ChooseCard, options.clone());
            let (Choice::Sacrifice(id) | Choice::Discard { card: id, .. }) = options[k] else {
                break;
            };
            cands.retain(|c| *c != id);
            out.push(id);
        }
        out
    }

    /// A decision needed while an event is being applied. On a replay the
    /// recorded answer is used; otherwise the question is recorded, the
    /// first option stands for now, and the `Engine` rolls back and asks.
    pub(super) fn choose_mid(
        &mut self,
        player: PlayerId,
        kind: DecisionKind,
        options: Vec<Choice>,
    ) -> usize {
        self.choose_mid_labeled(player, kind, options, Vec::new())
    }

    /// `choose_mid` with what each option means (`Decision::labels`), for
    /// options that don't say it themselves (`Choice::Mode`).
    pub(super) fn choose_mid_labeled(
        &mut self,
        player: PlayerId,
        kind: DecisionKind,
        options: Vec<Choice>,
        labels: Vec<String>,
    ) -> usize {
        if let Some(k) = self.settled_mid(kind, options.len()) {
            return k;
        }
        // What the player has looked at so far (CR 701.20a, 401.2):
        // they decide knowing it.
        let bit = 1u8 << player.index().min(7);
        self.mid.seen = self
            .objects
            .iter()
            .filter(|(_, o)| o.revealed & bit != 0 && matches!(o.zone, Zone::Library | Zone::Hand))
            .map(|(id, o)| (id, o.zone))
            .collect();
        self.mid.pending = Some(Decision {
            player,
            kind,
            options,
            labels,
        });
        0
    }

    /// The option a mid-event question among `count` takes without being
    /// put to the player: the answer already given, when the action is
    /// replayed with it, or the first when the question can't be asked now.
    /// `None` when `choose_mid_labeled` would ask.
    pub(super) fn settled_mid(&mut self, kind: DecisionKind, count: usize) -> Option<usize> {
        if let Some(a) = self.mid.answers.get(self.mid.next).copied() {
            self.mid.next += 1;
            return Some((a as usize).min(count - 1));
        }
        // No snapshot was taken for this action
        // (`may_need_mid_decision` didn't foresee the question): asking
        // would leave the action half applied. The first option stands.
        if !self.mid.armed {
            debug_assert!(false, "mid-event decision without a snapshot: {kind:?}");
            return Some(0);
        }
        self.mid.pending.is_some().then_some(0)
    }

    /// CR 104.2b: an effect makes `winner` win; every opponent leaves the
    /// game.
    pub(super) fn win_game(&mut self, winner: PlayerId) {
        // CR 104.1: the game is over once a player has won, though the rest
        // of the effect is still carried out here (two Laboratory Maniacs
        // and "each player draws a card"). A player who has lost can't win.
        if self.player(winner).lost.is_some() || self.players_in_game().all(|p| p == winner) {
            return;
        }
        // "Your opponents can't win the game" (Platinum Angel).
        if self
            .players_in_game()
            .any(|p| p != winner && self.opponents_cant_win(p))
        {
            return;
        }
        // CR 104.1: the game ends at once. No opponent "would lose the
        // game", so nothing replaces it: "If an effect states that an
        // opponent wins the game, Exquisite Archangel's ability doesn't
        // apply" (Lich's Mirror has the same ruling).
        let losers: Vec<PlayerId> = self.players_in_game().filter(|p| *p != winner).collect();
        self.emit(Event::PlayerWon { player: winner });
        for p in losers {
            self.player_mut(p).lost = Some(LossReason::OpponentWon);
            self.emit(Event::PlayerLost {
                player: p,
                reason: LossReason::OpponentWon,
            });
        }
        self.cbump();
    }
}

impl GameState {
    /// "If you would lose the game, instead exile this creature and your
    /// life total becomes equal to your starting life total." (Exquisite
    /// Archangel; CR 614.1a): `p` would lose; if a permanent they control
    /// has that ability, it is exiled, their life total becomes the
    /// starting one (CR 119.5: gained or lost), and they don't lose.
    pub(super) fn lose_instead(&mut self, p: PlayerId) -> bool {
        let Some((src, kind)) = self.loss_replacement(p) else {
            return false;
        };
        self.lose_instead_sparing(p, src, kind, &[]);
        true
    }

    /// The permanent whose ability replaces `p`'s loss of the game, and
    /// which kind it is; of several, the one `p` chooses (CR 616.1), but
    /// for two that would shuffle everything away alike.
    pub(super) fn loss_replacement(
        &mut self,
        p: PlayerId,
    ) -> Option<(ObjId, crate::card::PlayerStaticKind)> {
        use crate::card::PlayerStaticKind as K;
        if self.player_static_sources == 0 || !self.pool.loss_replacers {
            return None;
        }
        let found: Vec<(ObjId, K)> = self
            .player_statics_of()
            .filter(|(who, kind, src)| {
                *who == p
                    && matches!(kind, K::ExileInsteadOfLosing | K::ShuffleInsteadOfLosing)
                    && self
                        .objects
                        .get(*src)
                        .is_some_and(|o| o.zone == Zone::Battlefield)
            })
            .map(|(_, kind, src)| (src, kind))
            .collect();
        if found.len() < 2 || found.iter().all(|(_, k)| *k == K::ShuffleInsteadOfLosing) {
            return found.first().copied();
        }
        let options = found
            .iter()
            .enumerate()
            .map(|(index, (src, _))| Choice::Replacement {
                index,
                def: self.objects[*src].def,
            })
            .collect();
        let k = self.choose_mid(p, DecisionKind::ChooseReplacement, options);
        found.get(k).copied()
    }

    /// The replacement of `p`'s loss that `src` gives, leaving the
    /// permanents in `spared` where they are (they are put into the
    /// graveyard by the same check of state-based actions instead, the
    /// choice the rulings of Lich's Mirror and Exquisite Archangel give).
    pub(super) fn lose_instead_sparing(
        &mut self,
        p: PlayerId,
        src: ObjId,
        kind: crate::card::PlayerStaticKind,
        spared: &[ObjId],
    ) {
        let goal = if kind == crate::card::PlayerStaticKind::ShuffleInsteadOfLosing {
            // Lich's Mirror: the hand, the graveyard, and every permanent
            // the player owns (tokens too, which then cease to exist),
            // whoever controls it; then seven cards and a life total of
            // 20, gained or lost (CR 119.5). Spells and exiled cards stay.
            let mut cards: Vec<ObjId> = self.player(p).hand.clone();
            cards.extend(self.player(p).graveyard.iter().copied());
            cards.extend(
                self.battlefield
                    .iter()
                    .copied()
                    .filter(|id| self.objects[*id].owner == p && !spared.contains(id)),
            );
            let together = self.begin_together(cards.len());
            for id in cards {
                if self.objects.get(id).is_some_and(|o| o.owner == p) {
                    self.move_object(id, Zone::Library, true);
                }
            }
            self.end_together(together);
            self.shuffle_library(p);
            // CR 704.5b: the draw that brought it here is dealt with.
            self.player_mut(p).drew_from_empty_library = false;
            self.draw_n(p, 7);
            20
        } else {
            if !spared.contains(&src) {
                self.move_object(src, Zone::Exile, true);
            }
            self.starting_life
        };
        let life = self.player(p).life;
        if life < goal {
            self.gain_life(p, (goal - life).unsigned_abs());
        } else if life > goal {
            self.lose_life(p, (life - goal).unsigned_abs());
        }
        // CR 704.5b: the draw from an empty library has been dealt with
        // (Lich's Mirror's own seven draws, made after, still count).
        if kind == crate::card::PlayerStaticKind::ExileInsteadOfLosing {
            self.player_mut(p).drew_from_empty_library = false;
        }
    }

    /// The static replacement abilities of permanents on the battlefield
    /// that `pick` accepts and whose condition holds, as (source,
    /// controller, definition, ability). Nothing to scan without a
    /// replacement source.
    fn event_replacements(
        &self,
        pick: impl Fn(&Self, &ReplacementAbility, ObjId, PlayerId) -> bool,
    ) -> SmallVec<[(ObjId, PlayerId, CardRef, ReplacementAbility); 1]> {
        let mut out = SmallVec::new();
        if self.replacement_sources == 0 {
            return out;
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
            for ability in c.abilities.iter().copied() {
                let AbilityDef::Replacement(r) = self.pool.ability(ability) else {
                    continue;
                };
                if r.condition
                    .is_some_and(|k| !self.condition_now(self.pool.condition(k), o.controller, *id))
                {
                    continue;
                }
                if pick(self, r, *id, o.controller) {
                    out.push((*id, o.controller, o.def, r.clone()));
                }
            }
        }
        out
    }

    /// Draw `n` cards, one at a time (CR 121.2), after the replacements
    /// of the whole instruction: "if you would draw one or more cards, you
    /// draw that many cards plus one instead" (Quantum Riddler).
    /// The cards drawn, but none that a replacement drew instead: "draw
    /// two cards, then discard one of them" isn't about those (CR 121.6c).
    pub(super) fn draw_n(&mut self, p: PlayerId, n: u32) -> SmallVec<[ObjId; 4]> {
        let mut applied = Applied::new();
        let n = self.draw_many(p, n, &mut applied);
        let outer = self.replacing_draw.len();
        self.replacing_draw.extend(applied_abilities(&applied));
        let mut drawn = SmallVec::new();
        for _ in 0..n {
            drawn.extend(self.draw(p));
        }
        self.replacing_draw.truncate(outer);
        if !applied.is_empty() {
            drawn.clear();
        }
        drawn
    }

    /// How many cards `p` draws when an instruction would have them draw
    /// `n` ("if you would draw one or more cards, you draw that many cards
    /// plus one instead", Quantum Riddler). What applies is added to
    /// `applied`; nothing there, or already replacing this draw, applies
    /// again (CR 614.5).
    fn draw_many(&mut self, p: PlayerId, n: u32, applied: &mut Applied) -> u32 {
        if self.replacement_sources == 0 || n == 0 {
            return n;
        }
        let found = self.event_replacements(
            |_, r, _, ctl| matches!(r.replaces, Replaces::DrawMany { whose } if who_ok(whose, ctl, p)),
        );
        let mut count = n;
        let mut now = Applied::new();
        for (source, _, by, found) in found {
            let Some(ability) = self.characteristics(source).and_then(|chars| {
                chars.abilities.iter().copied().find(|id| {
                    matches!(self.pool.ability(*id), AbilityDef::Replacement(own) if *own == found)
                })
            }) else {
                continue;
            };
            let key = Key::Ability { source, ability };
            if applied.contains(&key) || self.replacing_draw.contains(&(source, ability)) {
                continue;
            }
            now.push(key);
            count = many(found.replacement, count);
            self.emit(Event::Replaced { by });
        }
        applied.extend(now);
        count
    }

    /// How many cards `p` mills when an instruction would mill `n` (CR
    /// 701.13): "they mill that many cards plus four instead" (The Water
    /// Crystal), "twice that many" (Bruvac). The milling player chooses
    /// which applies next (CR 616.1); the first option (the default) is
    /// doubling, which mills the fewer.
    pub(super) fn mill_count(&mut self, p: PlayerId, n: u32) -> u32 {
        if self.replacement_sources == 0 || n == 0 {
            return n;
        }
        let mut found = self.event_replacements(
            |_, r, _, ctl| matches!(r.replaces, Replaces::Mill { whose } if who_ok(whose, ctl, p)),
        );
        let times = |r: Replacement| matches!(r, Replacement::Double | Replacement::Triple);
        found.sort_by_key(|(_, _, _, r)| !times(r.replacement));
        let mut n = n;
        while !found.is_empty() {
            // Only multiplying and adding in turn differ by their order.
            let mixed = found.iter().any(|f| times(f.3.replacement))
                && found.iter().any(|f| !times(f.3.replacement));
            let pick = if mixed {
                let options = found
                    .iter()
                    .enumerate()
                    .map(|(index, f)| Choice::Replacement { index, def: f.2 })
                    .collect();
                self.choose_mid(p, DecisionKind::ChooseReplacement, options)
            } else {
                0
            };
            let (_, _, by, r) = found.remove(pick);
            n = many(r.replacement, n);
            self.emit(Event::Replaced { by });
        }
        n
    }

    /// "If a creature you control would connive, instead you draw a card,
    /// then that creature connives." (Leader, Super-Genius), "... would
    /// explore, instead you scry 1, then that creature explores." (Twists
    /// and Turns): each such ability's effects, before `id` connives
    /// (`explore` false) or explores. Each applies once (CR 614.5).
    pub(super) fn before_connive_or_explore(&mut self, id: ObjId, explore: bool) {
        if self.replacement_sources == 0 {
            return;
        }
        let found = self.event_replacements(|s, r, src, ctl| match &r.replaces {
            Replaces::Connive { what } if !explore => s.filter_matches(what, id, src, ctl),
            Replaces::Explore { what } if explore => s.filter_matches(what, id, src, ctl),
            _ => false,
        });
        for (source, controller, by, r) in found {
            self.emit(Event::Replaced { by });
            let mut ctx = EffectCtx {
                trigger_obj: Some(id),
                ..EffectCtx::new(source, controller)
            };
            for effect in &r.then {
                self.apply_effect(&mut ctx, effect);
            }
        }
    }

    /// Whether condition `k` of how `obj` enters under `controller` holds
    /// ("unless you control a Mountain"): judged before it is on the
    /// battlefield, so without what enters at the same time (CR 614.12).
    pub(super) fn enter_condition(&self, k: u16, controller: PlayerId, obj: ObjId) -> bool {
        let cond = self.pool.condition(k);
        // "if it's a creature" (Spark Double): the permanent as it would
        // exist on the battlefield, its own static abilities applied (a
        // copy of Gideon Blackblade in its controller's turn).
        let holds = |st: &Self| {
            if let crate::card::StaticCondition::SourceIs(filter) = cond {
                let c = crate::layers::compute_entering(st, obj, controller);
                return filter.matches(obj, controller, &c, Some(obj), Some(controller))
                    && st.status_ok(filter, obj);
            }
            st.condition_now(cond, controller, obj)
        };
        if !self.entering_together() {
            return holds(self);
        }
        let mut before = self.clone();
        before.rewind_entering();
        holds(&before)
    }

    /// The source of "Lands you control enter untapped." (Spelunking)
    /// that applies to a land `controller` controls entering, if any.
    pub(super) fn enters_untapped(&self, obj: ObjId, controller: PlayerId) -> Option<CardRef> {
        if !self.objects.contains_key(obj) {
            return None;
        }
        // The land it would be (CR 614.12), worked out once, if asked.
        let chars = std::cell::OnceCell::new();
        let together = self.entering_together();
        self.event_replacements(|_, r, src, ctl| {
            r.replacement == Replacement::EnterUntapped
                && !(together && self.entered_together(src))
                && matches!(&r.replaces, Replaces::OthersEnter { what }
                if self.with_source_chosen(what, src).matches(
                    obj,
                    controller,
                    chars.get_or_init(|| self.entering_characteristics(obj, controller)),
                    Some(src),
                    Some(ctl),
                ))
        })
        .first()
        .map(|(_, _, def, _)| *def)
    }

    /// What `f` finds as a permanent enters: what enters at the same time
    /// isn't on the battlefield yet (CR 614.12,
    /// `GameState::entered_together`), but where it came from.
    fn before_entering<T>(&self, f: impl FnOnce(&Self) -> T) -> T {
        if !self.entering_together() {
            return f(self);
        }
        let mut before = self.clone();
        before.rewind_entering();
        f(&before)
    }

    /// Takes what has entered in the event now being carried out
    /// (`GameState::entered_together`) off the battlefield, and puts the
    /// cards that came from a graveyard, a hand or exile back there: "if it
    /// enters the battlefield at the same time as another Zombie card
    /// enters the battlefield from your graveyard, the ability will count
    /// that other Zombie" (Diregraf Colossus's ruling; CR 614.12). For a
    /// copy of the state: the cards that are back are new objects, each
    /// listed with the object it was.
    fn rewind_entering(&mut self) -> Vec<(ObjId, ObjId)> {
        let there = self
            .battlefield
            .iter()
            .copied()
            .filter(|id| !self.entered_together(*id))
            .collect();
        self.battlefield = there;
        for (p, life) in std::mem::take(&mut self.entering_life) {
            self.player_mut(p).life = life;
        }
        let from: Vec<(ObjId, Zone)> = self
            .held_enters
            .iter()
            .flatten()
            .filter_map(|e| match e {
                Event::ZoneChange {
                    old,
                    from: from @ (Zone::Graveyard | Zone::Hand | Zone::Exile),
                    to: Zone::Battlefield,
                    ..
                } => Some((*old, *from)),
                _ => None,
            })
            .collect();
        let mut back = Vec::new();
        for (id, zone) in from {
            let Some(l) = self.lki.get(&id) else {
                continue;
            };
            if l.object.kind != crate::state::ObjKind::Card {
                continue;
            }
            // The card itself, not what it enters as a copy of.
            let mut o = l.object.clone();
            o.zone = zone;
            o.def = o.card;
            o.except = None;
            o.sized = crate::state::TokenSize::PRINTED;
            let owner = o.owner;
            let new = self.objects.insert(o);
            self.player_mut(owner).zone_mut(zone).push(new);
            back.push((new, id));
        }
        self.cbump();
        back
    }

    /// CR 614.12: the characteristics `obj` would have on the battlefield
    /// under `controller`, for the replacement effects of other permanents
    /// that modify how it enters ("Each other Warrior creature you control
    /// enters with an additional +1/+1 counter on it" beside Xenograft
    /// naming Warrior): the continuous effects that already exist and
    /// would apply to it there, and its own static abilities, through the
    /// layers (`layers::compute_entering`). A permanent the same
    /// instruction put onto the battlefield isn't there yet
    /// (`GameState::entered_together`). With no type- or color-changing
    /// static on the battlefield or on the card itself (`DefFlags::
    /// TYPE_STATICS`), its printed values and the types it has off the
    /// battlefield, without a layer pass.
    pub(super) fn entering_characteristics(
        &self,
        obj: ObjId,
        controller: PlayerId,
    ) -> crate::state::Characteristics {
        let o = &self.objects[obj];
        // (Nor if the instruction says what it enters as, Dance of the Manse.)
        let as_said = self
            .this_way
            .as_ref()
            .is_some_and(|w| w.entering_as.contains(&obj));
        if self.type_static_sources == 0 && !self.flags_of(o).has_type_statics() && !as_said {
            // (With a token copy's exceptions: "except it's an artifact in
            // addition to its other types", CR 707.9b.)
            let mut c = self.printed_with_except(o.def, o.except, o.sized);
            self.add_zone_types_for(controller, &mut c);
            return c;
        }
        crate::layers::compute_entering(self, obj, controller)
    }

    /// `entering_characteristics`, with what a replacement effect that has
    /// already applied has it enter as ("and as a Mutant in addition to its
    /// other types", Master Biomancer), which others then see (CR 614.12,
    /// 616.1f: Metallic Mimic naming Mutant).
    fn characteristics_entering_with(
        &self,
        obj: ObjId,
        controller: PlayerId,
        enter: &Enter,
    ) -> crate::state::Characteristics {
        let mut c = self.entering_characteristics(obj, controller);
        if let Some(t) = enter.subtype
            && !c.subtypes.contains(&t)
        {
            c.subtypes.push(t);
        }
        c
    }

    /// `f` as a permanent enters, with what enters at the same time left
    /// off the battlefield while it runs: what `f` has chosen or done
    /// happens before any of them enters (CR 614.12a, 614.13a: Lotus Vale
    /// can't sacrifice a land, nor Rescuer Sphinx return a permanent,
    /// entering with it), and an instruction inside `f` doesn't take them
    /// to have entered (`apply_effect` releases held enters events).
    fn as_before_entering<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        if !self.entering_together() {
            return f(self);
        }
        let (before, together): (Vec<ObjId>, Vec<ObjId>) = self
            .battlefield
            .iter()
            .copied()
            .partition(|id| !self.entered_together(*id));
        let held = self.held_enters.take();
        let keep = std::mem::replace(&mut self.held_keep, false);
        self.battlefield = before;
        self.cbump();
        let out = f(self);
        self.battlefield.extend(together);
        self.held_enters = held;
        self.held_keep = keep;
        self.cbump();
        out
    }
}

/// Whether a replacement of `whose` events, controlled by `ctl`, covers
/// player `p`'s.
fn who_ok(whose: crate::card::Who, ctl: PlayerId, p: PlayerId) -> bool {
    match whose {
        crate::card::Who::Any => true,
        crate::card::Who::You => p == ctl,
        crate::card::Who::Opponents => p != ctl,
    }
}

/// A count after a replacement of "one or more": twice, three times,
/// plus one, plus N.
/// The static abilities among what applied to an event.
fn applied_abilities(applied: &Applied) -> impl Iterator<Item = (ObjId, AbilityId)> + '_ {
    applied.iter().filter_map(|k| match *k {
        Key::Ability { source, ability } => Some((source, ability)),
        _ => None,
    })
}

fn many(r: Replacement, n: u32) -> u32 {
    match r {
        Replacement::Double => n.saturating_mul(2),
        Replacement::Triple => n.saturating_mul(3),
        Replacement::PlusOne => n.saturating_add(1),
        Replacement::PlusN { n: k, .. } => n.saturating_add(k),
        _ => n,
    }
}
