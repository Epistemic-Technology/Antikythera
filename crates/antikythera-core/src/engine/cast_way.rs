//! How a cast begins (CR 601.2a): every way to cast a card is a
//! `CastWay`, and `begin_way` moves the card to the stack recording the
//! same facts for each (where it was cast from, the alternative used, the
//! face it is cast as).

use crate::card::{CardRef, GraveRider, Layout};
use crate::decision::{Choice, GRANTED_PROTOTYPED, GRANTED_WHOLE};
use crate::ids::{ObjId, PlayerId};
use crate::state::{AltCast, Flow, GameState, Zone};

/// One way to cast a card: what the cast records on the spell.
#[derive(Clone, Copy, Debug)]
#[allow(clippy::struct_excessive_bools)] // one per fact the spell records
pub(super) struct CastWay {
    /// The card (or the copy) cast.
    pub card: ObjId,
    /// The alternative used (`AltCast`).
    pub alt: AltCast,
    /// The characteristics the spell has, if not the card's: a face (an
    /// adventure, a split half, a bestowed Aura, CR 715.3, 709.3,
    /// 702.103b) or the face-down 2/2 (CR 708.2a).
    pub face: Option<CardRef>,
    /// Cast for its evoke cost (CR 702.74a).
    pub evoked: bool,
    /// Cast with flashback, or otherwise exiled as it leaves the stack
    /// (aftermath, harmonize; CR 702.34a, 702.127a, 702.180a).
    pub flashback: bool,
    /// An adventurer's or omen's spell (CR 715.3).
    pub adventure: bool,
    /// The creature chosen to be tapped for harmonize (CR 702.180b).
    pub tap: Option<ObjId>,
    /// Cast with a permanent sacrificed for its offering (CR 702.48a).
    pub offered: bool,
}

impl CastWay {
    pub(super) fn new(card: ObjId, alt: AltCast) -> Self {
        CastWay {
            card,
            alt,
            face: None,
            evoked: false,
            flashback: false,
            adventure: false,
            tap: None,
            offered: false,
        }
    }

    fn face(self, face: Option<CardRef>) -> Self {
        CastWay { face, ..self }
    }
}

impl GameState {
    /// The way a priority action casts its card, or `None` if it isn't
    /// one cast from where the card is (a land played as a face, CR
    /// 712.12; a prepared permanent's copy, cast by `cast_prepared`).
    #[allow(clippy::too_many_lines)] // one arm per way
    pub(super) fn way_of(&self, player: PlayerId, choice: &Choice) -> Option<CastWay> {
        let def_of = |card: ObjId| self.pool.get(self.objects[card].def);
        Some(match *choice {
            Choice::CastEvoke(card) => CastWay {
                evoked: true,
                ..CastWay::new(card, AltCast::None)
            },
            Choice::CastDash(card) => CastWay::new(card, AltCast::Dash),
            Choice::CastSneak(card) => CastWay::new(card, AltCast::Sneak),
            Choice::CastImpending(card) => CastWay::new(card, AltCast::Impending),
            Choice::CastWebSlinging(card) => CastWay::new(card, AltCast::WebSlinging),
            Choice::CastWarp(card) => CastWay::new(card, AltCast::Warp),
            // CR 601.3: by the permission, for its mana cost; not exiled.
            Choice::CastPermitted(card) => CastWay::new(card, AltCast::None),
            // CR 702.34a: for a flashback cost given to it, not its own.
            Choice::CastFlashback(card) => {
                let alt = if self.granted_flashback_free.contains(&card) {
                    AltCast::Free
                } else {
                    AltCast::Flashback
                };
                CastWay {
                    flashback: true,
                    ..CastWay::new(card, alt)
                }
            }
            // CR 702.138a: for its mana cost and other cards exiled.
            // Of a split card it is the aftermath half, exiled however it
            // was cast from there (CR 702.127a).
            Choice::CastEscaped(card) => {
                let half = self.aftermath_index(card);
                let faces = &def_of(card).faces;
                CastWay {
                    flashback: half.is_some(),
                    ..CastWay::new(card, Self::given_escape(def_of(card)))
                }
                .face(half.and_then(|i| faces.get(usize::from(i)).copied()))
            }
            Choice::CastFree(card) => CastWay::new(card, AltCast::Free),
            // CR 702.48a: the offering is an additional cost.
            Choice::CastOffered { card, how } => CastWay {
                offered: true,
                ..CastWay::new(card, how)
            },
            Choice::CastFreePrototyped(card) => {
                CastWay::new(card, AltCast::Free).face(def_of(card).prototype_face)
            }
            // CR 702.180a: from the graveyard, exiled as it leaves the
            // stack (as with flashback).
            Choice::CastHarmonize {
                card,
                tap,
                face,
                given,
            } => {
                let alt = if given {
                    AltCast::GrantedHarmonize
                } else {
                    AltCast::Harmonize
                };
                let main = def_of(card);
                CastWay {
                    flashback: true,
                    adventure: face.is_some()
                        && matches!(main.layout, Layout::Adventure | Layout::Omen),
                    tap,
                    ..CastWay::new(card, alt)
                }
                .face(face.and_then(|i| main.faces.get(usize::from(i)).copied()))
            }
            // CR 702.103b: on the stack it is the Aura, enchant creature,
            // from the start.
            Choice::CastBestow(card) => {
                CastWay::new(card, AltCast::Bestow).face(def_of(card).bestow_face)
            }
            // CR 702.96b: on the stack it is the spell without targets.
            // CR 702.140a: on the stack it is the mutating creature spell,
            // with its target.
            Choice::CastMutate(card) => {
                CastWay::new(card, AltCast::Mutate).face(def_of(card).mutate_face)
            }
            Choice::CastOverload(card) => {
                CastWay::new(card, AltCast::Overload).face(def_of(card).overload_face)
            }
            // CR 702.113a: the spell with the land target and the awaken
            // effects after its own.
            Choice::CastAwaken(card) => {
                CastWay::new(card, AltCast::Awaken).face(def_of(card).awaken_face)
            }
            // CR 702.146a, 712.8c: cast transformed, the back face's
            // characteristics on the stack.
            Choice::CastDisturb(card) => {
                CastWay::new(card, AltCast::Disturb).face(def_of(card).faces.first().copied())
            }
            // CR 718.3: a prototype card's alternative cost casts it
            // prototyped, the spell its prototype face; CR 702.148a: a
            // cleaved spell is its cleave face.
            Choice::CastAlt(card) => {
                // CR 118.9, 601.3: the top card of the library by a
                // permission paying life (Bolas's Citadel), chosen over
                // one for its mana cost (`Choice::Cast`).
                if self.objects[card].zone == Zone::Library
                    && self.top_permissions(player, card).iter().any(|t| t.life)
                {
                    return Some(CastWay::new(card, AltCast::PayLife));
                }
                let def = def_of(card);
                // CR 118.9: a card without one of its own is cast for the
                // alternative cost a permanent gives it.
                if def.alt_cost.is_none() && self.pool.alt_grants {
                    return Some(CastWay::new(card, AltCast::Granted));
                }
                CastWay::new(card, AltCast::AltCost).face(def.prototype_face.or(def.cleave_face))
            }
            Choice::CastFaceAlt {
                card,
                face: GRANTED_WHOLE,
            } => CastWay::new(card, AltCast::Granted),
            Choice::CastFaceAlt {
                card,
                face: GRANTED_PROTOTYPED,
            } => {
                // CR 701.65a: an airbent card's alternative cost is {2}.
                let airbent = self.objects[card].zone == Zone::Exile
                    && self.objects[card].alt == AltCast::Airbent;
                let alt = if airbent {
                    AltCast::Airbend
                } else {
                    AltCast::Granted
                };
                CastWay::new(card, alt).face(def_of(card).prototype_face)
            }
            Choice::CastFaceAlt { card, face } => {
                let main = def_of(card);
                CastWay {
                    adventure: matches!(main.layout, Layout::Adventure | Layout::Omen),
                    ..CastWay::new(card, AltCast::Granted)
                }
                .face(main.faces.get(usize::from(face)).copied())
            }
            Choice::CastFaceFree { card, face } => {
                let main = def_of(card);
                CastWay {
                    adventure: matches!(main.layout, Layout::Adventure | Layout::Omen),
                    ..CastWay::new(card, AltCast::Free)
                }
                .face(main.faces.get(usize::from(face)).copied())
            }
            // CR 708.2a: the spell has only face-down characteristics.
            Choice::CastFaceDown(card) => {
                let ward = matches!(
                    def_of(card).morph.as_deref(),
                    Some((_, crate::card::MorphKind::Disguise))
                );
                CastWay::new(card, AltCast::None).face(Some(self.pool.face_down(ward)))
            }
            Choice::CastFace { card, face } => {
                if self.objects[card].zone == Zone::Battlefield
                    || self.land_face(card, face).is_some()
                {
                    return None;
                }
                let main = def_of(card);
                let f = main.faces.get(usize::from(face)).copied();
                // CR 709.3: a split half from the graveyard by a way the
                // card has there (flashback, escape; given or its own),
                // which `cast_way_of` finds as for the whole card; a
                // permission to cast from there is for its mana cost.
                if self.objects[card].zone == Zone::Graveyard && main.layout == Layout::Split {
                    // CR 702.127a: the aftermath half is exiled however it
                    // was cast from there.
                    if self.aftermath_index(card) == Some(face) {
                        let alt = if self.free_flashback(card, main) {
                            AltCast::Free
                        } else {
                            AltCast::None
                        };
                        return Some(
                            CastWay {
                                flashback: true,
                                ..CastWay::new(card, alt)
                            }
                            .face(f),
                        );
                    }
                    if self.grave_way_given(card, main) {
                        return Some(self.whole_way_as(player, card, f).face(f));
                    }
                }
                // CR 715.3, 720.3: the Adventure or Omen of a card in the
                // graveyard with the flashback given to a card with that
                // spell's characteristics (Lier).
                if let Some(f) = f
                    && self.objects[card].zone == Zone::Graveyard
                    && matches!(main.layout, Layout::Adventure | Layout::Omen)
                    && self.face_flashback(player, card, f)
                {
                    return Some(
                        CastWay {
                            flashback: true,
                            adventure: true,
                            ..CastWay::new(card, AltCast::None)
                        }
                        .face(Some(f)),
                    );
                }
                // CR 715.3, 720.3, 712.11b: the Adventure, Omen or back face
                // by a way given to the card (retrace, escape).
                if self.objects[card].zone == Zone::Graveyard
                    && matches!(
                        main.layout,
                        Layout::Adventure | Layout::Omen | Layout::ModalDfc
                    )
                    && self.face_way_given(player, card, main)
                {
                    return Some(
                        CastWay {
                            adventure: main.layout != Layout::ModalDfc,
                            ..self.whole_way_as(player, card, f)
                        }
                        .face(f),
                    );
                }
                // From the top of the library, by the permission that
                // covers this face: for life when none takes mana.
                let alt = if self.objects[card].zone == Zone::Library {
                    let perms = self.top_permissions_as(player, card, f);
                    if !perms.is_empty() && perms.iter().all(|t| t.life) {
                        AltCast::PayLife
                    } else {
                        AltCast::None
                    }
                } else if self.objects[card].zone == Zone::Exile
                    && self.objects[card].alt == AltCast::Foretold
                {
                    // A foretold modal double-faced card's other face, for
                    // its foretell cost (CR 702.143a).
                    AltCast::Foretell
                } else if self.objects[card].zone == Zone::Exile {
                    // The same for one airbent or plotted (CR 701.65a,
                    // 702.170d), or by a permission "without paying its
                    // mana cost" (Narset, Enlightened Master; CR 715.3).
                    match (self.objects[card].alt, f) {
                        (AltCast::Airbent, _) => AltCast::Airbend,
                        (AltCast::Plotted, _) => AltCast::Free,
                        (_, Some(f)) => self.playable_alternative(player, card, face, f),
                        _ => AltCast::None,
                    }
                } else {
                    AltCast::None
                };
                CastWay {
                    adventure: matches!(main.layout, Layout::Adventure | Layout::Omen),
                    ..CastWay::new(card, alt)
                }
                .face(f)
            }
            Choice::Cast(id) => self.cast_way_of(player, id),
            _ => return None,
        })
    }

    /// The alternative cost a permission to play the exiled `card` has
    /// `player` cast its face number `i`, `face`, for, if one does
    /// (`PlayableExile::alternative`).
    fn playable_alternative(&self, player: PlayerId, card: ObjId, i: u8, face: CardRef) -> AltCast {
        let d = self.pool.get(face);
        self.exile_casts
            .as_ref()
            .and_then(|e| {
                e.playable
                    .iter()
                    .filter(|pe| {
                        pe.card == card
                            && pe.player == player
                            && pe.allows_face(Some(usize::from(i)))
                    })
                    // Free is another choice there (`CastFaceFree`).
                    .filter(|pe| !pe.either_cost(d))
                    .map(|pe| pe.alternative(d))
                    .find(|a| *a != AltCast::None)
            })
            .unwrap_or_else(|| {
                // By a permanent's permission to play the cards exiled with
                // it (Valgavoth, Terror Eater; CR 607.2a).
                if self.linked_face_cast(player, card, face) {
                    self.linked_permission(player, card).alternative()
                } else {
                    AltCast::None
                }
            })
    }

    /// A graveyard card given flashback {0} until end of turn, without
    /// flashback of its own: cast without paying its mana cost.
    fn free_flashback(&self, id: ObjId, def: &crate::card::CardDef) -> bool {
        def.flashback.is_none() && self.granted_flashback_free.contains(&id)
    }

    /// The way `Choice::Cast` casts `id`, from where it is.
    fn cast_way_of(&self, player: PlayerId, id: ObjId) -> CastWay {
        let o = &self.objects[id];
        // CR 702.127a: a split card in the graveyard is cast as its
        // aftermath half, and exiled as it leaves the stack (as with
        // flashback).
        if o.zone == Zone::Graveyard
            && let Some(i) = self.aftermath_index(id)
        {
            return CastWay {
                flashback: true,
                ..CastWay::new(id, AltCast::None)
            }
            .face(self.pool.get(o.def).faces.get(usize::from(i)).copied());
        }
        self.whole_way_of(player, id)
    }

    /// `cast_way_of` leaving aftermath aside: the way of the other half
    /// too.
    pub(super) fn whole_way_of(&self, player: PlayerId, id: ObjId) -> CastWay {
        self.whole_way_as(player, id, None)
    }

    /// `whole_way_of` the card cast as its face `face`, which has costs of
    /// its own.
    #[allow(clippy::too_many_lines)] // one arm per way
    fn whole_way_as(&self, player: PlayerId, id: ObjId, face: Option<CardRef>) -> CastWay {
        let o = &self.objects[id];
        // "If you cast a spell this way, pay life equal to its mana value
        // rather than pay its mana cost." (CR 118.9): only when no
        // permission to play the top card lets it be cast for its mana cost.
        if o.zone == Zone::Library {
            let perms = self.top_permissions(player, id);
            let alt = if !perms.is_empty() && perms.iter().all(|t| t.life) {
                AltCast::PayLife
            } else {
                AltCast::None
            };
            return CastWay::new(id, alt);
        }
        // CR 702.34a: a card cast from the graveyard is cast with
        // flashback.
        let gdef = self.pool.get(o.def);
        // "You may cast this card from your graveyard" given until end of
        // turn: for its mana cost, and not exiled (a grant of flashback
        // too would exile it, so the plain cast is taken).
        if o.zone == Zone::Graveyard
            && gdef.flashback.is_none()
            && self.granted_graveyard_cast.contains(&id)
        {
            return CastWay::new(id, AltCast::None);
        }
        // CR 601.3: a permission to cast it from the graveyard ("You may
        // cast artifact spells from your graveyard ..."): for its costs
        // (the rider's are recorded by `cast_choice`), not exiled.
        if o.zone == Zone::Graveyard
            && self.card_grants_live()
            && self.grave_way_open(id, gdef)
            && self.grave_permission(player, id).is_some()
        {
            return CastWay::new(id, AltCast::None);
        }
        // Flashback granted until end of turn: for its mana cost.
        // Flashback a permanent gives it (CR 113.6b): for its granted cost.
        let live = o.zone == Zone::Graveyard && self.card_grants_live();
        let escape = gdef.flashback.is_none()
            && !self.granted_flashback.contains(&id)
            && !(live && self.granted_flashback(id).is_some());
        // Jump-start or retrace a permanent gives it (CR 702.133a,
        // 702.81a): for its mana cost and a card discarded.
        if escape
            && live
            && let Some(alt) = self.granted_discard_way(id)
        {
            // With an additional cost of the card's own, the discard is a
            // rider (`cast_choice`).
            if self.retraced_beside(id, face.map_or(gdef, |f| self.pool.get(f))) {
                return CastWay::new(id, AltCast::None);
            }
            return CastWay {
                flashback: matches!(alt, AltCast::JumpStart | AltCast::BeamMeUp),
                ..CastWay::new(id, alt)
            };
        }
        // Mayhem: a card discarded this turn, cast for its mayhem cost (a
        // card with escape too uses escape only when it wasn't discarded
        // this turn).
        let mayhem = escape
            && (gdef.mayhem.is_some() || live && self.granted_mayhem(id).is_some())
            && self.mayhem_discarded.contains(&id);
        let flashback = o.zone == Zone::Graveyard && !escape;
        let alt = match (o.zone, o.alt) {
            (Zone::Hand, _) => AltCast::Hand,
            (Zone::Graveyard, _) if mayhem => AltCast::Mayhem,
            (Zone::Graveyard, _) if escape => AltCast::Escape,
            (Zone::Graveyard, _) if self.free_flashback(id, gdef) => AltCast::Free,
            (Zone::Exile, AltCast::Foretold) => AltCast::Foretell,
            // CR 702.170d: without paying its mana cost.
            (Zone::Exile, AltCast::Plotted) => AltCast::Free,
            // "You may cast that card without paying its mana cost."
            (Zone::Exile, _)
                if self.exile_casts.as_ref().is_some_and(|e| {
                    e.playable
                        .iter()
                        .any(|pe| pe.card == id && pe.player == player && pe.free)
                }) =>
            {
                AltCast::Free
            }
            // "If you cast a spell this way, pay life equal to its mana
            // value rather than pay its mana cost." (CR 118.9).
            (Zone::Exile, _)
                if self.exile_casts.as_ref().is_some_and(|e| {
                    e.riders
                        && e.playable
                            .iter()
                            .any(|pe| pe.card == id && pe.player == player && pe.rider.life)
                }) =>
            {
                AltCast::PayLife
            }
            // "... by waterbending {X} rather than paying its mana cost,
            // where X is its mana value" (CR 118.9, 701.67a).
            (Zone::Exile, _)
                if self.exile_casts.as_ref().is_some_and(|e| {
                    e.riders
                        && e.playable
                            .iter()
                            .any(|pe| pe.card == id && pe.player == player && pe.rider.waterbend)
                }) =>
            {
                AltCast::Waterbend
            }
            // The same from a permanent's permission to play the cards
            // exiled with it (Valgavoth, Terror Eater; CR 607.2a).
            (Zone::Exile, _)
                if !self.linked_exiles.is_empty()
                    && self.linked_exiles.iter().any(|l| l.card == id)
                    && self.linked_permission(player, id).life =>
            {
                AltCast::PayLife
            }
            // "... from among cards exiled with Maralen this turn without
            // paying its mana cost" (CR 118.9).
            (Zone::Exile, _)
                if !self.linked_exiles.is_empty()
                    && self.linked_exiles.iter().any(|l| l.card == id)
                    && self.linked_permission(player, id).free =>
            {
                AltCast::Free
            }
            // CR 701.65a: for {2}.
            (Zone::Exile, AltCast::Airbent) => AltCast::Airbend,
            _ => AltCast::None,
        };
        CastWay {
            flashback,
            ..CastWay::new(id, alt)
        }
    }

    /// "you may play a card exiled with Raphael" (`state::ONE_OF`): `p`
    /// playing `id` by such a permission ends the permission for the
    /// other cards it covered. Another permission for other cards, from
    /// the same source resolving again, stays (Locke, Treasure Hunter).
    pub(super) fn use_one_of(&mut self, p: PlayerId, id: ObjId) {
        let Some(e) = &mut self.exile_casts else {
            return;
        };
        let Some((src, two, mark, group)) = e
            .playable
            .iter()
            .find(|pe| {
                pe.card == id
                    && pe.player == p
                    && (pe.own_ends == crate::state::ONE_OF || pe.one_of.is_some())
            })
            .map(|pe| {
                let mark = pe.own_ends == crate::state::ONE_OF;
                (pe.source, pe.two && pe.one_of.is_some(), mark, pe.one_of)
            })
        else {
            return;
        };
        // One permission for each attack (Raphael, Most Attitude): the
        // others still cover the other cards.
        if mark
            && let Some(i) = e
                .one_of_plays
                .iter()
                .position(|(q, s, _)| (*q, *s) == (p, src))
        {
            e.one_of_plays[i].2 -= 1;
            if e.one_of_plays[i].2 > 0 {
                e.playable.retain(|pe| pe.card != id || pe.player != p);
                return;
            }
            e.one_of_plays.swap_remove(i);
        }
        // "You may play up to two of those cards" (March of Reckless
        // Joy): the first play leaves the others one.
        if two {
            e.playable.retain(|pe| pe.card != id || pe.player != p);
            for pe in &mut e.playable {
                if pe.player == p && pe.source == src && pe.one_of == group {
                    pe.two = false;
                }
            }
            return;
        }
        // The effect may have happened twice for the same cards (Idol of
        // Endurance untapped): each is a permission of its own, so one goes.
        let mut ended: Vec<ObjId> = Vec::new();
        e.playable.retain(|pe| {
            if pe.player != p || pe.source != src {
                return true;
            }
            if mark {
                return pe.own_ends != crate::state::ONE_OF;
            }
            if pe.one_of != group || (pe.card != id && ended.contains(&pe.card)) {
                return true;
            }
            ended.push(pe.card);
            false
        });
    }

    /// Whether `choice` casts its card by an effect's permission for that
    /// card (`PlayableExile`), not by a way of the card's own from the
    /// graveyard or one given it there (flashback, escape, mayhem ...).
    fn by_card_permission(&self, choice: &Choice, way: &CastWay) -> bool {
        let o = &self.objects[way.card];
        if o.zone != Zone::Graveyard {
            return true;
        }
        let def = self.pool.get(o.def);
        match choice {
            Choice::CastFlashback(_)
            | Choice::CastEscaped(_)
            | Choice::CastHarmonize { .. }
            | Choice::CastDisturb(_) => false,
            Choice::Cast(_) => self.grave_way_open(way.card, def),
            // A face goes by the way the whole card has there, an
            // aftermath card's other half never does.
            Choice::CastFace { .. } => {
                self.aftermath_index(way.card).is_some() || self.grave_way_open(way.card, def)
            }
            _ => true,
        }
    }

    /// The rider of the permission `choice` casts a graveyard card by (its
    /// added cost, a finality counter; CR 601.3), if there is one.
    fn choice_rider(&self, player: PlayerId, choice: &Choice, way: &CastWay) -> Option<GraveRider> {
        if self.objects[way.card].zone != Zone::Graveyard {
            return None;
        }
        let card_def = self.pool.get(self.objects[way.card].def);
        match choice {
            Choice::Cast(_) | Choice::CastPermitted(_) | Choice::CastFace { .. }
                if way.alt == AltCast::None && !way.flashback && self.card_grants_live() =>
            {
                if matches!(choice, Choice::CastPermitted(_))
                    || !self.grave_way_given(way.card, card_def)
                {
                    self.grave_permission_as(player, way.card, way.face)
                        .cloned()
                } else if matches!(choice, Choice::Cast(_) | Choice::CastFace { .. })
                    && !self.granted_graveyard_cast.contains(&way.card)
                    && self
                        .retraced_beside(way.card, way.face.map_or(card_def, |f| self.pool.get(f)))
                {
                    self.discard_way_rider(way.card)
                } else {
                    None
                }
            }
            // CR 118.9: for an alternative cost of the card's own, by
            // the same permission or a retrace given it; not the ways
            // the card says it may be cast from a graveyard. The same for
            // one a permanent gives it (Fist of Suns).
            Choice::CastEvoke(_)
            | Choice::CastDash(_)
            | Choice::CastImpending(_)
            | Choice::CastWebSlinging(_)
            | Choice::CastOverload(_)
            | Choice::CastFaceDown(_)
            | Choice::CastOffered { .. }
            | Choice::CastAwaken(_)
            | Choice::CastFaceAlt {
                face: GRANTED_WHOLE | GRANTED_PROTOTYPED,
                ..
            } => self.alternative_permission(player, way.card, way.face),
            Choice::CastAlt(_)
                if way.alt == AltCast::Granted
                    || (way.alt == AltCast::AltCost && !card_def.blitz_graveyard) =>
            {
                self.alternative_permission(player, way.card, way.face)
            }
            // Without paying its mana cost by a permission that names no
            // zone (Fires of Invention), not by an effect's for this card.
            Choice::CastFree(c)
            | Choice::CastFreePrototyped(c)
            | Choice::CastFaceFree { card: c, .. }
                if !self.exile_casts.as_ref().is_some_and(|e| {
                    e.playable
                        .iter()
                        .any(|pe| pe.card == *c && pe.player == player)
                }) =>
            {
                self.alternative_permission(player, way.card, way.face)
            }
            // Not by a grant that is about sneak itself (Ninja Teen).
            Choice::CastSneak(c) if self.granted_sneak(*c).is_none() => {
                self.alternative_permission(player, way.card, way.face)
            }
            Choice::CastBestow(_) if !card_def.bestow_graveyard => {
                self.alternative_permission(player, way.card, way.face)
            }
            Choice::CastMutate(_) if !card_def.mutate_graveyard => {
                self.alternative_permission(player, way.card, way.face)
            }
            _ => None,
        }
    }

    /// Cast `choice`'s card the way it names: what the choice uses up (a
    /// once-each-turn permission), then `begin_way`.
    #[allow(clippy::too_many_lines)] // one arm per permission used up
    pub(super) fn cast_choice(&mut self, player: PlayerId, choice: &Choice) {
        let Some(way) = self.way_of(player, choice) else {
            return;
        };
        let mut top_counter = false;
        let mut top_remove = false;
        let card = way.card;
        if self.by_card_permission(choice, &way) {
            // The permission is used up, but what it adds to the cast still
            // holds: kept until the cast begins.
            let rider = match &self.exile_casts {
                Some(e) if e.riders => self.permission_rider(player, card),
                _ => crate::card::CastRider::default(),
            };
            self.use_one_of(player, card);
            if !rider.is_none()
                && let Some(e) = &mut self.exile_casts
            {
                e.effect_riders.push((player, card, rider));
            }
        }
        let from = self.objects[way.card].zone;
        // Another face of a card in exile, by a permanent's permission to
        // play the cards exiled with it or by an effect's.
        let linked = match (choice, way.face) {
            (Choice::CastFace { .. }, Some(f)) => {
                from == Zone::Exile && self.linked_face_cast(player, way.card, f)
            }
            _ => true,
        };
        // "Once each turn, you may cast a spell ... from among cards exiled
        // with Maralen this turn": that permission is used.
        if from == Zone::Exile
            && (!self.linked_exiles.is_empty() || self.counter_play_sources > 0)
            && linked
            && let Some(used) = self.linked_once_use(player, way.card)
        {
            self.activated_once.push(used);
        }
        // Free by one permission, from the top of the library by another:
        // that one is used as by any cast from there.
        let free_top = from == Zone::Library
            && way.alt == AltCast::Free
            && matches!(
                self.free_cast_permission(player, card, way.face),
                Some(super::casting::FreeUse::Elsewhere)
            );
        match *choice {
            // "You may cast spells from your hand without paying their
            // mana costs." (CR 118.9); a once-each-turn permission is used.
            Choice::CastFree(card)
            | Choice::CastFreePrototyped(card)
            | Choice::CastOffered {
                card,
                how: AltCast::Free,
            }
            | Choice::CastFaceFree { card, .. }
                if !free_top =>
            {
                if let Some(super::casting::FreeUse::Once(src, a)) =
                    self.free_cast_permission(player, card, way.face)
                {
                    self.activated_once.push((src, a));
                }
            }
            // "Once each turn, you may cast ... from the top of your
            // library": a card cast face down, judged as the spell it is
            // (CR 708.4).
            Choice::CastFaceDown(id) if self.objects[id].zone == Zone::Library => {
                let perms = self.top_permissions_as(player, id, Some(self.pool.face_down(false)));
                if !perms.iter().any(|t| !t.once)
                    && let Some((src, a)) = perms.first().and_then(|t| t.src)
                {
                    self.activated_once.push((src, a));
                }
            }
            // The same for its Adventure or other half.
            Choice::CastFace { card, face } if self.objects[card].zone == Zone::Library => {
                let f = self
                    .pool
                    .get(self.objects[card].def)
                    .faces
                    .get(usize::from(face))
                    .copied();
                let perms = self.top_permissions_as(player, card, f);
                if !perms.iter().any(|t| !t.once)
                    && let Some((src, a)) = perms.first().and_then(|t| t.src)
                {
                    self.activated_once.push((src, a));
                }
            }
            // "Once each turn, you may cast ... from the top of your
            // library": that permission is used unless another lets the
            // card be cast.
            _ if from == Zone::Library => {
                let id = way.card;
                // CR 601.3e: judged as the spell it is, bestowed or not.
                let mut perms = self.top_permissions_as(player, id, way.face);
                // Of those that ask life and those that don't, the kind the
                // cast uses.
                let life = way.alt == AltCast::PayLife;
                perms.retain(|t| t.life == life);
                if !perms.iter().any(|t| !t.once)
                    && let Some((src, a)) = perms.first().and_then(|t| t.src)
                {
                    self.activated_once.push((src, a));
                }
                // "If you cast a creature spell this way, that creature
                // enters with an additional +1/+1 counter on it."
                top_remove = !perms.is_empty() && perms.iter().all(|t| t.remove);
                top_counter = perms.iter().any(|t| t.counter)
                    && way
                        .face
                        .map_or_else(
                            || self.card_types(&self.objects[id]),
                            |f| self.pool.get(f).types,
                        )
                        .contains(crate::card::CardType::Creature);
            }
            // CR 400.11a: a card cast from outside the game leaves the
            // sideboard, its permission used (The Holodeck).
            Choice::Cast(id) if self.objects[id].zone == Zone::Command => {
                self.take_from_outside(player, id);
            }
            _ => {}
        }
        self.use_granted_alt(player, &way);
        // CR 601.3: the rider of the permission it is cast by (its added
        // cost, a finality counter), kept for payment and resolution.
        let rider = self.choice_rider(player, choice, &way);
        // "Once during each of your turns": that permission is used.
        let mut gains = None;
        if let Some(r) = &rider
            && let Some(key) = self.grave_once_source(player, way.card, way.face, r)
        {
            self.activated_once.push(key);
            // "If you do, it gains ..." (Serra Paragon).
            gains = r.gains.map(|a| (key.0, a));
        }
        // "You may cast a creature spell from your graveyard this turn."
        // (The Tomb of Aclazotz): that permission is used up.
        if let Some(r) = rider.as_ref().filter(|r| r.one)
            && let Some(i) = self
                .grave_turn_grants
                .iter()
                .position(|(who, _, g)| *who == player && g == r)
        {
            self.grave_turn_grants.remove(i);
        }
        // "a permanent spell of each permanent type": that type is used.
        if rider.as_ref().is_some_and(|r| r.each_type) {
            self.use_grave_type(player, way.card, way.face);
        }
        let remove = if from == Zone::Exile
            && linked
            && self.linked_exiles.iter().any(|l| l.card == way.card)
        {
            self.linked_permission(player, way.card).remove
        } else {
            u8::from(top_remove)
        };
        let spell = self.begin_way(player, way);
        if let Some(e) = &mut self.exile_casts {
            e.effect_riders.retain(|r| r.1 != card);
        }
        if top_counter {
            let objects = &self.objects;
            self.top_counter_spells
                .retain(|s| objects.get(*s).is_some_and(|o| o.zone == Zone::Stack));
            self.top_counter_spells.push(spell);
        }
        if remove > 0 {
            self.exile_cast_costs.push((spell, remove));
        }
        if let Some((src, a)) = gains {
            self.spell_grants.push((
                spell,
                crate::card::KeywordSet::NONE,
                src,
                player,
                true,
                Some(a),
            ));
        }
        if let Some(r) = rider {
            self.cast_beside(spell, r);
        }
    }

    /// "Once each turn, you may pay {0} rather than pay the mana cost ...":
    /// a cast for that cost uses the permanent's grant.
    fn use_granted_alt(&mut self, player: PlayerId, way: &CastWay) {
        if way.alt != AltCast::Granted {
            return;
        }
        let def = self
            .pool
            .get(way.face.unwrap_or(self.objects[way.card].def));
        if let Some((src, a, _, true)) =
            self.granted_alt(player, def, way.card, &self.cost_changers(), false)
        {
            self.activated_once.push((src, a));
        }
    }

    /// The way an effect casts a card for the alternative cost chosen
    /// (`effect_own_ways`), with what that uses up.
    pub(super) fn effect_own_way(&mut self, player: PlayerId, own: &Choice) -> Option<CastWay> {
        let way = self.way_of(player, own)?;
        self.use_granted_alt(player, &way);
        Some(way)
    }

    /// The alternative cost chosen for the pending cast of `card`
    /// (`ExileCasts::own_ways`), no longer waiting.
    pub(super) fn take_own_way(&mut self, card: ObjId) -> Option<Choice> {
        let e = self.exile_casts.as_mut()?;
        let i = e.own_ways.iter().position(|(c, _)| *c == card)?;
        Some(e.own_ways.swap_remove(i).1)
    }

    /// The spell `spell` is cast by a permission or way that adds `r`
    /// (`grave_cast_spells`).
    pub(super) fn cast_beside(&mut self, spell: ObjId, r: crate::card::GraveRider) {
        let objects = &self.objects;
        self.grave_cast_spells
            .retain(|(s, _)| objects.get(*s).is_some_and(|o| o.zone == Zone::Stack));
        self.grave_cast_spells.push((spell, r));
    }

    /// Records on `spell`, cast `way` from `from`, its zone, evoke,
    /// flashback and adventure.
    fn record_cast_way(&mut self, spell: ObjId, from: Zone, way: &CastWay) {
        let cast = &mut self.objects[spell].cast;
        cast.set_cast_from(from);
        if way.evoked {
            cast.set_evoked(true);
        }
        // "Evoke—Exile a white card from your hand." (CR 702.74a): the
        // evoke cost is the card's alternative cost.
        if way.alt == AltCast::AltCost
            && self
                .pool
                .get(self.objects[spell].card)
                .alt_cost
                .as_ref()
                .is_some_and(|a| a.evoke)
        {
            self.objects[spell].cast.set_evoked(true);
        }
        let cast = &mut self.objects[spell].cast;
        if way.flashback {
            cast.set_flashback(true);
        }
        if way.adventure {
            cast.set_adventure(true);
        }
    }

    /// CR 601.2a: the card moves to the stack, cast `way`: where it was
    /// cast from ("if you cast it from your hand"), the alternative, the
    /// face, evoke, flashback, and adventure are recorded alike for every
    /// way; modes come before X, X before targets (CR 601.2b). The spell.
    pub(super) fn begin_way(&mut self, player: PlayerId, way: CastWay) -> ObjId {
        self.consecutive_passes = 0;
        let card = way.card;
        let from = self.objects[card].zone;
        // CR 307.1: whether a sorcery could have been cast now.
        let sorcery_timing = self.sorcery_time(player, None);
        // "If you cast it any time a sorcery couldn't have been cast" by its
        // own permission: cast by another (Vedalken Orrery), it isn't
        // sacrificed (Relic Ward's ruling). Judged before it moves.
        let own_flash = !sorcery_timing
            && self.pool.get(self.objects[card].def).flash_cleanup
            && !self.flash_besides_own(player, card);
        // A copy of a card cast from exile (cipher, CR 702.99a) is a copy
        // on the stack too (CR 707.12).
        let copy = self.objects[card].cast.copy();
        // CR 601.3: what the permission it is cast by adds to its cost,
        // kept for the payment (`spell_basis`).
        let rider = match &self.exile_casts {
            Some(e) if e.riders => self.permission_rider(player, card),
            _ => crate::card::CastRider::default(),
        };
        // "If you cast a spell this way, that creature enters with a
        // finality counter on it."
        let finality = from == Zone::Exile
            && self.exile_casts.as_ref().is_some_and(|e| e.riders)
            && self.linked_permission(player, card).finality;
        let owner = self.objects[card].owner;
        // CR 702.180b: the creature to tap is chosen now, and its power
        // comes off the cost, of the kicker too (CR 601.2f).
        let tapped = way.tap.map(|c| {
            let power = self.characteristics(c).map_or(0, |ch| ch.power.max(0));
            (c, u32::try_from(power).unwrap_or(0))
        });
        let spell = self.move_object(card, Zone::Stack, true);
        if let Some((c, power)) = tapped {
            self.harmonized.push((spell, c, power));
        }
        if way.offered {
            let objects = &self.objects;
            self.offered
                .retain(|s| objects.get(*s).is_some_and(|o| o.zone == Zone::Stack));
            self.offered.push(spell);
        }
        self.cast_origin = Some((spell, card, from));
        // CR 401.5: the new top card stays hidden until the spell is cast.
        if from == Zone::Library {
            self.top_hidden = self.player(owner).library.last().copied();
        }
        // The cost its miracle ability had (CR 702.94a).
        if way.alt == AltCast::Miracle
            && let Some(e) = &mut self.exile_casts
            && let Some(m) = e.miracle_granted.iter_mut().find(|m| m.0 == card)
        {
            m.0 = spell;
        }
        if finality && let Some(e) = &mut self.exile_casts {
            let objects = &self.objects;
            e.finality
                .retain(|s| objects.get(*s).is_some_and(|o| o.zone == Zone::Stack));
            e.finality.push(spell);
        }
        if !rider.is_none()
            && let Some(e) = &mut self.exile_casts
        {
            let objects = &self.objects;
            e.rider_spells
                .retain(|(s, _)| objects.get(*s).is_some_and(|o| o.zone == Zone::Stack));
            e.rider_spells.push((spell, rider));
        }
        if copy {
            self.objects[spell].cast = self.objects[spell].cast.copied();
        }
        self.objects[spell].controller = player;
        self.objects[spell].alt = way.alt;
        if let Some(d) = way.face {
            self.objects[spell].def = d;
            self.cbump();
        }
        self.record_cast_way(spell, from, &way);
        let def = self.pool.get(self.objects[spell].def);
        if own_flash {
            self.objects[spell].cast.set_instant_timing();
        }
        // "If you cast this spell during your main phase": judged now.
        if let Some(c) = def.cast_snapshot
            && self.condition_now(self.pool.condition(c), player, spell)
        {
            self.objects[spell].cast.set_as_cast();
        }
        // A spell without such a condition may enter as a copy of a
        // permanent with one (Clone, Copy Enchantment).
        if def.cast_snapshot.is_none()
            && !self.pool.cast_snapshots.is_empty()
            && def.types.is_permanent_type()
        {
            for i in 0..self.pool.cast_snapshots.len() {
                let c = self.pool.cast_snapshots[i];
                if self.condition_now(self.pool.condition(c), player, spell) {
                    self.cast_held.push((spell, c));
                }
            }
        }
        let def = self.pool.get(self.objects[spell].def);
        // "for each modified creature you controlled as you cast this
        // spell" (Lethal Exploit): counted now, kept as the spell's X.
        if let Some(i) = def.cast_count {
            let n = self.cast_count_now(spell, player, i);
            self.x_values.retain(|(id, _)| *id != spell);
            self.x_values.push((spell, n));
        }
        self.flow = if def.modes().is_some() {
            Flow::ChoosingMode {
                spell,
                sacrifice: None,
                discard: None,
            }
        } else {
            self.after_mode(spell)
        };
        spell
    }
}
