//! Abilities a permanent gives cards in a hand or graveyard (CR 113.6b;
//! `AbilityDef::CardGrant`): a way to cast them ("Each instant and sorcery
//! card in your graveyard has flashback.", "... in your hand have warp
//! {2}{R}.") or an activated ability ("Each Sliver card in each player's
//! hand has slivercycling {3}."), offered beside the cards' own.

use super::{CostBasis, LazySources, Sources, Spend};
use crate::card::{
    AbilityDef, AbilityId, ActivatedAbility, ActivatedKeyword, CardGrant, CardType, Cost,
    GrantedWay, GraveRider, ObjFilter, PaidFor, SacCost, TypeSet,
};
use crate::decision::{Choice, GRANTED_PROTOTYPED, GRANTED_WHOLE};
use crate::ids::{ObjId, PlayerId};
use crate::mana::ManaCost;
use crate::state::{AltCast, GameState, StaticKinds, Zone};

/// A granted way's cost (`GrantedWay`): the card's mana cost, or one
/// written.
#[derive(Clone, Copy)]
pub(in crate::engine) enum GrantCost<'a> {
    Mana,
    Fixed(&'a ManaCost),
}

impl<'a> GrantCost<'a> {
    fn of(c: Option<&'a ManaCost>) -> Self {
        c.map_or(GrantCost::Mana, GrantCost::Fixed)
    }

    /// The cost written, if any.
    fn fixed(self) -> Option<&'a ManaCost> {
        match self {
            GrantCost::Mana => None,
            GrantCost::Fixed(c) => Some(c),
        }
    }
}

/// Retrace's additional cost: a land card discarded (CR 702.81a).
static RETRACE_COST: std::sync::LazyLock<Cost> = std::sync::LazyLock::new(|| Cost {
    discard: 1,
    discard_filter: Some(ObjFilter {
        types: TypeSet::of([CardType::Land]),
        ..ObjFilter::default()
    }),
    ..Cost::default()
});

/// Jump-start's additional cost: a card discarded (CR 702.133a).
static JUMP_START_COST: std::sync::LazyLock<Cost> = std::sync::LazyLock::new(|| Cost {
    discard: 1,
    ..Cost::default()
});

/// Beam me up's creature returned (`AltCast::BeamMeUp`).
static BEAM_ME_UP_COST: std::sync::LazyLock<Cost> =
    std::sync::LazyLock::new(crate::card::beam_me_up_cost);

/// The additional cost of a way a grant gives (`AltCast::Retrace`,
/// `AltCast::JumpStart`), `None` for any other way.
pub(in crate::engine) fn granted_way_additional(alt: AltCast) -> Option<&'static Cost> {
    match alt {
        AltCast::Retrace => Some(&RETRACE_COST),
        // "by discarding a card rather than paying its mana cost": the
        // same discard (CR 118.9).
        AltCast::JumpStart | AltCast::DiscardCost => Some(&JUMP_START_COST),
        AltCast::BeamMeUp => Some(&BEAM_ME_UP_COST),
        _ => None,
    }
}

impl GameState {
    /// Whether a card grant could be in force: some card in the pool has
    /// one and a player-level static source is on the battlefield. Free
    /// in a game without such cards.
    #[inline]
    pub(in crate::engine) fn card_grants_live(&self) -> bool {
        self.pool.card_grants && self.static_in_play(StaticKinds::CARD_GRANT)
            || !self.grave_turn_grants.is_empty()
    }

    /// The permission to cast `card` from its owner's graveyard a grant
    /// or an until-end-of-turn permission gives `p` (`GrantedWay::Cast`,
    /// `Effect::GraveCastTurn`), if any: one without an added cost or a
    /// finality counter first (CR 601.3: the player chooses which
    /// permission to use). Judged where the card is or, on the stack,
    /// where it was cast from.
    pub(in crate::engine) fn grave_permission(
        &self,
        p: PlayerId,
        card: ObjId,
    ) -> Option<&GraveRider> {
        self.grave_permission_as(p, card, None)
    }

    /// `grave_permission` for `card` cast as `face` (an Adventure, an
    /// Omen, a split card's half): a permission to cast spells of some
    /// kind is judged on the spell it would be (CR 601.3e), so "an instant
    /// or sorcery spell" covers a creature card's sorcery Adventure.
    pub(in crate::engine) fn grave_permission_as<'a>(
        &'a self,
        p: PlayerId,
        card: ObjId,
        face: Option<crate::card::CardRef>,
    ) -> Option<&'a GraveRider> {
        let o = self.objects.get(card)?;
        if o.owner != p {
            return None;
        }
        // Fewer riders first: no added cost, then no finality counter,
        // then not once each turn.
        let rank = |r: &GraveRider| (r.costs(), r.finality, r.once || r.exile || r.each_type);
        let take = |r: &'a GraveRider, found: &mut Option<&'a GraveRider>| {
            if found.is_none_or(|b| rank(r) < rank(b)) {
                *found = Some(r);
            }
        };
        let mut found: Option<&'a GraveRider> = None;
        if !self.grave_turn_grants.is_empty() {
            let zone = if o.zone == Zone::Stack {
                o.cast.cast_from()
            } else {
                Some(o.zone)
            };
            if zone == Some(Zone::Graveyard) {
                let chars = match face {
                    Some(f) => self.spell_chars(f, p),
                    None => self.zone_characteristics(card, o),
                };
                let def = self.pool.get(face.unwrap_or(o.def));
                let mv = self.pool.mana_value_cost(def).mana_value();
                for (who, f, r) in &self.grave_turn_grants {
                    if *who == p
                        && GameState::card_covered(f, card, o.owner, &chars, mv, def, None, p)
                    {
                        take(r, &mut found);
                    }
                }
            }
        }
        if self.pool.card_grants && self.static_in_play(StaticKinds::CARD_GRANT) {
            for (src, a, g) in self.grants_with_source_as(card, face) {
                if let GrantedWay::Cast(r) = g
                    && r.arrived.is_none_or(|a| self.arrived_this_turn(o, a))
                    && (!r.once || self.grave_once_open(p, src, a))
                    && (!r.each_type || self.grave_type_pick(p, src, a, card, face).is_some())
                {
                    take(r, &mut found);
                }
            }
        }
        found
    }

    /// Whether the graveyard card `o` was put there this turn in the way
    /// `a` names (Raul, Trouble Shooter; Kagha, Shadow Archdruid). A spell
    /// already cast by such a permission was.
    fn arrived_this_turn(
        &self,
        o: &crate::state::GameObject,
        a: crate::card::GraveArrival,
    ) -> bool {
        use crate::card::GraveArrival;
        o.zone == Zone::Stack
            || o.timestamp >= self.turn_started_at
                && match a {
                    GraveArrival::Library => o.cast.from_library(),
                    GraveArrival::Milled => o.cast.milled(),
                    GraveArrival::NotBattlefield => !o.cast.from_battlefield(),
                }
    }

    /// Whether `p` may still use a "Once during each of your turns"
    /// permission `src`'s ability `a` gives (CR 601.3): during their own
    /// turn, not yet used this turn.
    fn grave_once_open(&self, p: PlayerId, src: ObjId, a: crate::card::AbilityId) -> bool {
        self.active_player == p && !self.activated_once.contains(&(src, a))
    }

    /// The permanent type (a `CardType` bit) `card` would use of the
    /// "a land and ... a permanent spell of each permanent type"
    /// permission `src`'s ability `a` gives `p` (Muldrotha; CR 601.3):
    /// during their own turn, one of the card's permanent types not used
    /// by that permission this turn. A land played is a land (CR 305.1);
    /// a spell of several types takes the first open of artifact,
    /// enchantment, planeswalker, battle, creature (`grave_types_open`
    /// lists them all, for the caster to choose).
    fn grave_type_pick(
        &self,
        p: PlayerId,
        src: ObjId,
        a: crate::card::AbilityId,
        card: ObjId,
        face: Option<crate::card::CardRef>,
    ) -> Option<u16> {
        if self
            .objects
            .get(card)
            .is_some_and(|o| o.zone == Zone::Stack)
        {
            return (self.active_player == p).then_some(0);
        }
        self.grave_types_open(p, src, a, card, face)
            .first()
            .copied()
    }

    /// The permanent types (`CardType` bits) `card` could use of the
    /// "each permanent type" permission `src`'s ability `a` gives `p`, in
    /// the order artifact, enchantment, planeswalker, battle, creature (a
    /// land: land). None off `p`'s turn or for a spell already cast.
    fn grave_types_open(
        &self,
        p: PlayerId,
        src: ObjId,
        a: crate::card::AbilityId,
        card: ObjId,
        face: Option<crate::card::CardRef>,
    ) -> smallvec::SmallVec<[u16; 2]> {
        if self.active_player != p {
            return smallvec::SmallVec::new();
        }
        let Some(o) = self.objects.get(card) else {
            return smallvec::SmallVec::new();
        };
        // A spell already cast by it has used its type (recorded as the
        // cast began); its costs and rider are still this permission's.
        if o.zone == Zone::Stack {
            return smallvec::SmallVec::new();
        }
        let def = self.pool.get(face.unwrap_or(o.def));
        let used = self
            .grave_types_used
            .iter()
            .filter(|(s, b, _)| *s == src && *b == a)
            .fold(0u16, |m, (_, _, t)| m | t);
        let bit = |t: CardType| 1u16 << (t as u16);
        let order: &[CardType] = if def.is_land() {
            &[CardType::Land]
        } else {
            &[
                CardType::Artifact,
                CardType::Enchantment,
                CardType::Planeswalker,
                CardType::Battle,
                CardType::Creature,
            ]
        };
        let types = def.types_elsewhere();
        order
            .iter()
            .filter(|t| types.contains(**t) && used & bit(**t) == 0)
            .map(|t| bit(*t))
            .collect()
    }

    /// Records the permanent type a card played or cast from the
    /// graveyard by an "each permanent type" permission uses
    /// (`grave_types_used`, Muldrotha): the first such permission open
    /// for it, when no permission without that limit lets it be played.
    /// `face`: the face it is cast as, whose types count (CR 601.3e).
    pub(in crate::engine) fn use_grave_type(
        &mut self,
        p: PlayerId,
        card: ObjId,
        face: Option<crate::card::CardRef>,
    ) {
        if !(self.pool.card_grants && self.static_in_play(StaticKinds::CARD_GRANT)) {
            return;
        }
        if self
            .grave_permission_as(p, card, face)
            .is_none_or(|r| !r.each_type)
        {
            return;
        }
        let found = self
            .grants_with_source_as(card, face)
            .find_map(|(src, a, g)| match g {
                GrantedWay::Cast(r) if r.each_type => {
                    let open = self.grave_types_open(p, src, a, card, face);
                    (!open.is_empty()).then_some((src, a, open))
                }
                _ => None,
            });
        let Some((src, a, open)) = found else {
            return;
        };
        // A spell of several open types counts as the one its caster
        // chooses (CR 601.3; the ruling: "an artifact creature spell as
        // your artifact spell"), the first the default.
        let k = if open.len() > 1 {
            let labels = open
                .iter()
                .map(|t| {
                    let name = match t.trailing_zeros() {
                        n if n == CardType::Artifact as u32 => "artifact",
                        n if n == CardType::Enchantment as u32 => "enchantment",
                        n if n == CardType::Planeswalker as u32 => "planeswalker",
                        n if n == CardType::Battle as u32 => "battle",
                        _ => "creature",
                    };
                    name.to_string()
                })
                .collect();
            let def = self.objects[src].def;
            self.choose_mid_labeled(
                p,
                crate::decision::DecisionKind::ChooseOption { def },
                (0..open.len()).map(crate::decision::Choice::Mode).collect(),
                labels,
            )
        } else {
            0
        };
        self.grave_types_used
            .push((src, a, open[k.min(open.len() - 1)]));
    }

    /// The greatest X `spell`, being cast from its owner's graveyard by a
    /// permission to cast from there, may have, when every permission it
    /// could be cast by bounds the spell's mana value ("a permanent spell
    /// with mana value 2 or less", Lurrus of the Dream-Den; CR 202.3e:
    /// X counts on the stack). A once-each-turn permission counts only if
    /// it has been used this turn (by this spell, as the cast began).
    pub(in crate::engine) fn grave_cast_x_cap(&self, spell: ObjId) -> Option<u32> {
        let o = self.objects.get(spell)?;
        let def = self.pool.get(o.def);
        if !def.mana_cost.has_x()
            || o.alt != AltCast::None
            || o.cast.flashback()
            || o.cast.cast_from() != Some(Zone::Graveyard)
            || !(self.pool.card_grants && self.static_in_play(StaticKinds::CARD_GRANT))
        {
            return None;
        }
        let chars = self.zone_characteristics(spell, o);
        let mut cap: Option<u32> = None;
        for (src, who, a, g) in self.card_grants_in_force() {
            let crate::card::GrantedWay::Cast(r) = &g.grant else {
                continue;
            };
            if g.zone != Zone::Graveyard
                || !(g.players || o.owner == who)
                || !g
                    .cards
                    .matches(spell, o.owner, &chars, Some(src), Some(who))
                || !GameState::card_quals_ok(&g.cards.status, def)
                || (r.once && !self.activated_once.contains(&(src, a)))
            {
                continue;
            }
            let bound = match g.cards.mana_value {
                Some((crate::card::Cmp::AtMost | crate::card::Cmp::Exactly, n)) => u32::from(n),
                // A permission without a bound: X is free.
                _ => return None,
            };
            cap = Some(cap.map_or(bound, |c| c.max(bound)));
        }
        let xs = def
            .mana_cost
            .symbols()
            .iter()
            .filter(|s| **s == crate::mana::ManaSymbol::X)
            .count();
        let xs = u32::try_from(xs).unwrap_or(1).max(1);
        cap.map(|c| c.saturating_sub(def.mana_cost.mana_value()) / xs)
    }

    /// The once-each-turn permission a cast of `card` from the graveyard
    /// by `rider` uses up (`activated_once`), if it is one.
    pub(in crate::engine) fn grave_once_source(
        &self,
        p: PlayerId,
        card: ObjId,
        face: Option<crate::card::CardRef>,
        rider: &GraveRider,
    ) -> Option<(ObjId, crate::card::AbilityId)> {
        if !rider.once {
            return None;
        }
        self.grants_with_source_as(card, face)
            .find_map(|(src, a, g)| match g {
                GrantedWay::Cast(r) if r == rider && self.grave_once_open(p, src, a) => {
                    Some((src, a))
                }
                _ => None,
            })
    }

    /// Whether `Choice::Cast` of the graveyard card `id` would cast it by
    /// a permission to cast from a graveyard (`grave_permission`): it has
    /// no other way to be cast from there that `cast_way_of` takes first
    /// (flashback, its own or given; escape; mayhem the turn it was
    /// discarded; jump-start or retrace given; aftermath; "You may cast
    /// this card from your graveyard" given until end of turn).
    pub(in crate::engine) fn grave_way_open(&self, id: ObjId, def: &crate::card::CardDef) -> bool {
        !def.keywords.contains(crate::card::Keyword::Aftermath) && !self.grave_way_given(id, def)
    }

    /// Whether the graveyard card `id` has one of those ways other than
    /// aftermath, which is the way of one half only (CR 702.127a): the
    /// other half of such a card is cast by these or by a permission.
    pub(in crate::engine) fn grave_way_given(&self, id: ObjId, def: &crate::card::CardDef) -> bool {
        let discarded = self.mayhem_discarded.contains(&id);
        let own =
            def.flashback.is_some() || def.escape.is_some() || (def.mayhem.is_some() && discarded);
        let until_eot = self.given_flashback(id) || self.given_graveyard_cast(id);
        let granted = self.pool.card_grants
            && self.static_in_play(StaticKinds::CARD_GRANT)
            && (self.granted_flashback(id).is_some()
                || self.granted_discard_way(id).is_some()
                || (discarded && self.granted_mayhem(id).is_some())
                || (!def.no_mana_cost && self.granted_escape(id).is_some()));
        own || until_eot || granted
    }

    /// The card grants in force: each with its source and the source's
    /// controller, its condition holding (CR 611.3a).
    fn card_grants_in_force(
        &self,
    ) -> impl Iterator<Item = (ObjId, PlayerId, crate::card::AbilityId, &CardGrant)> + '_ {
        // An emblem's static ability too (CR 114.4: Wrenn and Six's
        // "Instant and sorcery cards in your graveyard have retrace.").
        self.battlefield
            .iter()
            .chain(self.emblems.iter())
            .filter(|id| self.flags_of(&self.objects[**id]).has_player_static())
            .flat_map(move |id| {
                let o = &self.objects[*id];
                self.printed_in_force(*id)
                    .iter()
                    .filter_map(move |a| match self.pool.ability(*a) {
                        AbilityDef::CardGrant(g)
                            if g.condition.is_none_or(|c| {
                                self.condition_now(self.pool.condition(c), o.controller, *id)
                            }) =>
                        {
                            Some((*id, o.controller, *a, &**g))
                        }
                        _ => None,
                    })
            })
    }

    /// What the grants in force give `card`: those for the zone it is in,
    /// or, for a spell, the zone it was cast from (its cost is judged as
    /// it is cast; CR 601.2f), matching its characteristics and owner.
    fn grants_of(&self, card: ObjId) -> impl Iterator<Item = &GrantedWay> + '_ {
        self.grants_with_source(card).map(|(_, _, g)| g)
    }

    /// `grants_of`, each with its source and the source's ability.
    fn grants_with_source(
        &self,
        card: ObjId,
    ) -> impl Iterator<Item = (ObjId, crate::card::AbilityId, &GrantedWay)> + '_ {
        self.grants_with_source_as(card, None)
    }

    /// `grants_with_source`, the card judged as its `face` when given.
    fn grants_with_source_as(
        &self,
        card: ObjId,
        face: Option<crate::card::CardRef>,
    ) -> impl Iterator<Item = (ObjId, crate::card::AbilityId, &GrantedWay)> + '_ {
        let o = self.objects.get(card);
        let zone = o.and_then(|o| {
            if o.zone == Zone::Stack {
                o.cast.cast_from()
            } else {
                Some(o.zone)
            }
        });
        // CR 601.3e: a face as the spell it would be, its owner's.
        let chars = o.map(|o| match face {
            Some(f) => self.spell_chars(f, o.owner),
            // "power or toughness 1 or less" (Leonardo, Sewer Samurai) of a
            // card whose power an ability defines (CR 604.3).
            None => self.zone_characteristics(card, o),
        });
        // "with mana value 2 or less" (Lurrus of the Dream-Den): the
        // card's mana value, X as 0 (CR 202.3e; `grave_cast_x_cap` bounds
        // the X of a spell cast this way).
        let def = o.map(|o| self.pool.get(face.unwrap_or(o.def)));
        // "Cards in graveyards lose all abilities." newer than what gives
        // one: the card has lost it (CR 613.7a). A permission to cast the
        // card is no ability of it.
        let bared = o
            .filter(|o| o.zone == Zone::Graveyard)
            .and_then(|_| self.graveyards_bared_at());
        self.card_grants_in_force()
            .filter(move |(src, who, _, g)| {
                if bared.is_some_and(|t| {
                    !matches!(g.grant, GrantedWay::Cast(_)) && self.objects[*src].timestamp < t
                }) {
                    return false;
                }
                let (Some(o), Some(zone), Some(c), Some(def)) = (o, zone, chars.as_ref(), def)
                else {
                    return false;
                };
                (g.zone == zone
                    || matches!(g.grant, GrantedWay::Madness) && zone != Zone::Battlefield)
                    && (g.players || o.owner == *who)
                    && GameState::card_covered(
                        &g.cards,
                        card,
                        o.owner,
                        c,
                        self.pool.mana_value_cost(def).mana_value(),
                        def,
                        Some(*src),
                        *who,
                    )
            })
            .map(|(src, _, a, g)| (src, a, &g.grant))
    }

    /// The flashback cost a grant gives `card`; with several, the one of
    /// least mana value (the player may choose any, CR 702.34a).
    pub(in crate::engine) fn granted_flashback(&self, card: ObjId) -> Option<GrantCost<'_>> {
        self.granted_cost(card, |g| match g {
            GrantedWay::Flashback(c) => Some(GrantCost::of(c.as_ref())),
            _ => None,
        })
    }

    /// Whether `p` casts the graveyard card `card` as `face`, its
    /// Adventure or Omen, with flashback a grant gives cards with that
    /// face's characteristics ("Each instant and sorcery card in your
    /// graveyard has flashback", Lier's ruling; CR 715.3a). Another
    /// permission that covers the face comes first (`way_of`).
    pub(in crate::engine) fn face_flashback(
        &self,
        p: PlayerId,
        card: ObjId,
        face: crate::card::CardRef,
    ) -> bool {
        self.card_grants_live()
            && !self.given_graveyard_cast(card)
            && self
                .grants_with_source_as(card, Some(face))
                .any(|(_, _, g)| matches!(g, GrantedWay::Flashback(_)))
            && !(self.grave_way_open(card, self.pool.get(self.objects[card].def))
                && self.grave_permission_as(p, card, Some(face)).is_some())
    }

    /// The cards of `given`, graveyard cards given an ability until end of
    /// turn, that still have it (`given_ability_lost`).
    pub(in crate::engine) fn still_given<'a>(
        &'a self,
        given: &'a [ObjId],
    ) -> impl Iterator<Item = &'a ObjId> {
        given.iter().filter(|id| !self.given_ability_lost(**id))
    }

    /// Whether `id` was given flashback until end of turn and still has it.
    pub(in crate::engine) fn given_flashback(&self, id: ObjId) -> bool {
        self.granted_flashback.contains(&id) && !self.given_ability_lost(id)
    }

    /// Whether `id` was given "You may cast this card from your graveyard"
    /// until end of turn and still has it.
    pub(in crate::engine) fn given_graveyard_cast(&self, id: ObjId) -> bool {
        self.granted_graveyard_cast.contains(&id) && !self.given_ability_lost(id)
    }

    /// Whether the card or spell `id` has flashback: printed, given to it
    /// until end of turn (Snapcaster Mage), or by a permanent (CR 702.34a,
    /// 613.1f).
    pub(in crate::engine) fn has_flashback_now(&self, id: ObjId) -> bool {
        self.objects
            .get(id)
            .is_some_and(|o| self.pool.get(o.def).has_flashback())
            || self.given_flashback(id)
            || (self.card_grants_live() && self.granted_flashback(id).is_some())
    }

    /// The mayhem cost a grant gives `card`, as `granted_flashback`.
    pub(in crate::engine) fn granted_mayhem(&self, card: ObjId) -> Option<GrantCost<'_>> {
        self.granted_cost(card, |g| match g {
            GrantedWay::Mayhem(c) => Some(GrantCost::of(c.as_ref())),
            _ => None,
        })
    }

    /// How many other cards the escape a grant gives `card` exiles (CR
    /// 702.138a; Underworld Breach), the fewest with several; its cost is
    /// the card's mana cost.
    pub(in crate::engine) fn granted_escape(&self, card: ObjId) -> Option<u32> {
        self.grants_of(card)
            .filter_map(|g| match g {
                GrantedWay::Escape(n) => Some(*n),
                _ => None,
            })
            .min()
    }

    /// How a card is cast with escape a grant gives it: marked apart from
    /// escape of its own (CR 702.138a).
    pub(in crate::engine) fn given_escape(def: &crate::card::CardDef) -> AltCast {
        if def.escape.is_some() {
            AltCast::GrantedEscape
        } else {
            AltCast::Escape
        }
    }

    /// Whether the graveyard card `id` may be cast as its Adventure, its
    /// Omen or its modal back face by a way given to the card (CR 715.3,
    /// 720.3, 712.11b): "you choose how you wish to cast it, then pay the
    /// appropriate cost" (Underworld Breach's ruling). An effect that lets
    /// `p` play the card comes first.
    pub(in crate::engine) fn face_way_given(
        &self,
        p: PlayerId,
        id: ObjId,
        def: &crate::card::CardDef,
    ) -> bool {
        self.grave_way_given(id, def)
            && !self
                .exile_casts
                .as_ref()
                .is_some_and(|e| e.playable.iter().any(|pe| pe.card == id && pe.player == p))
    }

    /// Whether `p`'s graveyard has `n` cards for escape besides `id`, cast
    /// as `def`: those its additional cost puts there count (Underworld
    /// Breach's ruling: "you may exile cards discarded or sacrificed this
    /// way to pay that part of its escape cost").
    fn escape_fodder(&self, p: PlayerId, id: ObjId, def: &crate::card::CardDef, n: u32) -> bool {
        let have = self.player(p).graveyard.len();
        have > n as usize
            || (def.additional_or.is_none()
                && have + self.cost_fills_graveyard(p, &def.additional, id) > n as usize)
    }

    /// How many cards paying `add`, the additional cost of `spell`, is
    /// sure to put into `p`'s graveyard, whatever pays it; of one that
    /// takes a single permanent or card, whether `p` has one that would go
    /// there (then it must be chosen: `escape_picks`).
    fn cost_fills_graveyard(&self, p: PlayerId, add: &Cost, spell: ObjId) -> usize {
        let there = |c: &ObjId| self.reaches_graveyard(p, *c);
        // `picked`: the player picks the one it takes.
        let sure = |cands: &[ObjId], n: usize, picked: bool| {
            let enough = if picked && n == 1 {
                cands.iter().any(there)
            } else {
                cands.len() >= n && cands.iter().all(there)
            };
            if enough { n } else { 0 }
        };
        let mut total = 0;
        if let Some(crate::card::SacCost::Filter(f)) = &add.sacrifice
            && add.sacrifice_any == 0
            && let paid_for @ Some(_) = add.sacrifices_for(PaidFor::CastOrActivate)
        {
            let cands = self.sacrifice_candidates(p, f, spell, paid_for);
            total += sure(&cands, add.chosen_count(), true);
        }
        if add.discard > 0 {
            let cands = self.discard_candidates(p, add.discard_filter.as_ref(), spell);
            total += sure(&cands, add.discard as usize, !add.discard_random);
        }
        total
    }

    /// Leaves in `cands`, what could be sacrificed or discarded for the one
    /// permanent or card an additional cost of the escaping `spell` takes,
    /// only the cards that would go to the graveyard, while the escape cost
    /// needs it there (CR 601.2h: otherwise it couldn't be paid).
    #[cold]
    pub(in crate::engine) fn escape_picks(&self, spell: ObjId, cands: &mut Vec<ObjId>) {
        let o = &self.objects[spell];
        let n = if self.pool.get(o.def).escape.is_none() || o.alt == AltCast::GrantedEscape {
            self.granted_escape(spell)
        } else {
            None
        };
        let p = o.controller;
        if n.is_some_and(|n| self.player(p).graveyard.len() < n as usize) {
            cands.retain(|c| self.reaches_graveyard(p, *c));
        }
    }

    /// Whether `p` may cast the graveyard card `id` with the escape a
    /// permanent gives it (Underworld Breach): for its mana cost, with
    /// enough other cards to exile. A card with no mana cost can't be cast
    /// for it (CR 118.6).
    fn given_escape_castable(
        &self,
        p: PlayerId,
        id: ObjId,
        def: &crate::card::CardDef,
        sorcery_timing: bool,
        sources: &Sources,
        changers: &[ObjId],
    ) -> bool {
        !def.no_mana_cost
            && self
                .granted_escape(id)
                .is_some_and(|n| self.escape_fodder(p, id, def, n))
            && self.granted_castable(
                p,
                &self.offer_basis(p, id, def, Self::given_escape(def)),
                sorcery_timing,
                sources,
                changers,
            )
    }

    /// The warp cost a grant gives `card` (CR 702.185a).
    fn granted_warp(&self, card: ObjId) -> Option<&ManaCost> {
        self.granted_cost(card, |g| match g {
            GrantedWay::Warp(c) => Some(GrantCost::Fixed(c)),
            _ => None,
        })
        .and_then(GrantCost::fixed)
    }

    /// Whether a grant gives `card` foretell (CR 702.143a; Dream Devourer).
    fn granted_foretell(&self, card: ObjId) -> bool {
        self.grants_of(card)
            .any(|g| matches!(g, GrantedWay::Foretell))
    }

    /// The sneak cost a grant gives `card` (CR 702.190a).
    pub(in crate::engine) fn granted_sneak(&self, card: ObjId) -> Option<&ManaCost> {
        self.granted_cost(card, |g| match g {
            GrantedWay::Sneak(c) => Some(GrantCost::Fixed(c)),
            _ => None,
        })
        .and_then(GrantCost::fixed)
    }

    /// Whether a grant gives `card` madness for its mana cost (CR
    /// 702.35a; Falkenrath Gorger).
    pub(in crate::engine) fn granted_madness(&self, card: ObjId) -> bool {
        self.card_grants_live()
            && self
                .grants_of(card)
                .any(|g| matches!(g, GrantedWay::Madness))
    }

    /// The miracle cost a grant gives `card` (CR 702.94a).
    pub(in crate::engine) fn granted_miracle(&self, card: ObjId) -> Option<&ManaCost> {
        self.granted_cost(card, |g| match g {
            GrantedWay::Miracle(c) => Some(GrantCost::Fixed(c)),
            _ => None,
        })
        .and_then(GrantCost::fixed)
    }

    /// The cost of the granted miracle ability the card or spell `id` is
    /// being cast for (`ExileCasts::miracle_granted`).
    pub(in crate::engine) fn miracle_granted(&self, id: ObjId) -> Option<&ManaCost> {
        self.exile_casts
            .as_ref()?
            .miracle_granted
            .iter()
            .find(|m| m.0 == id && m.2)
            .map(|m| &m.1)
    }

    /// The way to cast from a graveyard by discarding a card a grant gives
    /// `card`: `AltCast::JumpStart` or `AltCast::Retrace` (jump-start
    /// first, with both); or by returning a creature, `AltCast::BeamMeUp`
    /// (an instant or sorcery card only).
    pub(in crate::engine) fn granted_discard_way(&self, card: ObjId) -> Option<AltCast> {
        let mut way = None;
        for g in self.grants_of(card) {
            match g {
                GrantedWay::JumpStart => return Some(AltCast::JumpStart),
                // "(Only instant and sorcery spells can be cast this
                // way.)"
                GrantedWay::BeamMeUp
                    if self.objects.get(card).is_some_and(|o| {
                        let d = self.pool.get(o.def);
                        d.is_instant() || d.is_sorcery()
                    }) =>
                {
                    way = Some(AltCast::BeamMeUp);
                }
                GrantedWay::Retrace => way = Some(AltCast::Retrace),
                _ => {}
            }
        }
        way
    }

    /// The retrace or jump-start a grant gives `card`, as the rider of a
    /// spell cast by it that pays another cost too (`grave_cast_spells`).
    pub(in crate::engine) fn discard_way_rider(&self, card: ObjId) -> Option<GraveRider> {
        match self.granted_discard_way(card)? {
            AltCast::Retrace => Some(GraveRider {
                retrace: true,
                ..GraveRider::default()
            }),
            AltCast::JumpStart => Some(GraveRider {
                jump_start: true,
                exile: true,
                ..GraveRider::default()
            }),
            _ => None,
        }
    }

    /// The retrace, jump-start or "You may cast this card from your
    /// graveyard" printed on `card`, now that `p` may cast it so, as the
    /// rider of a spell cast by it for another cost than its mana cost
    /// (`grave_cast_spells`; CR 118.9d, 702.81a, 702.133a). None for a
    /// permission that is itself a cost rather than the mana cost
    /// ("by paying {2}{W} rather than ..."; CR 118.9a), or that adds one a
    /// rider can't hold (only life and a card discarded).
    fn printed_grave_rider(&self, p: PlayerId, card: ObjId) -> Option<GraveRider> {
        let def = self.pool.get(self.objects.get(card)?.def);
        let added = def.flashback.as_deref()?;
        let Some(how) = &def.graveyard_cast else {
            return (def.retrace || def.jump_start).then(|| GraveRider {
                retrace: def.retrace,
                jump_start: def.jump_start,
                exile: def.jump_start,
                ..GraveRider::default()
            });
        };
        let holds = Cost {
            mana: added.mana.clone(),
            life: added.life,
            discard: added.discard.min(1),
            ..Cost::default()
        };
        (!how.alt_mana
            && !how.flashback
            && *added == holds
            && how
                .condition
                .is_none_or(|c| self.condition_now(self.pool.condition(c), p, card)))
        .then(|| GraveRider {
            life: added.life,
            jump_start: added.discard > 0,
            exile: how.exile,
            counter: how.counter,
            ..GraveRider::default()
        })
    }

    /// What lets `p` cast the graveyard card `card` (as `face`) for an
    /// alternative cost, its own or one a permanent gives it (CR 118.9),
    /// with what that adds: "You may cast this card from your graveyard"
    /// given until end of turn or printed on it, a permission, or retrace
    /// or jump-start, whose discard is an additional cost (CR 118.9d).
    /// Flashback and escape are alternative costs themselves, so they give
    /// none.
    pub(in crate::engine) fn alternative_permission(
        &self,
        p: PlayerId,
        card: ObjId,
        face: Option<crate::card::CardRef>,
    ) -> Option<GraveRider> {
        let o = self.objects.get(card)?;
        if o.zone != Zone::Graveyard || o.owner != p {
            return None;
        }
        if self.given_graveyard_cast(card) {
            return Some(GraveRider::default());
        }
        let printed = self.printed_grave_rider(p, card);
        if !self.card_grants_live() || printed.as_ref().is_some_and(|r| !r.costs()) {
            return printed;
        }
        self.grave_permission_as(p, card, face)
            .cloned()
            .or(printed)
            .or_else(|| self.discard_way_rider(card))
    }

    /// The option to cast the graveyard card `id` face down for {3}, by a
    /// permission to cast that spell from there (`alternative_permission`):
    /// "You can use a morph ability to cast a card from any zone from which
    /// you could normally cast it." (CR 702.37c), judged as the 2/2 it
    /// would be.
    #[inline]
    pub(in crate::engine) fn graveyard_face_down_option(
        &self,
        p: PlayerId,
        id: ObjId,
        def: &crate::card::CardDef,
        sorcery_timing: bool,
        sources: &Sources,
        options: &mut Vec<Choice>,
    ) {
        if def.morph.is_some()
            && !options.contains(&Choice::CastFaceDown(id))
            && self
                .alternative_permission(p, id, Some(self.pool.face_down(false)))
                .is_some_and(|r| self.additional_payable(p, &r.cost(), id))
        {
            self.face_down_option(p, id, sorcery_timing, sources, options);
        }
    }

    /// The options to cast the graveyard card `id` for its own alternative
    /// costs or one a permanent gives it (Fist of Suns), by what lets `p`
    /// cast it from there (`alternative_permission`).
    #[allow(clippy::too_many_arguments)]
    pub(in crate::engine) fn graveyard_alt_options(
        &self,
        p: PlayerId,
        id: ObjId,
        def: &crate::card::CardDef,
        sorcery_timing: bool,
        sources: &Sources,
        changers: &[ObjId],
        options: &mut Vec<Choice>,
    ) {
        if def.is_land() || def.layout == crate::card::Layout::Split {
            return;
        }
        let mut ways = Vec::new();
        if def.other_casts {
            self.own_way_options(p, id, false, sorcery_timing, sources, changers, &mut ways);
        }
        if self.pool.alt_grants && !changers.is_empty() {
            self.granted_alt_options(
                p,
                def,
                id,
                sorcery_timing,
                sources,
                changers,
                |_| true,
                &mut ways,
            );
        }
        // Without paying its mana cost, by a permission that names no zone
        // (Fires of Invention).
        if self.casts_free(p) {
            self.free_elsewhere_options(p, id, sorcery_timing, |_| true, &mut ways);
        }
        if ways.is_empty() {
            return;
        }
        ways.retain(|c| {
            let Some(way) = self.way_of(p, c) else {
                return false;
            };
            // CR 601.3e: judged as the spell it would be (the prototype).
            !options.contains(c)
                && self
                    .alternative_permission(p, id, way.face)
                    .is_some_and(|r| {
                        let own = match c {
                            Choice::CastAlt(_) => def.alt_cost.as_ref().map(|a| &a.cost),
                            _ => None,
                        };
                        self.additional_payable(p, &r.cost(), id)
                            && (!r.sacrifice
                                || self.payable_beside(
                                    p,
                                    &r.cost(),
                                    own.unwrap_or(&def.additional),
                                    id,
                                ))
                            && self.discards_together(p, id, &r, own.unwrap_or(&def.additional))
                    })
        });
        options.append(&mut ways);
    }

    /// Whether the graveyard card `id`, given retrace or jump-start, is cast
    /// by it as its rider (`discard_way_rider`), the card having an
    /// additional cost of its own that the spell pays as from the hand.
    pub(in crate::engine) fn retraced_beside(&self, id: ObjId, def: &crate::card::CardDef) -> bool {
        def.may_give_up_more()
            && matches!(
                self.granted_discard_way(id),
                Some(AltCast::Retrace | AltCast::JumpStart)
            )
    }

    /// Whether `p`'s hand has cards enough for both the card `r` discards
    /// (retrace's land, jump-start's) and those `own` asks for.
    fn discards_together(&self, p: PlayerId, id: ObjId, r: &GraveRider, own: &Cost) -> bool {
        let c = r.cost();
        if c.discard == 0 || own.discard == 0 {
            return true;
        }
        let mut all = self.discard_candidates(p, c.discard_filter.as_ref(), id);
        for o in self.discard_candidates(p, own.discard_filter.as_ref(), id) {
            if !all.contains(&o) {
                all.push(o);
            }
        }
        all.len() >= (c.discard + own.discard) as usize
    }

    /// How many cards `p` may discard for `own`, a cost of `spell`'s, and
    /// still have one for the retrace or jump-start it is cast by
    /// (`grave_cast_spells`): the most X can be for "discard X cards".
    pub(in crate::engine) fn discards_beside_rider(
        &self,
        p: PlayerId,
        spell: ObjId,
        own: &Cost,
    ) -> usize {
        let mut all = self.discard_candidates(p, own.discard_filter.as_ref(), spell);
        let most = all.len();
        let rider = self
            .grave_cast_spells
            .iter()
            .find(|(s, _)| *s == spell)
            .map(|(_, r)| r.cost())
            .filter(|c| c.discard > 0);
        let Some(c) = rider else {
            return most;
        };
        for o in self.discard_candidates(p, c.discard_filter.as_ref(), spell) {
            if !all.contains(&o) {
                all.push(o);
            }
        }
        most.min(all.len().saturating_sub(c.discard as usize))
    }

    /// Whether `p` could pay an additional cost of the card `id`'s own
    /// (either of two), cast as `def`, beside the card `r` discards (CR
    /// 118.9d, 601.2h).
    pub(in crate::engine) fn own_cost_beside(
        &self,
        p: PlayerId,
        id: ObjId,
        def: &crate::card::CardDef,
        r: &GraveRider,
    ) -> bool {
        std::iter::once(&def.additional)
            .chain(def.additional_or.as_deref())
            .any(|c| self.additional_payable(p, c, id) && self.discards_together(p, id, r, c))
    }

    /// Whether `p` could pay what the permission `r` adds to the cost of
    /// the graveyard card `id`, cast as `def` (CR 601.2h): the creature it
    /// sacrifices is another than the spell's own additional cost takes.
    fn rider_payable(
        &self,
        p: PlayerId,
        r: &GraveRider,
        id: ObjId,
        def: &crate::card::CardDef,
        sources: &Sources,
        changers: &[ObjId],
    ) -> bool {
        let cost = r.cost();
        self.additional_payable(p, &cost, id)
            && (!r.sacrifice
                || std::iter::once(&def.additional)
                    .chain(def.additional_or.as_deref())
                    .any(|c| self.payable_beside(p, &cost, c, id))
                    && {
                        // A creature sacrificed for the mana isn't there to
                        // give up (an Eldrazi Spawn).
                        let basis = self.offer_basis(p, id, def, AltCast::None);
                        let req = self.cost_of(&basis, changers);
                        let own = self.basis_sources(&basis, sources);
                        self.chosen_cost_leaves_mana(
                            p,
                            &cost,
                            id,
                            own.as_ref().unwrap_or(sources),
                            &req,
                            None,
                            def.additional.life,
                        )
                    })
    }

    /// Of `picks` for `spell`'s own cost, those that leave a creature for
    /// the permission it is cast by to sacrifice (`GraveRider::sacrifice`).
    pub(in crate::engine) fn keep_rider_sacrifice(
        &self,
        p: PlayerId,
        spell: ObjId,
        picks: &mut Vec<ObjId>,
    ) {
        if let Some((_, r)) = self
            .grave_cast_spells
            .iter()
            .find(|(s, r)| *s == spell && r.sacrifice)
        {
            self.keep_spare(p, &r.cost(), spell, picks);
        }
    }

    /// Whether `spell`'s caster has cards enough for `own`, a cost of the
    /// spell's, beside the card discarded for the way it is cast
    /// (`grave_cast_spells`).
    pub(in crate::engine) fn spares_rider(&self, spell: ObjId, own: &Cost) -> bool {
        self.grave_cast_spells
            .iter()
            .find(|(s, _)| *s == spell)
            .is_none_or(|(_, r)| {
                self.discards_together(self.objects[spell].controller, spell, r, own)
            })
    }

    /// Whether `p` could return a creature to beam up the card `id`, cast
    /// as `def`, and pay an additional cost of its own beside it.
    fn beam_payable(&self, p: PlayerId, id: ObjId, def: &crate::card::CardDef) -> bool {
        self.beam_candidate_exists(p, id)
            && std::iter::once(&def.additional)
                .chain(def.additional_or.as_deref())
                .any(|c| self.payable_beside(p, &BEAM_ME_UP_COST, c, id))
    }

    /// Of `cands`, the cards that may be chosen for `spell`'s own cost, a
    /// card left for the retrace or jump-start it is cast by (CR 601.2h:
    /// every cost is paid).
    pub(in crate::engine) fn keep_retrace_discard(
        &self,
        p: PlayerId,
        spell: ObjId,
        cands: &mut Vec<ObjId>,
    ) {
        if self.grave_cast_spells.is_empty() {
            return;
        }
        let Some(c) = self
            .grave_cast_spells
            .iter()
            .find(|(s, r)| *s == spell && (r.retrace || r.jump_start))
            .map(|(_, r)| r.cost())
        else {
            return;
        };
        let theirs = self.discard_candidates(p, c.discard_filter.as_ref(), spell);
        if let [only] = theirs.as_slice() {
            cands.retain(|id| id != only);
        }
    }

    fn granted_cost<'a>(
        &'a self,
        card: ObjId,
        pick: impl Fn(&'a GrantedWay) -> Option<GrantCost<'a>>,
    ) -> Option<GrantCost<'a>> {
        let own = self
            .objects
            .get(card)
            .map_or(0, |o| self.pool.get(o.def).mana_cost.mana_value());
        self.grants_of(card)
            .filter_map(pick)
            .min_by_key(|c| c.fixed().map_or(own, ManaCost::mana_value))
    }

    /// The cost a granted way pays instead of the mana cost (`cost_of`'s
    /// base): a granted flashback, mayhem, or warp cost written as mana.
    /// `None`: the way is the card's own, or its cost is the mana cost.
    #[cold]
    #[inline(never)]
    pub(in crate::engine) fn granted_way_cost(&self, b: &CostBasis) -> Option<&ManaCost> {
        // Fixed as the miracle ability triggered: what gave it may have gone.
        if b.alt == AltCast::Miracle {
            return self.miracle_granted(b.id);
        }
        if !self.card_grants_live() {
            return None;
        }
        let def = b.def;
        if b.flashback
            && (def.flashback.is_none() && b.alt == AltCast::None || b.alt == AltCast::Flashback)
        {
            return self.granted_flashback(b.id).and_then(GrantCost::fixed);
        }
        match b.alt {
            AltCast::Mayhem if def.mayhem.is_none() => {
                self.granted_mayhem(b.id).and_then(GrantCost::fixed)
            }
            AltCast::Warp if def.warp.is_none() => self.granted_warp(b.id),
            AltCast::Sneak if def.sneak.is_none() => self.granted_sneak(b.id),
            _ => None,
        }
    }

    /// The activated abilities grants give `card` where it is.
    fn granted_abilities(&self, card: ObjId) -> impl Iterator<Item = AbilityId> + '_ {
        self.grants_of(card).filter_map(|g| match g {
            GrantedWay::Ability(a) => Some(*a),
            _ => None,
        })
    }

    /// The priority options grants give `p`'s cards (`priority_options`):
    /// casting a graveyard card with flashback or mayhem, a hand card for
    /// its warp cost, and the abilities activated from those zones.
    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_lines)] // one block per granted way
    pub(in crate::engine) fn card_grant_options(
        &self,
        p: PlayerId,
        sorcery_timing: bool,
        sources: &Sources,
        changers: &[ObjId],
        options: &mut Vec<Choice>,
    ) {
        // A permanent with some other player static (most of them, in a
        // random game) makes grants live: with no grant in force and no
        // until-end-of-turn permission, every query below finds nothing,
        // and each would scan the battlefield again for each card.
        if self.grave_turn_grants.is_empty() && self.card_grants_in_force().next().is_none() {
            return;
        }
        let ps = self.player(p);
        for id in &ps.graveyard {
            let id = *id;
            let def = self.pool.get(self.objects[id].def);
            for a in self.granted_abilities(id) {
                if let AbilityDef::Activated(ab) = self.pool.ability(a)
                    && ab.from_graveyard
                {
                    self.graveyard_ability_options(p, id, a, ab, sorcery_timing, sources, options);
                }
            }
            if let Some(back) = self.land_back(id)
                && sorcery_timing
                && !options.contains(&Choice::CastFace { card: id, face: 0 })
                && self
                    .grave_permission_as(p, id, Some(back))
                    .is_some_and(|r| r.lands)
                && self.may_play_another_land(p)
            {
                options.push(Choice::CastFace { card: id, face: 0 });
            }
            self.graveyard_face_down_option(p, id, def, sorcery_timing, sources, options);
            // CR 601.3, 305.1: "During your turn, you may play cards from
            // your graveyard." (Hades), a land with a land play.
            if def.is_land() {
                if self.land_timing(p, def, id, sorcery_timing)
                    && !options.contains(&Choice::PlayLand(id))
                    && self.grave_permission(p, id).is_some_and(|r| r.lands)
                    && self.may_play_another_land(p)
                {
                    options.push(Choice::PlayLand(id));
                }
                continue;
            }
            // CR 709.3: a split card is cast as one half by the way a
            // grant gives it (Underworld Breach's escape), never as the
            // whole card.
            if def.layout == crate::card::Layout::Split
                && def.faces.len() >= 2
                && self.grave_way_given(id, def)
            {
                self.split_grant_options(p, id, def, sorcery_timing, sources, changers, options);
                continue;
            }
            // CR 715.3, 720.3: its Adventure or Omen with the flashback
            // given to cards like that spell (Lier).
            if matches!(
                def.layout,
                crate::card::Layout::Adventure | crate::card::Layout::Omen
            ) {
                for (i, f) in def.faces.iter().enumerate() {
                    let face = self.pool.get(*f);
                    let way = Choice::CastFace {
                        card: id,
                        face: u8::try_from(i).unwrap_or(0),
                    };
                    if !face.no_mana_cost
                        && !options.contains(&way)
                        && self.face_flashback(p, id, *f)
                        && self.as_face(id, *f, || {
                            self.granted_castable(
                                p,
                                &CostBasis {
                                    flashback: true,
                                    ..self.offer_basis(p, id, face, AltCast::None)
                                },
                                sorcery_timing,
                                sources,
                                changers,
                            )
                        })
                    {
                        options.push(way);
                    }
                }
            }
            // CR 715.3, 720.3, 712.11b: the way given to the card is a way to
            // cast it, so also as its Adventure, its Omen or its back face
            // (retrace from Six, escape from Underworld Breach).
            if matches!(
                def.layout,
                crate::card::Layout::Adventure
                    | crate::card::Layout::Omen
                    | crate::card::Layout::ModalDfc
            ) && self.face_way_given(p, id, def)
            {
                self.split_grant_options(p, id, def, sorcery_timing, sources, changers, options);
            }
            // CR 601.2b, 601.3: a card with a way of its own from the
            // graveyard (escape, flashback) under a permission to cast it
            // from there (Lurrus of the Dream-Den): the player chooses
            // which, the permission's cast a choice of its own.
            if !self.grave_way_open(id, def)
                && def.layout != crate::card::Layout::Split
                && !def.keywords.contains(crate::card::Keyword::Aftermath)
                && let Some(r) = self.grave_permission(p, id)
                && self.rider_payable(p, r, id, def, sources, changers)
                && self.granted_castable(
                    p,
                    &self.offer_basis(p, id, def, AltCast::None),
                    sorcery_timing,
                    sources,
                    changers,
                )
            {
                options.push(Choice::CastPermitted(id));
            }
            self.graveyard_alt_options(p, id, def, sorcery_timing, sources, changers, options);
            // CR 601.2b, 702.138a: escape given to a card whose `Cast` is
            // another way from the graveyard: a choice of its own.
            let escape_is_cast = def.layout != crate::card::Layout::Split
                && def.escape.is_none()
                && self.whole_way_of(p, id).alt == AltCast::Escape;
            if def.layout != crate::card::Layout::Split
                && !escape_is_cast
                && !def.keywords.contains(crate::card::Keyword::Aftermath)
                && !options.contains(&Choice::CastEscaped(id))
                && self.given_escape_castable(p, id, def, sorcery_timing, sources, changers)
            {
                options.push(Choice::CastEscaped(id));
            }
            if options.contains(&Choice::Cast(id)) {
                continue;
            }
            // CR 702.190a: "You may cast creature spells from your
            // graveyard using their sneak abilities." (Ninja Teen).
            if self.step == crate::turn::Step::DeclareBlockers
                && self.granted_sneak(id).is_some()
                && !options.contains(&Choice::CastSneak(id))
                && self.sneak_castable(p, def, id, sources)
            {
                options.push(Choice::CastSneak(id));
            }
            // CR 702.34a: a card with flashback of its own, for the granted
            // cost instead; its own is listed by `priority_options`.
            if def.flashback.is_some()
                && !options.contains(&Choice::CastFlashback(id))
                && let Some(cost) = self.granted_flashback(id)
                && (cost.fixed().is_some() || !def.no_mana_cost)
                && self.granted_castable(
                    p,
                    &CostBasis {
                        flashback: true,
                        ..self.offer_basis(p, id, def, AltCast::Flashback)
                    },
                    sorcery_timing,
                    sources,
                    changers,
                )
            {
                options.push(Choice::CastFlashback(id));
            }
            // CR 702.34a: cast with flashback, for the granted cost.
            if def.flashback.is_none()
                && let Some(cost) = self.granted_flashback(id)
                && (cost.fixed().is_some() || !def.no_mana_cost)
                && self.granted_castable(
                    p,
                    &CostBasis {
                        flashback: true,
                        ..self.offer_basis(p, id, def, AltCast::None)
                    },
                    sorcery_timing,
                    sources,
                    changers,
                )
            {
                options.push(Choice::Cast(id));
                continue;
            }
            // CR 702.133a, 702.81a: jump-start or retrace, for its mana
            // cost and a card (a land card) discarded besides.
            if def.flashback.is_none()
                && !def.no_mana_cost
                && self.granted_flashback(id).is_none()
                && let Some(alt) = self.granted_discard_way(id)
            {
                let add = granted_way_additional(alt).expect("a discard way");
                let none = if alt == AltCast::BeamMeUp {
                    !self.beam_payable(p, id, def)
                } else {
                    self.discard_candidates(p, add.discard_filter.as_ref(), id)
                        .is_empty()
                };
                if none {
                    continue;
                }
                // CR 601.2f: the card's own additional cost is paid too.
                if self.retraced_beside(id, def) {
                    if self
                        .discard_way_rider(id)
                        .is_some_and(|r| self.own_cost_beside(p, id, def, &r))
                        && self.castable(p, def, id, sorcery_timing, sources, changers)
                    {
                        options.push(Choice::Cast(id));
                    }
                    continue;
                }
                if self.granted_castable(
                    p,
                    &CostBasis {
                        flashback: matches!(alt, AltCast::JumpStart | AltCast::BeamMeUp),
                        ..self.offer_basis(p, id, def, alt)
                    },
                    sorcery_timing,
                    sources,
                    changers,
                ) {
                    options.push(Choice::Cast(id));
                }
                continue;
            }
            // Mayhem: a card its owner discarded this turn.
            if def.mayhem.is_none()
                && self.mayhem_discarded.contains(&id)
                && let Some(cost) = self.granted_mayhem(id)
                && (cost.fixed().is_some() || !def.no_mana_cost)
                && self.granted_castable(
                    p,
                    &self.offer_basis(p, id, def, AltCast::Mayhem),
                    sorcery_timing,
                    sources,
                    changers,
                )
            {
                options.push(Choice::Cast(id));
                continue;
            }
            // CR 702.138a: escape a grant gives (Underworld Breach), for
            // its mana cost and enough other cards to exile. A card with
            // no mana cost can't be cast for it (CR 118.6).
            if escape_is_cast && self.granted_escape(id).is_some() {
                if self.given_escape_castable(p, id, def, sorcery_timing, sources, changers) {
                    options.push(Choice::Cast(id));
                }
                continue;
            }
            // CR 601.3: "You may cast artifact spells from your graveyard
            // by paying 3 life in addition to paying their other costs."
            // (Noctis): for its costs and the rider's, with its usual
            // timing. A card's own way from the graveyard comes first
            // (`cast_way_of` takes the same order).
            let open = !self.grave_way_given(id, def);
            // CR 709.3: a split card is cast as one half, below.
            if open
                && def.layout != crate::card::Layout::Split
                && let Some(r) = self.grave_permission(p, id)
                && self.rider_payable(p, r, id, def, sources, changers)
                && self.granted_castable(
                    p,
                    &self.offer_basis(p, id, def, AltCast::None),
                    sorcery_timing,
                    sources,
                    changers,
                )
            {
                options.push(Choice::Cast(id));
            }
            // CR 715.3a, 720.3a, 709.3a, 712.11c: its Adventure, its Omen,
            // one half or its back face, when the permission covers that spell (an aftermath
            // half has its own way; fused halves only from a hand).
            if open
                && matches!(
                    def.layout,
                    crate::card::Layout::Adventure
                        | crate::card::Layout::Omen
                        | crate::card::Layout::Split
                        | crate::card::Layout::ModalDfc
                )
            {
                for (i, f) in def.faces.iter().enumerate() {
                    let face = self.pool.get(*f);
                    if face.is_land()
                        || face.keywords.contains(crate::card::Keyword::Aftermath)
                        || (def.layout == crate::card::Layout::Split && i >= 2)
                    {
                        continue;
                    }
                    if let Some(r) = self.grave_permission_as(p, id, Some(*f))
                        && self.rider_payable(p, r, id, face, sources, changers)
                        && self.castable(p, face, id, sorcery_timing, sources, changers)
                    {
                        options.push(Choice::CastFace {
                            card: id,
                            face: u8::try_from(i).unwrap_or(0),
                        });
                    }
                }
            }
        }
        if !ps.outside.is_empty() {
            self.outside_options(p, sorcery_timing, sources, changers, options);
        }
        self.hand_grant_options(p, sorcery_timing, sources, changers, options);
    }

    /// `card_grant_options` for a card in `p`'s graveyard with other faces
    /// to be cast as and a way a grant gives it (CR 709.3, 113.6b): each
    /// half (fused halves only from a hand, CR 702.102a), or the Adventure,
    /// Omen or modal back face, that the way would cast, in the order
    /// `cast_way_of` takes them.
    #[allow(clippy::too_many_arguments)]
    fn split_grant_options(
        &self,
        p: PlayerId,
        id: ObjId,
        def: &crate::card::CardDef,
        sorcery_timing: bool,
        sources: &Sources,
        changers: &[ObjId],
        options: &mut Vec<Choice>,
    ) {
        // The plain cast is taken before any of these (`whole_way_of`).
        if self.given_graveyard_cast(id) {
            return;
        }
        let (alt, flashback) = if def.flashback.is_none()
            && let Some(cost) = self.granted_flashback(id)
        {
            if cost.fixed().is_none() && def.faces.iter().all(|f| self.pool.get(*f).no_mana_cost) {
                return;
            }
            (AltCast::None, true)
        } else if let Some(alt) = self.granted_discard_way(id) {
            let add = granted_way_additional(alt).expect("a discard way");
            let none = if alt == AltCast::BeamMeUp {
                !self.beam_payable(p, id, def)
            } else {
                self.discard_candidates(p, add.discard_filter.as_ref(), id)
                    .is_empty()
            };
            if none {
                return;
            }
            (alt, matches!(alt, AltCast::JumpStart | AltCast::BeamMeUp))
        } else if def.mayhem.is_none()
            && self.mayhem_discarded.contains(&id)
            && self.granted_mayhem(id).is_some()
        {
            (AltCast::Mayhem, false)
        } else if def.escape.is_none() && self.granted_escape(id).is_some() {
            (AltCast::Escape, false)
        } else {
            return;
        };
        for (i, f) in def.faces.iter().take(2).enumerate() {
            let face = self.pool.get(*f);
            // An aftermath half has its own way (CR 702.127a), at the
            // same cost and exiled likewise; with escape given to the card,
            // the player chooses which permission to apply (Underworld
            // Breach's ruling).
            let aftermath = face.keywords.contains(crate::card::Keyword::Aftermath);
            let way = if aftermath {
                Choice::CastEscaped(id)
            } else {
                Choice::CastFace {
                    card: id,
                    face: u8::try_from(i).unwrap_or(0),
                }
            };
            if face.is_land() || (aftermath && alt != AltCast::Escape) || options.contains(&way) {
                continue;
            }
            // CR 702.34a, 702.133a: "if the resulting spell is an instant
            // or sorcery spell".
            if flashback && !face.is_instant() && !face.is_sorcery() {
                continue;
            }
            // CR 118.6: a half with no mana cost can't be cast for it.
            if face.no_mana_cost && matches!(alt, AltCast::Escape | AltCast::JumpStart) {
                continue;
            }
            if alt == AltCast::Escape
                && !self
                    .granted_escape(id)
                    .is_some_and(|n| self.escape_fodder(p, id, face, n))
            {
                continue;
            }
            // CR 601.2f: the face's own additional cost is paid too.
            if self.retraced_beside(id, face) {
                if self
                    .discard_way_rider(id)
                    .is_some_and(|r| self.own_cost_beside(p, id, face, &r))
                    && self.castable(p, face, id, sorcery_timing, sources, changers)
                {
                    options.push(way);
                }
                continue;
            }
            let basis = CostBasis {
                flashback,
                ..self.offer_basis(p, id, face, alt)
            };
            if self.as_face(id, *f, || {
                self.granted_castable(p, &basis, sorcery_timing, sources, changers)
            }) {
                options.push(way);
            }
        }
    }

    /// `card_grant_options` for `p`'s cards outside the game (CR 400.11a;
    /// `PlayerState::outside`): "you may play a permanent card you own
    /// from outside the game" (The Holodeck), a land with a land play, a
    /// spell any way it can be cast (`every_way_options`), each with its
    /// usual timing (CR 305.1, 601.3).
    pub(in crate::engine) fn outside_options(
        &self,
        p: PlayerId,
        sorcery_timing: bool,
        sources: &Sources,
        changers: &[ObjId],
        options: &mut Vec<Choice>,
    ) {
        // CR 723.4: a controlled player's cards outside the game aren't
        // the controller's to play.
        if self.player(p).outside.is_empty() || self.outside_hidden(p) {
            return;
        }
        for id in &self.player(p).outside {
            let id = *id;
            let any = self.outside_plays.contains(&p);
            let allows = |face| any || self.outside_permission(p, id, face).is_some();
            if sorcery_timing && self.may_play_another_land(p) {
                let mut lands = Vec::new();
                self.land_plays_of(id, &mut lands);
                lands.retain(|c| {
                    let back = matches!(c, Choice::CastFace { .. });
                    !options.contains(c) && allows(self.land_back(id).filter(|_| back))
                });
                options.append(&mut lands);
            }
            // CR 702.37c, 708.4: face down, from any zone it may be cast
            // from, judged as the 2/2 it would be.
            if self.pool.get(self.objects[id].def).morph.is_some()
                && !options.contains(&Choice::CastFaceDown(id))
                && allows(Some(self.pool.face_down(false)))
            {
                self.face_down_option(p, id, sorcery_timing, sources, options);
            }
            self.every_way_options(p, id, sorcery_timing, sources, changers, allows, options);
        }
    }

    /// The permission (its source and the source's ability) that lets `p`
    /// play `card`, one of their cards outside the game
    /// (`GraveRider::outside`), if any: its "Once during each of your
    /// turns" still open. Judged as the spell or land it would be, `face`
    /// (CR 601.3e), `None` for the card's own characteristics.
    pub(in crate::engine) fn outside_permission(
        &self,
        p: PlayerId,
        card: ObjId,
        face: Option<crate::card::CardRef>,
    ) -> Option<(ObjId, AbilityId)> {
        let o = self.objects.get(card)?;
        if o.owner != p || o.zone != Zone::Command {
            return None;
        }
        let chars = match face {
            Some(f) => self.spell_chars(f, p),
            None => self.zone_characteristics(card, o),
        };
        let def = self.pool.get(face.unwrap_or(o.def));
        self.card_grants_in_force()
            .find(|(src, who, a, g)| {
                *who == p
                    && matches!(&g.grant, GrantedWay::Cast(r)
                        if r.outside && (!r.once || self.grave_once_open(p, *src, *a)))
                    && GameState::card_covered(
                        &g.cards,
                        card,
                        o.owner,
                        &chars,
                        self.pool.mana_value_cost(def).mana_value(),
                        def,
                        Some(*src),
                        *who,
                    )
            })
            .map(|(src, _, a, _)| (src, a))
    }

    /// `p` plays (casts, or plays as a land) `card`, as its face `face` if
    /// any, one of their cards outside the game: it leaves the sideboard, and the permission's
    /// "Once during each of your turns" is used. Nothing for any other
    /// card.
    pub(in crate::engine) fn take_from_outside(
        &mut self,
        p: PlayerId,
        card: ObjId,
        face: Option<crate::card::CardRef>,
    ) {
        let Some(i) = self.player(p).outside.iter().position(|c| *c == card) else {
            return;
        };
        // A permanent's permission first; else a "this turn" one (Wish).
        if let Some(key) = self.outside_permission(p, card, face) {
            self.activated_once.push(key);
        } else if let Some(w) = self.outside_plays.iter().position(|x| *x == p) {
            self.outside_plays.remove(w);
        }
        let ps = self.player_mut(p);
        ps.outside.remove(i);
        ps.sideboard.remove(i);
    }

    /// The options to activate the abilities granted to `p`'s cards in
    /// exile (`GameState::exile_abilities`; Q, Stacking the Deck): its
    /// owner activates it (CR 602.2), with its conditions, timing, costs
    /// (mana, cards from the hand) and targets.
    #[cold]
    #[inline(never)]
    pub(in crate::engine) fn exile_ability_options(
        &self,
        p: PlayerId,
        sorcery_timing: bool,
        sources: &Sources,
        options: &mut Vec<Choice>,
    ) {
        for &(id, a) in &self.exile_abilities {
            if !self
                .objects
                .get(id)
                .is_some_and(|o| o.zone == Zone::Exile && o.owner == p)
            {
                continue;
            }
            let AbilityDef::Activated(ab) = self.pool.ability(a) else {
                continue;
            };
            if !(self.activation_permitted(p, id, a, ab, sorcery_timing)
                && self.ability_offer_payable(p, id, ab, sources, (None, None))
                && self.free_targets_available(p, &ab.targets, ab.free_targets, Some(id), None))
            {
                continue;
            }
            // "Exile a card from your hand": one option per card that
            // could be exiled, none without enough of them.
            if ab.cost.discard > 0 {
                let c = self.discard_candidates(p, ab.cost.discard_filter.as_ref(), id);
                if c.len() < ab.cost.discard as usize {
                    continue;
                }
                for d in self.offer_spared(p, id, ab, sources, c, true) {
                    options.push(Choice::Activate {
                        source: id,
                        ability: a,
                        sacrifice: None,
                        discard: Some(d),
                    });
                }
                continue;
            }
            options.push(Choice::Activate {
                source: id,
                ability: a,
                sacrifice: None,
                discard: None,
            });
        }
    }

    /// `p` plays the land `card` from their graveyard: a "Once during each
    /// of your turns, you may play ... from your graveyard" permission it
    /// is played by is used (The Holodeck), unless a permission without
    /// that limit lets it be played.
    /// The permission's source and the ability it gives the land ("If you
    /// do, it gains ...", Serra Paragon), if any.
    pub(in crate::engine) fn use_grave_land_once(
        &mut self,
        p: PlayerId,
        card: ObjId,
    ) -> Option<(ObjId, crate::card::AbilityId)> {
        let r = self.grave_permission(p, card).filter(|r| r.once).cloned()?;
        let key = self.grave_once_source(p, card, None, &r)?;
        self.activated_once.push(key);
        r.gains.map(|a| (key.0, a))
    }

    /// `card_grant_options` for `p`'s hand: abilities activated from it,
    /// foretell, and warp.
    fn hand_grant_options(
        &self,
        p: PlayerId,
        sorcery_timing: bool,
        sources: &Sources,
        changers: &[ObjId],
        options: &mut Vec<Choice>,
    ) {
        for id in &self.player(p).hand {
            let id = *id;
            let def = self.pool.get(self.objects[id].def);
            for a in self.granted_abilities(id) {
                if let AbilityDef::Activated(ab) = self.pool.ability(a)
                    && ab.from_hand
                {
                    self.hand_ability_options(p, id, a, ab, sorcery_timing, sources, options);
                }
            }
            // CR 702.143a: foretell, any time during its owner's turn, for
            // {2} (mana restricted to foretelling may pay it).
            if def.foretell.is_none()
                && !def.is_land()
                && (p == self.active_player || self.foretell_any_turn(p))
                && self.granted_foretell(id)
                && !options.contains(&Choice::Foretell(id))
                && self.payable_for(
                    p,
                    sources,
                    &self.foretell_cost(p).requirements(0),
                    Spend::Foretell,
                )
            {
                options.push(Choice::Foretell(id));
            }
            // CR 702.185a: cast for the warp cost instead, with a
            // permanent spell's timing.
            if def.warp.is_none()
                && !def.is_land()
                && self.granted_warp(id).is_some()
                && !options.contains(&Choice::CastWarp(id))
                && self.permanent_timing_ok(p, def, id, sorcery_timing)
                && self.alt_payable(p, id, def, AltCast::Warp, sources, changers)
                && self.targets_available(p, def.unkicked_cast_targets(), Some(id))
            {
                options.push(Choice::CastWarp(id));
            }
        }
    }

    /// Whether `b`'s spell may be cast now: its timing, its cost
    /// (`basis_payable`), and its targets.
    fn granted_castable(
        &self,
        p: PlayerId,
        b: &CostBasis,
        sorcery_timing: bool,
        sources: &Sources,
        changers: &[ObjId],
    ) -> bool {
        let (def, id) = (b.def, b.id);
        self.timing_ok(p, def, id, sorcery_timing)
            && self.basis_payable(b, sources, changers)
            && ((!def.spree.is_empty() || !def.tiered.is_empty()) && def.modes().is_some()
                || self.way_targets_available(b) && self.x_targets_payable(b, sources, changers))
    }

    /// The options to activate `ab` (ability `a`) of the card `id` in
    /// `p`'s hand (cycling, CR 702.29): mana, or life ("Cycling—Pay 2
    /// life.", CR 119.4); instant speed unless "Activate only as a
    /// sorcery" (transmute, CR 702.53a).
    #[inline]
    #[allow(clippy::too_many_arguments)]
    pub(in crate::engine) fn hand_ability_options(
        &self,
        p: PlayerId,
        id: ObjId,
        a: AbilityId,
        ab: &ActivatedAbility,
        sorcery_timing: bool,
        sources: &Sources,
        options: &mut Vec<Choice>,
    ) {
        // "You may pay {0} rather than pay cycling costs": a cost that gives
        // up a permanent or card is a choice beside it; one that doesn't is
        // never better.
        if let Some(free) = self.free_activation(id, ab, p) {
            self.hand_ability_options(p, id, a, &free, sorcery_timing, sources, options);
            if ab.cost.sacrifice.is_none() && ab.cost.discard == 0 {
                return;
            }
        }
        if !(ab.from_hand
            // Its timing, restrictions, and "only once each turn"
            // (forecast, CR 702.57b).
            && self.activation_permitted(p, id, a, ab, sorcery_timing)
            // CR 119.4, 602.2b: life the player can pay for this cost
            // (none above 0 under Karn's Sylex).
            && (ab.cost.life == 0
                || self.payable_ability_life(p, ab)
                    >= i32::try_from(ab.cost.life).unwrap_or(i32::MAX))
            && self.ability_offer_payable(p, id, ab, sources, (None, None))
            && self.free_targets_available(p, &ab.targets, ab.free_targets, Some(id), None))
        {
            return;
        }
        // CR 702.49a: one option per unblocked attacker that could be
        // returned.
        if let Some(k) = ab.keyword.filter(|k| k.returns_attacker()) {
            let rogue = (k == ActivatedKeyword::ReturnRogue)
                .then(|| self.pool.subtype_lookup("Rogue"))
                .flatten();
            for c in self.unblocked_attackers(p) {
                if rogue.is_some_and(|r| !self.characteristics(c).is_some_and(|x| x.has_subtype(r)))
                {
                    continue;
                }
                options.push(Choice::Activate {
                    source: id,
                    ability: a,
                    sacrifice: Some(c),
                    discard: None,
                });
            }
            return;
        }
        // "Cycling—Sacrifice a land." (Edge of Autumn): one option per
        // permanent that could be sacrificed, none without one.
        if let Some(SacCost::Filter(f)) = &ab.cost.sacrifice {
            let mut c = self.sacrifice_candidates(
                p,
                f,
                id,
                ab.cost.sacrifices_for(PaidFor::CastOrActivate),
            );
            if ab.cost.returns_tapped() && self.activation_mana(id, ab, p).total() > 0 {
                c.extend(self.returns_tapped_for_mana(p, f, id));
            }
            if c.len() < ab.cost.chosen_count() {
                return;
            }
            for s in self.offer_spared(p, id, ab, sources, c, false) {
                options.push(Choice::Activate {
                    source: id,
                    ability: a,
                    sacrifice: Some(s),
                    discard: None,
                });
            }
            return;
        }
        options.push(Choice::Activate {
            source: id,
            ability: a,
            sacrifice: None,
            discard: None,
        });
    }

    /// The options to activate an ability of a spell on the stack ("Any
    /// player may activate this ability but only if Lightning Storm is on
    /// the stack."), whoever controls the spell.
    /// `sources` is worked out only once there is one.
    #[cold]
    #[inline(never)]
    pub(in crate::engine) fn stack_ability_options(
        &self,
        p: PlayerId,
        sorcery_timing: bool,
        sources: &LazySources<'_>,
        options: &mut Vec<Choice>,
    ) {
        for id in self.stack.iter().copied() {
            let o = &self.objects[id];
            if o.kind != crate::state::ObjKind::Card || !self.flags_of(o).has_activated() {
                continue;
            }
            for a in &self.pool.get(o.def).ability_ids {
                if let AbilityDef::Activated(ab) = self.pool.ability(*a)
                    && ab.keyword == Some(ActivatedKeyword::OnStack)
                    && (ab.activators.is_some() || o.controller == p)
                {
                    self.graveyard_ability_options(p, id, *a, ab, sorcery_timing, sources, options);
                }
            }
        }
    }

    /// The options to activate `ab` (ability `a`) of the card `id` in
    /// `p`'s graveyard (CR 702.84a and friends: unearth).
    #[inline]
    #[allow(clippy::too_many_arguments)]
    pub(in crate::engine) fn graveyard_ability_options(
        &self,
        p: PlayerId,
        id: ObjId,
        a: AbilityId,
        ab: &ActivatedAbility,
        sorcery_timing: bool,
        sources: &Sources,
        options: &mut Vec<Choice>,
    ) {
        if !((ab.from_graveyard
            || ab.from_exile
            || ab.keyword == Some(ActivatedKeyword::OnStack))
            && self.activation_permitted(p, id, a, ab, sorcery_timing)
            // CR 119.4, 119.8, 602.2b: life the player can pay.
            && (ab.cost.life == 0
                || self.payable_ability_life(p, ab)
                    >= i32::try_from(ab.cost.life).unwrap_or(i32::MAX))
            && self.ability_offer_payable(p, id, ab, sources, (None, None))
            && self.free_targets_available(p, &ab.targets, ab.free_targets, Some(id), None)
            // "Mill four cards", "Sacrifice a Swamp and a Forest".
            && self.other_costs_payable(p, &ab.cost, id))
        {
            return;
        }
        // "Exile an instant or sorcery card from your graveyard" beside
        // it: other cards, enough.
        if let Some(g) = &ab.cost.exile_cards
            && !g.x
            && self.exile_candidates(p, g, id).len() < g.n as usize
        {
            return;
        }
        // "{2}{B}, Tap an untapped creature you control: Return this card
        // from your graveyard ...".
        if ab.cost.taps_chosen() {
            for c in self.tap_cost_options(p, ab, id, sources) {
                options.push(Choice::Activate {
                    source: id,
                    ability: a,
                    sacrifice: c,
                    discard: None,
                });
            }
            return;
        }
        // "{2}, Sacrifice an artifact or creature: Return this card from
        // your graveyard ...": one option per permanent that could be
        // sacrificed, none without enough of them.
        if let Some(SacCost::Filter(f)) = &ab.cost.sacrifice {
            let c = self.sacrifice_candidates(
                p,
                f,
                id,
                ab.cost.sacrifices_for(PaidFor::CastOrActivate),
            );
            if c.len() < ab.cost.chosen_count() {
                return;
            }
            for s in self.offer_spared(p, id, ab, sources, c, false) {
                options.push(Choice::Activate {
                    source: id,
                    ability: a,
                    sacrifice: Some(s),
                    discard: None,
                });
            }
            return;
        }
        // "{2}{U}, Discard two cards: Return this card from your graveyard
        // ...": one option per card that could be discarded, none without
        // enough of them.
        if ab.cost.discard > 0 {
            let mut c = self.discard_candidates(p, ab.cost.discard_filter.as_ref(), id);
            if c.len() < ab.cost.discard as usize {
                return;
            }
            if ab.cost.discard_random {
                c.truncate(1);
            }
            for d in self.offer_spared(p, id, ab, sources, c, true) {
                options.push(Choice::Activate {
                    source: id,
                    ability: a,
                    sacrifice: None,
                    discard: Some(d),
                });
            }
            return;
        }
        options.push(Choice::Activate {
            source: id,
            ability: a,
            sacrifice: None,
            discard: None,
        });
    }
}

impl GameState {
    /// CR 118.9: the alternative cost a static ability of one of
    /// `changers` gives `p`'s spell `def`, cast as the card `id`
    /// (`SpellGrant::alt`: "You may pay {W}{U}{B}{R}{G} rather than pay
    /// the mana cost for spells you cast."), with its source and ability:
    /// the first that applies. `used_ok`: a once-each-turn grant counts
    /// though used this turn (the spell on the stack used it).
    #[cold]
    #[inline(never)]
    pub(in crate::engine) fn granted_alt(
        &self,
        p: PlayerId,
        def: &crate::card::CardDef,
        id: ObjId,
        changers: &[ObjId],
        used_ok: bool,
    ) -> Option<(ObjId, AbilityId, &Cost, bool)> {
        for src in changers {
            for a in self.own_abilities(*src) {
                if let AbilityDef::CostChange(cc) = self.pool.ability(*a)
                    && let Some(g) = &cc.grant
                    && let Some(c) = g.alt.as_deref().or_else(|| g.emerge.then(emerge_cost))
                    && (used_ok || !g.alt_once || !self.activated_once.contains(&(*src, *a)))
                    && self.cost_change_applies(cc, p, def, id, *src)
                {
                    return Some((*src, *a, c, g.alt_once));
                }
            }
        }
        None
    }

    /// The permanents that can pay the part of `granted` that takes one
    /// ("Sacrifice a creature") and leave enough others for `own`, an
    /// additional cost of the same spell `id` (CR 118.9d, 601.2h).
    pub(in crate::engine) fn picks_beside(
        &self,
        p: PlayerId,
        granted: &Cost,
        own: &Cost,
        id: ObjId,
    ) -> Vec<ObjId> {
        let Some(crate::card::SacCost::Filter(f)) = &granted.sacrifice else {
            return Vec::new();
        };
        // Web-slinging's may be tapped for its mana first; the cast checks
        // that there is some to pay.
        let mut picks = if granted.web_slinging() {
            self.web_slinging_returns(p, true)
        } else {
            self.sacrifice_candidates(p, f, id, granted.sacrifices_for(PaidFor::CastOrActivate))
        };
        self.keep_spare(p, own, id, &mut picks);
        picks
    }

    /// Of `picks`, one of which pays an alternative cost of the spell `id`,
    /// those that leave enough permanents for its additional cost `own`.
    fn keep_spare(&self, p: PlayerId, own: &Cost, id: ObjId, picks: &mut Vec<ObjId>) {
        if let Some(crate::card::SacCost::Filter(f)) = &own.sacrifice
            && own.sacrifice_any == 0
        {
            let theirs = self.sacrifice_candidates_own(
                p,
                f,
                id,
                own.sacrifices_for(PaidFor::CastOrActivate),
            );
            picks.retain(|c| theirs.iter().filter(|t| *t != c).count() >= own.chosen_count());
        }
    }

    /// The unblocked attackers `p` could return for the sneak cost of `id`
    /// beside its additional cost `own` (CR 118.9d, 702.190a). None beside
    /// one that taps permanents or takes X of them: the cast settles only
    /// one choice of those.
    pub(in crate::engine) fn sneak_returns(
        &self,
        p: PlayerId,
        own: &Cost,
        id: ObjId,
    ) -> Vec<ObjId> {
        if own.sacrifice.is_some() && (own.taps_chosen() || own.sacrifice_any > 0) {
            return Vec::new();
        }
        let mut picks = self.unblocked_attackers(p).into_vec();
        self.keep_spare(p, own, id, &mut picks);
        picks
    }

    /// Whether `p` could pay `own`, an additional cost of the spell `id`,
    /// beside the granted alternative cost `granted`. (Not one that taps
    /// permanents: the cast settles only one choice of those.)
    pub(in crate::engine) fn payable_beside(
        &self,
        p: PlayerId,
        granted: &Cost,
        own: &Cost,
        id: ObjId,
    ) -> bool {
        granted.sacrifice.is_none()
            || !own.taps_chosen()
                && self.additional_payable(p, own, id)
                && !self.picks_beside(p, granted, own, id).is_empty()
    }

    /// Whether `p` may cast the card `id` as `def` now for an alternative
    /// cost a permanent gives it (`granted_alt`): with its usual timing, the cost's
    /// other parts payable ("collect evidence 10"), the rest of its
    /// costs payable, and its targets available.
    #[cold]
    #[inline(never)]
    pub(in crate::engine) fn granted_alt_castable(
        &self,
        p: PlayerId,
        def: &crate::card::CardDef,
        id: ObjId,
        sorcery_timing: bool,
        sources: &Sources,
        changers: &[ObjId],
    ) -> bool {
        if def.is_land() {
            return false;
        }
        let Some((_, a, cost, _)) = self.granted_alt(p, def, id, changers, false) else {
            return false;
        };
        // The spell's own additional costs are paid too (CR 118.9d), by
        // another permanent than this cost's.
        if cost.sacrifice.is_some()
            && !(self.payable_beside(p, cost, &def.additional, id)
                || def
                    .additional_or
                    .as_deref()
                    .is_some_and(|c| self.payable_beside(p, cost, c, id)))
        {
            return false;
        }
        // "If you cast a spell this way, you may cast it as though it had
        // flash." (Primal Prayers).
        let flash = || {
            matches!(self.pool.ability(a), AbilityDef::CostChange(cc)
                if cc.grant.as_ref().is_some_and(|g| g.alt_flash))
        };
        if !(self.timing_ok(p, def, id, sorcery_timing) || flash()) {
            return false;
        }
        // "by paying {E}" (CR 107.14).
        if cost.energy > self.player(p).energy {
            return false;
        }
        let other = if cost.web_slinging() {
            let basis = self.offer_basis(p, id, def, AltCast::Granted);
            let mana = self.cost_of(&basis, changers).total() > 0;
            let spare = self.picks_beside(p, cost, &def.additional, id);
            self.web_slinging_returns(p, mana)
                .iter()
                .any(|c| spare.contains(c))
        } else {
            self.additional_payable(p, cost, id)
        };
        if !other || !self.alt_payable(p, id, def, AltCast::Granted, sources, changers) {
            return false;
        }
        self.way_targets_available(&self.offer_basis(p, id, def, AltCast::Granted))
    }

    /// The options to cast the card `id`, `def`, for an alternative cost a
    /// permanent gives it (`granted_alt_castable`): `Choice::CastAlt`, or
    /// apart from it where that is a way of the card's own. A prototype
    /// card may be cast normally or prototyped, each judged by its own mana
    /// cost and characteristics (CR 718.3, 718.3a). `allowed`: whether the
    /// card (`false`), or its prototype, may be cast from there.
    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(in crate::engine) fn granted_alt_options(
        &self,
        p: PlayerId,
        def: &crate::card::CardDef,
        id: ObjId,
        sorcery_timing: bool,
        sources: &Sources,
        changers: &[ObjId],
        allowed: impl Fn(bool) -> bool,
        options: &mut Vec<Choice>,
    ) {
        let whole = if def.alt_cost.is_none() {
            Choice::CastAlt(id)
        } else {
            Choice::CastFaceAlt {
                card: id,
                face: GRANTED_WHOLE,
            }
        };
        if allowed(false)
            && !options.contains(&whole)
            && self.granted_alt_castable(p, def, id, sorcery_timing, sources, changers)
        {
            options.push(whole);
        }
        let Some(f) = def.prototype_face else {
            return;
        };
        let prototyped = Choice::CastFaceAlt {
            card: id,
            face: GRANTED_PROTOTYPED,
        };
        let face = self.pool.get(f);
        if allowed(true)
            && !options.contains(&prototyped)
            && self.as_face(id, f, || {
                self.granted_alt_castable(p, face, id, sorcery_timing, sources, changers)
            })
        {
            options.push(prototyped);
        }
    }

    /// `granted_alt_castable` for the other faces of the card `id` that are
    /// spells of their own: an Adventure, a split card's halves, a modal
    /// double-faced card's back, each judged alone (CR 709.3, 712.11c,
    /// 715.3a). `allowed`: whether the face may be cast from there.
    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(in crate::engine) fn granted_alt_faces(
        &self,
        p: PlayerId,
        id: ObjId,
        sorcery_timing: bool,
        sources: &Sources,
        changers: &[ObjId],
        allowed: impl Fn(usize) -> bool,
        options: &mut Vec<Choice>,
    ) {
        let def = self.pool.get(self.objects[id].def);
        if !matches!(
            def.layout,
            crate::card::Layout::Adventure
                | crate::card::Layout::Omen
                | crate::card::Layout::Split
                | crate::card::Layout::ModalDfc
        ) {
            return;
        }
        for (i, f) in def.faces.iter().enumerate() {
            let face = self.pool.get(*f);
            let choice = Choice::CastFaceAlt {
                card: id,
                face: u8::try_from(i).unwrap_or(0),
            };
            // CR 702.127a: an aftermath half only from a graveyard.
            if allowed(i)
                && !face.keywords.contains(crate::card::Keyword::Aftermath)
                && !options.contains(&choice)
                && self.as_face(id, *f, || {
                    self.granted_alt_castable(p, face, id, sorcery_timing, sources, changers)
                })
            {
                options.push(choice);
            }
        }
    }

    /// Whether `p` is paying the costs of a spell with emerge (CR 601.2h).
    pub(in crate::engine) fn casting_with_emerge(&self, p: PlayerId) -> bool {
        use crate::state::Flow;
        matches!(
            self.flow,
            Flow::Casting { .. }
                | Flow::ChoosingPhyrexian { .. }
                | Flow::ChoosingUncounterable { .. }
        ) && self.stack.last().is_some_and(|s| {
            let o = &self.objects[*s];
            o.kind != crate::state::ObjKind::Ability
                && o.controller == p
                && (self.pool.get(o.def).emerge || self.granted_emerge(*s))
        })
    }

    /// The parts other than mana of the granted alternative cost `spell`
    /// was cast for (`AltCast::Granted`), if it has any.
    #[cold]
    #[inline(never)]
    /// Whether the alternative cost `spell` (a spell, or a card being
    /// cast) has from a grant (`granted_alt`) is emerge's
    /// (`SpellGrant::emerge`).
    pub(in crate::engine) fn granted_emerge(&self, spell: ObjId) -> bool {
        let o = &self.objects[spell];
        // The face being judged, for a card not yet cast (`as_face`).
        let def = self.pool.get(match self.casting_face.get() {
            Some((card, face)) if card == spell => face,
            _ => o.def,
        });
        self.granted_alt(o.controller, def, spell, &self.cost_changers(), true)
            .is_some_and(|(_, a, _, _)| {
                matches!(self.pool.ability(a), AbilityDef::CostChange(cc)
                    if cc.grant.as_ref().is_some_and(|g| g.emerge && g.alt.is_none()))
            })
    }

    /// Whether `spell` is being cast for a web-slinging cost, its own or a
    /// granted one (CR 702.188a).
    pub(in crate::engine) fn cast_web_slinging(&self, spell: ObjId) -> bool {
        match self.objects[spell].alt {
            AltCast::WebSlinging => true,
            AltCast::Granted => self
                .granted_alt_rest(spell)
                .is_some_and(|c| c.web_slinging()),
            _ => false,
        }
    }

    pub(in crate::engine) fn granted_alt_rest(&self, spell: ObjId) -> Option<Cost> {
        let o = &self.objects[spell];
        let def = self.pool.get(o.def);
        let (_, _, c, _) =
            self.granted_alt(o.controller, def, spell, &self.cost_changers(), true)?;
        let rest = Cost {
            mana: ManaCost::default(),
            ..c.clone()
        };
        (rest != Cost::default()).then_some(rest)
    }
}

/// A granted emerge's other part (`SpellGrant::emerge`): a creature
/// sacrificed; its mana is the spell's own mana cost (`alt_base_cost`).
fn emerge_cost() -> &'static Cost {
    static C: std::sync::OnceLock<Cost> = std::sync::OnceLock::new();
    C.get_or_init(|| Cost {
        sacrifice: Some(crate::card::SacCost::Filter(
            crate::card::ObjFilter::creatures(),
        )),
        ..Cost::default()
    })
}
