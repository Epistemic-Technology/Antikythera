//! Priority actions, casting (CR 601), and resolution (CR 608). What may be
//! cast (`permissions`), what it costs (`ways`, `costs`), paying (`payment`)
//! and target legality (`targets`) are in the child modules.

use smallvec::SmallVec;

mod by_hand;
mod cost_parts;
mod costs;
mod grants;
mod held;
mod payment;
mod permissions;
mod resolution;
mod targets;
mod ways;
use super::replace::OwnWay;
use costs::adjust_generic;
pub(super) use payment::{Barred, Sources, generic_mana, leaves_as_cost, pool_unit_index};
use payment::{
    CrewWay, Held, LazySources, Spend, cost_pick_choice, cost_spend, payment_plan_from, without,
};
pub(super) use permissions::FreeUse;
pub(super) use resolution::{EffectCtx, Idle};
pub(super) use targets::all_illegal;
use ways::CostBasis;

use crate::card::{
    AbilityDef, AbilityId, ActivatedKeyword, Affects, CardDest, CardSet, CardType, ChoiceKind,
    Cost, CounterKind, Effect, EffectCond, Keyword, KeywordSet, Layout, Modification, Recipient,
    Replacement, Replaces, SacCost, Subtype, TargetSpec,
};
use crate::decision::{Choice, DecisionKind};
use crate::event::Event;
use crate::ids::{ObjId, PlayerId};
use crate::mana::Color;
use crate::state::{
    Affected, AltCast, CastInfo, Chosen, ContinuousEffect, Duration, GameObject, GameState,
    ObjKind, StackAbility, Target, Zone,
};

/// The greatest X offered for a spell, an ability, suspend, or a face-up
/// cost. No rule bounds X (CR 107.3); the bound keeps an X that every
/// value would pay for from being tried without end (the search stops at
/// the first X that can't be paid).
const MAX_X_TRIED: u32 = 200;

/// One way a player may cast a card as an effect resolves
/// (`GameState::effect_casts`).
#[derive(Clone)]
pub(super) struct EffectCast {
    /// The characteristics of the spell it would be.
    face: crate::card::CardRef,
    /// The alternative cost it is cast for, if one is (CR 118.9a).
    own: Option<Choice>,
}

impl GameState {
    // ----- priority actions --------------------------------------------------------

    #[allow(clippy::too_many_lines)] // one block per zone cast from
    pub(super) fn priority_options(&self, p: PlayerId, mut options: Vec<Choice>) -> Vec<Choice> {
        // `options` is the last decision's emptied list (`spare_options`),
        // reused; else room for a typical listing, so it isn't regrown
        // push by push.
        debug_assert_eq!(options, []);
        if options.capacity() == 0 {
            options.reserve(8);
        }
        let sorcery_timing = self.sorcery_time(p, None);
        let ps = self.player(p);
        let sources = LazySources::new(self, p);
        let changers = self.cost_changers();
        let free_casts = (self.static_in_play(crate::state::StaticKinds::CAST_FREE)
            && self.may_cast_free(p))
            || self.next_spell_free.iter().any(|(who, ..)| *who == p);
        for id in &ps.hand {
            let def = self.pool.get(self.objects[*id].def);
            // Abilities activated from the hand (cycling, CR 702.29) cost
            // mana, or life ("Cycling—Pay 2 life.", CR 119.4); instant
            // speed unless "Activate only as a sorcery" (transmute, CR
            // 702.53a).
            if self.flags_of(&self.objects[*id]).has_activated() {
                for a in &def.ability_ids {
                    if let AbilityDef::Activated(ab) = self.pool.ability(*a) {
                        self.hand_ability_options(
                            p,
                            *id,
                            *a,
                            ab,
                            sorcery_timing,
                            &sources,
                            &mut options,
                        );
                    }
                }
            }
            // "You may cast spells from your hand without paying their
            // mana costs." (Omniscience): the card's other faces.
            if free_casts && !def.faces.is_empty() {
                self.free_face_options(p, *id, sorcery_timing, &mut options);
            }
            // CR 712.11b, 712.12: a modal double-faced card's back face is
            // played or cast instead.
            if def.layout == Layout::ModalDfc
                && let Some(&back) = def.faces.first()
            {
                self.back_face_option(
                    p,
                    *id,
                    back,
                    sorcery_timing,
                    &sources,
                    &changers,
                    &mut options,
                );
            }
            // CR 118.9: those faces for an alternative cost a permanent
            // gives (As Foretold).
            if self.pool.alt_grants && !changers.is_empty() && !def.faces.is_empty() {
                self.granted_alt_faces(
                    p,
                    *id,
                    sorcery_timing,
                    &sources,
                    &changers,
                    |_| true,
                    &mut options,
                );
            }
            if def.is_land() {
                if self.land_timing(p, def, *id, sorcery_timing) && self.may_play_another_land(p) {
                    options.push(Choice::PlayLand(*id));
                }
                // CR 702.168a, 708.4: a land card with disguise (Branch of
                // Vitu-Ghazi) may be cast face down as a 2/2 creature.
                if def.morph.is_some() {
                    self.face_down_option(p, *id, sorcery_timing, &sources, &mut options);
                }
                // CR 715.3: a land with an Adventure (Midgar, City of Mako
                // // Reactor Raid) is played as a land or cast as the
                // Adventure.
                if matches!(def.layout, Layout::Adventure | Layout::Omen) {
                    for (i, f) in def.faces.iter().enumerate() {
                        let face = self.pool.get(*f);
                        if self.castable(p, face, *id, sorcery_timing, &sources, &changers) {
                            options.push(Choice::CastFace {
                                card: *id,
                                face: u8::try_from(i).unwrap_or(0),
                            });
                        }
                    }
                }
                continue;
            }
            // "Cast this spell only during combat" (CR 601.3).
            if !self.cast_only_ok(p, def, *id) {
                continue;
            }
            // CR 715.3, 709.3: an adventurer's spell or a split card's
            // half is cast as that face; a split card with fuse, both
            // halves as its third face (CR 702.102a).
            if !def.faces.is_empty()
                && matches!(def.layout, Layout::Adventure | Layout::Omen | Layout::Split)
            {
                for (i, f) in def.faces.iter().enumerate() {
                    let face = self.pool.get(*f);
                    // CR 702.127a: an aftermath half only from a graveyard.
                    if face.keywords.contains(Keyword::Aftermath) {
                        continue;
                    }
                    if self.as_face(*id, *f, || {
                        self.castable(p, face, *id, sorcery_timing, &sources, &changers)
                    }) {
                        options.push(Choice::CastFace {
                            card: *id,
                            face: u8::try_from(i).unwrap_or(0),
                        });
                    }
                }
                if def.layout == Layout::Split {
                    continue;
                }
            }
            // Timing first, as `castable` does: off-timing cards, most of
            // the hand at most priorities, skip the call.
            if self.timing_ok(p, def, *id, sorcery_timing)
                && self.castable(p, def, *id, sorcery_timing, &sources, &changers)
            {
                options.push(Choice::Cast(*id));
            }
            // "You may cast spells from your hand without paying their
            // mana costs." (Omniscience), with the usual timing.
            if free_casts && self.timing_ok(p, def, *id, sorcery_timing) {
                self.free_cast_options(p, *id, &mut options);
            }
            // CR 118.9: an alternative cost a permanent gives the spells
            // its controller casts (Leyline of Mutation).
            if self.pool.alt_grants && !changers.is_empty() {
                self.granted_alt_options(
                    p,
                    def,
                    *id,
                    sorcery_timing,
                    &sources,
                    &changers,
                    |_| true,
                    &mut options,
                );
            }
            // Most cards have no other way to be cast from the hand.
            if !def.other_casts {
                continue;
            }
            self.own_way_options(
                p,
                *id,
                true,
                sorcery_timing,
                &sources,
                &changers,
                &mut options,
            );
            // CR 702.37c: face down as a 2/2 creature spell for {3}.
            if def.morph.is_some() {
                self.face_down_option(p, *id, sorcery_timing, &sources, &mut options);
            }
            if def.suspend.is_some() || def.foretell.is_some() || def.plot.is_some() {
                self.exile_actions(p, *id, sorcery_timing, &sources, &mut options);
            }
        }
        // CR 116.2b: turning a face-down permanent face up.
        if self.face_down_count > 0 {
            self.face_up_options(p, &sources, &mut options);
        }
        // CR 722.3c: a copy of a prepared permanent's prepare spell.
        if self.prepared_ever > 0 {
            self.prepared_options(p, sorcery_timing, &sources, &changers, &mut options);
        }
        // CR 709.5e: unlocking a Room's door, as a sorcery.
        if self.room_count > 0 && sorcery_timing {
            self.unlock_options(p, &sources, &mut options);
        }
        // "Any player may pay {2} for that player to ignore this effect
        // until end of turn." (Leonin Arbiter): any time they have
        // priority.
        if self.pool.search_bans && self.player_static_sources > 0 {
            self.search_ban_options(p, &sources, &mut options);
        }
        // "unless they pay {2} before that step" (Glass Asp).
        if self.pool.stops_delayed && !self.delayed_triggers.is_empty() {
            for (_, id, cost) in self.stoppable_delayed(p) {
                let ways = crate::card::SpendWays::default();
                let req = self.special_cost(p, cost.requirements(0));
                if !options.contains(&Choice::IgnoreSearchBan(id))
                    && self.payable_for(p, &sources, &req, Spend::Special(ways))
                {
                    options.push(Choice::IgnoreSearchBan(id));
                }
            }
        }
        // "You may pay {W} to end this effect." (the Licids, CR 116.2c).
        if !self.licids.is_empty() {
            for (id, cost) in self.licids_payable(p) {
                let ways = crate::card::SpendWays::default();
                let req = self.special_cost(p, cost.requirements(0));
                if self.payable_for(p, &sources, &req, Spend::Special(ways)) {
                    options.push(Choice::IgnoreSearchBan(id));
                }
            }
        }
        // "You may cast this card from exile." (Khan, Vengeful Heart; CR
        // 601.3): a face-up card its owner may cast, for its costs.
        if ps.exile_cast_cards > 0 {
            for id in &ps.exile {
                let o = &self.objects[*id];
                let def = self.pool.get(o.def);
                if def.exile_cast && o.kind == crate::state::ObjKind::Card && !o.exiled_face_down()
                {
                    if !options.contains(&Choice::Cast(*id))
                        && self.castable(p, def, *id, sorcery_timing, &sources, &changers)
                    {
                        options.push(Choice::Cast(*id));
                    }
                    if free_casts {
                        self.free_elsewhere_options(
                            p,
                            *id,
                            sorcery_timing,
                            |face| face.is_none(),
                            &mut options,
                        );
                    }
                }
            }
        }
        // Abilities that work from exile, activated by the card's owner
        // (Torrent Elemental, Greater Gargadon).
        if self.exile_works_cards > 0 {
            for id in &ps.exile {
                let o = &self.objects[*id];
                let def = self.pool.get(o.def);
                if !def.exile_works || o.kind != crate::state::ObjKind::Card || o.exiled_face_down()
                {
                    continue;
                }
                for a in &def.ability_ids {
                    if let AbilityDef::Activated(ab) = self.pool.ability(*a)
                        && ab.from_exile
                    {
                        self.graveyard_ability_options(
                            p,
                            *id,
                            *a,
                            ab,
                            sorcery_timing,
                            &sources,
                            &mut options,
                        );
                    }
                }
            }
        }
        // Activated abilities granted to cards in exile (Q, Stacking the
        // Deck).
        if !self.exile_abilities.is_empty() {
            self.exile_ability_options(p, sorcery_timing, &sources, &mut options);
        }
        // Abilities of a spell, activated while it is on the stack
        // (Lightning Storm).
        if self.pool.stack_activated && !self.stack.is_empty() {
            self.stack_ability_options(p, sorcery_timing, &sources, &mut options);
        }
        // CR 715.3d: a card on an adventure may be cast from exile (its
        // main face).
        if ps.adventures_in_exile > 0 {
            for id in &ps.exile {
                let o = &self.objects[*id];
                // CR 702.143a: a foretold card, on a later turn, for its
                // foretell cost.
                if o.alt == AltCast::Foretold {
                    let later = !self
                        .exile_casts
                        .as_ref()
                        .is_some_and(|e| e.foretold_this_turn.contains(id));
                    // One with several faces may be cast as any of them,
                    // for that face's foretell cost (Dream Devourer's
                    // rulings; CR 712.11b).
                    if later {
                        self.exile_cast_options(
                            p,
                            *id,
                            sorcery_timing,
                            |_| AltCast::Foretell,
                            |_| true,
                            &mut options,
                        );
                    }
                    continue;
                }
                // CR 701.65a: an airbent card, for {2}, with its usual
                // timing; a land can't be played this way.
                if o.alt == AltCast::Airbent {
                    self.exile_cast_options(
                        p,
                        *id,
                        sorcery_timing,
                        |_| AltCast::Airbend,
                        |_| true,
                        &mut options,
                    );
                    continue;
                }
                // CR 702.170d: a plotted card, free, during its owner's
                // main phase with the stack empty, on a later turn.
                if o.alt == AltCast::Plotted {
                    if sorcery_timing
                        && !self
                            .exile_casts
                            .as_ref()
                            .is_some_and(|e| e.foretold_this_turn.contains(id))
                    {
                        self.exile_cast_options(
                            p,
                            *id,
                            sorcery_timing,
                            |_| AltCast::Free,
                            |_| true,
                            &mut options,
                        );
                    }
                    continue;
                }
                if !o.cast.adventure() {
                    continue;
                }
                let def = self.pool.get(o.def);
                // CR 715.3d: a land on an adventure is played, not cast.
                if def.is_land() {
                    if self.land_timing(p, def, *id, sorcery_timing)
                        && self.may_play_another_land(p)
                    {
                        options.push(Choice::PlayLand(*id));
                    }
                    continue;
                }
                if self.castable(p, def, *id, sorcery_timing, &sources, &changers) {
                    options.push(Choice::Cast(*id));
                }
                if free_casts {
                    self.free_elsewhere_options(
                        p,
                        *id,
                        sorcery_timing,
                        |face| face.is_none(),
                        &mut options,
                    );
                }
                // CR 118.9: or for an alternative cost a permanent gives a
                // spell cast from exile (another Tlincalli Hunter).
                if self.pool.alt_grants && !changers.is_empty() {
                    self.granted_alt_options(
                        p,
                        def,
                        *id,
                        sorcery_timing,
                        &sources,
                        &changers,
                        |_| true,
                        &mut options,
                    );
                }
            }
        }
        // Impulse draw: exiled cards the player may play, paying their
        // costs, with the usual timing and land-play allowance (CR 305.2,
        // 601.3).
        if let Some(e) = &self.exile_casts
            && !e.playable.is_empty()
        {
            for pe in &e.playable {
                let Some(o) = self.objects.get(pe.card) else {
                    continue;
                };
                // CR 702.185a: a warped card, not until a later turn.
                // A graveyard card a target permission names ("You may
                // cast target ... card from your graveyard this turn").
                if pe.player != p
                    || !matches!(o.zone, Zone::Exile | Zone::Graveyard)
                    || pe.own_ends == crate::state::WARP_LATER
                {
                    continue;
                }
                // "for as long as you control Lightning".
                if pe.until == crate::card::PlayUntil::WhileYouControlSource
                    && !self
                        .objects
                        .get(pe.source)
                        .is_some_and(|s| s.zone == Zone::Battlefield && s.controller == p)
                {
                    continue;
                }
                // "for as long as Intet remains on the battlefield".
                if pe.until == crate::card::PlayUntil::WhileSourceRemains
                    && !self
                        .objects
                        .get(pe.source)
                        .is_some_and(|s| s.zone == Zone::Battlefield)
                {
                    continue;
                }
                // "... during your turn".
                if pe.rider.your_turn && self.active_player != p {
                    continue;
                }
                // "During your next turn, you may play that card.".
                if pe.until == crate::card::PlayUntil::DuringYourNextTurn
                    && (self.active_player != p || pe.own_ends != 1)
                {
                    continue;
                }
                // "During any turn you put a lore counter on this Saga".
                if pe.until == crate::card::PlayUntil::LoreCounterTurns
                    && !self.lore_put_this_turn.contains(&pe.source)
                {
                    continue;
                }
                // "During any turn you attacked with a Rogue".
                if pe.until == crate::card::PlayUntil::RogueTurns
                    && !self.attacked_with_rogue(p, pe.source)
                {
                    continue;
                }
                // "you may play it if you control a Kavu": judged now; "if
                // it's an instant or sorcery spell" is about the card.
                if let Some(c) = pe.cond
                    && !self.condition_for(self.pool.condition(c), p, pe.source, Some(pe.card))
                {
                    continue;
                }
                let def = self.pool.get(o.def);
                // CR 118.9: another face for an alternative cost a
                // permanent gives it, as for the whole card below.
                if self.pool.alt_grants
                    && !changers.is_empty()
                    && !def.faces.is_empty()
                    && o.zone == Zone::Exile
                    && !(pe.free || pe.rider.life || pe.rider.waterbend)
                {
                    // CR 702.102a: fused halves only from a hand.
                    self.granted_alt_faces(
                        p,
                        pe.card,
                        sorcery_timing,
                        &sources,
                        &changers,
                        |i| pe.allows_face(Some(i)) && !(def.layout == Layout::Split && i >= 2),
                        &mut options,
                    );
                }
                // "you may cast that card": a land face can't be played.
                if def.layout == Layout::ModalDfc
                    && let Some(&back) = def.faces.first()
                    && pe.allows_face(Some(0))
                    // "You may cast that card": its land face is played.
                    && !(pe.cast_only && self.pool.get(back).is_land())
                    // For its own costs, or below.
                    && (self.pool.get(back).is_land()
                        || pe.either_cost(self.pool.get(back))
                        || pe.alternative(self.pool.get(back)) == AltCast::None)
                    && !options.contains(&Choice::CastFace {
                        card: pe.card,
                        face: 0,
                    })
                {
                    self.back_face_option(
                        p,
                        pe.card,
                        back,
                        sorcery_timing,
                        &sources,
                        &changers,
                        &mut options,
                    );
                }
                // "... without paying its mana cost", with its usual
                // timing; "pay life equal to its mana value rather than
                // pay its mana cost" (CR 119.4: with that much life);
                // "... by waterbending {X} rather than paying its mana
                // cost" (CR 118.9: only that way).
                // "You may cast Equipment spells this way without paying
                // their mana costs." (Nahiri, Forged in Fury): or for the
                // mana cost, with an X (its ruling), as below.
                let either = pe.either_cost(def);
                if either
                    && pe.allows_face(None)
                    && !options.contains(&Choice::CastFree(pe.card))
                    && self.timing_ok(p, def, pe.card, sorcery_timing)
                    && self.exile_castable(p, pe.card, AltCast::Free)
                {
                    options.push(Choice::CastFree(pe.card));
                }
                // Its other faces (Sword of the Realms).
                if pe.rider.free_equipment {
                    self.either_cost_faces(p, pe, sorcery_timing, &mut options);
                }
                if pe.free || pe.rider.life || pe.rider.waterbend || pe.rider.free_equipment {
                    self.exile_cast_options(
                        p,
                        pe.card,
                        sorcery_timing,
                        |d| {
                            if pe.either_cost(d) {
                                AltCast::None
                            } else {
                                pe.alternative(d)
                            }
                        },
                        |i| pe.allows_face(i),
                        &mut options,
                    );
                }
                // CR 702.37c: face down, from any zone it may be cast from
                // (a land card with disguise too).
                if def.morph.is_some()
                    && pe.allows_face_down()
                    && !options.contains(&Choice::CastFaceDown(pe.card))
                {
                    self.face_down_option(p, pe.card, sorcery_timing, &sources, &mut options);
                }
                if def.is_land() {
                    if self.land_timing(p, def, pe.card, sorcery_timing)
                        && self.may_play_another_land(p)
                        && !pe.cast_only
                        && !options.contains(&Choice::PlayLand(pe.card))
                    {
                        options.push(Choice::PlayLand(pe.card));
                    }
                    continue;
                }
                if !either && pe.alternative(def) != AltCast::None {
                    continue;
                }
                if free_casts && !either {
                    self.free_elsewhere_options(
                        p,
                        pe.card,
                        sorcery_timing,
                        |face| pe.allows_face(face) && !(pe.adventure && face.is_none()),
                        &mut options,
                    );
                }
                if !def.faces.is_empty()
                    && matches!(def.layout, Layout::Adventure | Layout::Omen | Layout::Split)
                {
                    for (i, f) in def.faces.iter().enumerate() {
                        let face = self.pool.get(*f);
                        // CR 702.127a, 702.102a: an aftermath half only
                        // from a graveyard, fused halves only from a hand.
                        if face.keywords.contains(Keyword::Aftermath)
                            || (def.layout == Layout::Split && i >= 2)
                            || !pe.allows_face(Some(i))
                        {
                            continue;
                        }
                        if self.castable(p, face, pe.card, sorcery_timing, &sources, &changers) {
                            options.push(Choice::CastFace {
                                card: pe.card,
                                face: u8::try_from(i).unwrap_or(0),
                            });
                        }
                    }
                    if def.layout == Layout::Split || pe.adventure {
                        continue;
                    }
                }
                // A graveyard card with a way of its own from there: `Cast`
                // is that way (flashback), the permission's cast a choice
                // beside it (CR 601.2b).
                let cast = if o.zone == Zone::Graveyard
                    && !self.grave_way_open(pe.card, def)
                    && !self.granted_graveyard_cast.contains(&pe.card)
                {
                    Choice::CastPermitted(pe.card)
                } else {
                    Choice::Cast(pe.card)
                };
                if self.castable(p, def, pe.card, sorcery_timing, &sources, &changers)
                    && !pe.adventure
                    && pe.allows_face(None)
                    && !options.contains(&cast)
                {
                    options.push(cast);
                }
                // CR 118.9: for an alternative cost a permanent gives it
                // ("Once each turn, you may pay {0} rather than pay the
                // mana cost for a spell you cast from exile.").
                if self.pool.alt_grants
                    && !changers.is_empty()
                    && !pe.adventure
                    && o.zone == Zone::Exile
                {
                    self.granted_alt_options(
                        p,
                        def,
                        pe.card,
                        sorcery_timing,
                        &sources,
                        &changers,
                        |prototyped| pe.allows_face(prototyped.then_some(0)),
                        &mut options,
                    );
                }
                // CR 118.9a: the card's own alternative costs. A permission
                // to play it that waives no cost leaves the player these
                // (Mizzium Mortars overloaded, exiled by Chandra,
                // Pyromaster; Mulldrifter evoked, by Ragavan; a graveyard
                // Fleshgorger prototyped, by Emry's ruling).
                // A prototyped spell is allowed apart from the card cast
                // normally (`permitted_faces`).
                // So is a bestowed one, an Aura spell (CR 702.103b).
                if def.other_casts && !pe.adventure {
                    self.own_ways_where(
                        p,
                        pe.card,
                        sorcery_timing,
                        &sources,
                        &changers,
                        &mut options,
                        |way| pe.allows_face(way.map(|_| 0)),
                    );
                }
            }
        }
        // CR 607.2a, 601.3: cards exiled with a permanent whose ability
        // lets its controller play them ("You may cast spells from among
        // cards exiled with this creature").
        if !self.linked_exiles.is_empty() || self.counter_play_sources > 0 {
            for perm in self.exiled_permissions(p) {
                let card = perm.card;
                if perm.land && sorcery_timing && self.may_play_another_land(p) {
                    self.land_plays_of(card, &mut options);
                }
                if perm.faces.is_empty() && perm.other.is_none() && !perm.face_down {
                    continue;
                }
                let main = self.objects[card].def;
                let timing = sorcery_timing || perm.flash;
                // "... by removing three counters from among creatures
                // you control" (CR 601.2b): payable only with them.
                let more = self.linked_permission(p, card);
                let counters_ok = more.remove == 0
                    || self
                        .counters_among(
                            p,
                            &crate::card::ObjFilter::creatures().who(crate::card::Who::You),
                            CounterKind::Any,
                            u32::from(more.remove),
                            card,
                        )
                        .is_some();
                if !counters_ok {
                    continue;
                }
                // CR 702.37c: face down for {3}, an alternative cost of its
                // own (CR 118.9a).
                if perm.face_down
                    && more.alternative() == AltCast::None
                    && !options.contains(&Choice::CastFaceDown(card))
                {
                    self.face_down_option(p, card, timing, &sources, &mut options);
                }
                // CR 709.3, 712.11b, 715.3, 720.3a: as the card itself, or
                // as another face that is a spell of its own.
                for &face in &perm.faces {
                    let choice = if face == main {
                        Choice::Cast(card)
                    } else {
                        let faces = &self.pool.get(main).faces;
                        let i = faces.iter().position(|f| *f == face).unwrap_or(0);
                        Choice::CastFace {
                            card,
                            face: u8::try_from(i).unwrap_or(0),
                        }
                    };
                    if options.contains(&choice) {
                        continue;
                    }
                    let d = self.pool.get(face);
                    // "... without paying its mana cost"; "If you cast a
                    // spell this way, pay life equal to its mana value
                    // rather than pay its mana cost." (CR 118.9, 119.4:
                    // with that much life).
                    let alt = more.alternative();
                    let ok = if alt != AltCast::None {
                        self.timing_ok(p, d, card, timing)
                            && self.exile_castable_as(p, card, alt, face)
                    } else if face == main {
                        self.castable(p, d, card, timing, &sources, &changers)
                    } else {
                        self.as_face(card, face, || {
                            self.castable(p, d, card, timing, &sources, &changers)
                        })
                    };
                    if ok {
                        options.push(choice);
                    }
                }
                if free_casts && more.alternative() == AltCast::None {
                    let faces = &self.pool.get(main).faces;
                    self.free_elsewhere_options(
                        p,
                        card,
                        timing,
                        |face| {
                            perm.faces.contains(
                                &face.map_or(main, |i| faces.get(i).copied().unwrap_or(main)),
                            )
                        },
                        &mut options,
                    );
                }
                // CR 118.9a, 601.3e: for an alternative cost of its own.
                if more.alternative() == AltCast::None {
                    self.own_ways_where(
                        p,
                        card,
                        timing,
                        &sources,
                        &changers,
                        &mut options,
                        |way| match way {
                            Some(_) => perm.other == way,
                            None => perm.faces.contains(&main),
                        },
                    );
                }
            }
        }
        // CR 305.1: "You may play lands from your graveyard."
        if self.player_static_sources > 0
            && sorcery_timing
            && self.may_play_another_land(p)
            && self.lands_from_graveyard(p)
        {
            for id in &ps.graveyard {
                self.land_plays_of(*id, &mut options);
            }
        }
        // "You may play this card from your graveyard." on a land card
        // (Kethis, the Hidden Hand): a land play, with its usual timing.
        if !self.granted_graveyard_play.is_empty()
            && sorcery_timing
            && self.may_play_another_land(p)
        {
            for id in &self.granted_graveyard_play {
                if self
                    .objects
                    .get(*id)
                    .is_some_and(|o| o.zone == Zone::Graveyard && o.owner == p)
                {
                    self.land_plays_of(*id, &mut options);
                }
            }
        }
        // CR 702.170a: "You may plot nonland cards from the top of your
        // library." (Fblthp), as a sorcery.
        if self.player_static_sources > 0
            && sorcery_timing
            && let Some(&top) = ps.library.last()
            && let Some(cost) = self.top_plot_cost(p, top)
            && self.payable_for(
                p,
                &sources,
                &self.special_cost(p, cost.requirements(0)),
                Spend::Special(crate::card::SpendWays::default()),
            )
        {
            options.push(Choice::Plot(top));
        }
        // CR 601.3, 305.1: the top card of the library, by a permanent's
        // permission ("You may cast creature spells from the top of your
        // library").
        let mut tops = 0;
        while let Some(top) = self.top_to_play(p, tops) {
            tops += 1;
            if let Some(back) = self.land_back(top)
                && sorcery_timing
                && self.may_play_another_land(p)
                && !self.top_permissions_as(p, top, Some(back)).is_empty()
            {
                options.push(Choice::CastFace { card: top, face: 0 });
            }
            let perms = self.top_permissions(p, top);
            if !perms.is_empty() {
                let def = self.pool.get(self.objects[top].def);
                if def.is_land() {
                    if self.land_timing(p, def, top, sorcery_timing)
                        && self.may_play_another_land(p)
                    {
                        options.push(Choice::PlayLand(top));
                    }
                } else if self.top_castable(
                    p,
                    top,
                    &perms,
                    None,
                    sorcery_timing,
                    &sources,
                    &changers,
                ) {
                    options.push(Choice::Cast(top));
                }
                // CR 601.3: beside a permission for its mana cost, one
                // paying life (Bolas's Citadel) is its own choice.
                if !def.is_land()
                    && perms.iter().any(|t| t.life)
                    && perms.iter().any(|t| !t.life)
                    && self.top_life_castable(
                        p,
                        top,
                        &perms,
                        None,
                        sorcery_timing,
                        &sources,
                        &changers,
                    )
                {
                    options.push(Choice::CastAlt(top));
                }
            }
            // CR 118.9a: its own alternative costs.
            if self.pool.get(self.objects[top].def).other_casts {
                self.top_way_options(p, top, sorcery_timing, &sources, &changers, &mut options);
            }
            // CR 702.37c, 708.4: a card with morph or disguise, face down,
            // when a permission covers the 2/2 creature spell with no
            // name or color it would be (Assemble the Players's ruling).
            let def = self.pool.get(self.objects[top].def);
            if def.morph.is_some() {
                let perms = self.top_permissions_as(p, top, Some(self.pool.face_down(false)));
                if perms.iter().any(|t| !t.life) {
                    let flash = perms.iter().any(|t| !t.life && t.flash);
                    self.face_down_option(p, top, sorcery_timing || flash, &sources, &mut options);
                }
            }
            // CR 715.3, 709.3, 712.11b: its Adventure, Omen, or other half,
            // or a modal double-faced card's back, when a permission covers
            // the spell that face would be.
            let def = self.pool.get(self.objects[top].def);
            if !def.faces.is_empty()
                && matches!(
                    def.layout,
                    Layout::Adventure | Layout::Omen | Layout::Split | Layout::ModalDfc
                )
            {
                for (i, f) in def.faces.iter().enumerate() {
                    // A land back is played, not cast (above).
                    if self.pool.get(*f).is_land() {
                        continue;
                    }
                    // CR 702.127a, 702.102a: an aftermath half only from a
                    // graveyard, fused halves only from a hand.
                    if self.pool.get(*f).keywords.contains(Keyword::Aftermath)
                        || (def.layout == Layout::Split && i >= 2)
                    {
                        continue;
                    }
                    let perms = self.top_permissions_as(p, top, Some(*f));
                    if !perms.is_empty()
                        && self.as_face(top, *f, || {
                            self.top_castable(
                                p,
                                top,
                                &perms,
                                Some(*f),
                                sorcery_timing,
                                &sources,
                                &changers,
                            )
                        })
                    {
                        options.push(Choice::CastFace {
                            card: top,
                            face: u8::try_from(i).unwrap_or(0),
                        });
                    }
                    // Beside that, by the permission paying life (CR 601.3),
                    // as for the card itself above.
                    if perms.iter().any(|t| t.life)
                        && perms.iter().any(|t| !t.life)
                        && self.as_face(top, *f, || {
                            self.top_life_castable(
                                p,
                                top,
                                &perms,
                                Some(*f),
                                sorcery_timing,
                                &sources,
                                &changers,
                            )
                        })
                    {
                        options.push(Choice::CastFaceAlt {
                            card: top,
                            face: u8::try_from(i).unwrap_or(0),
                        });
                    }
                }
            }
        }
        // "Once during each of your turns, you may cast a spell from your
        // hand or the top of your library without paying its mana cost."
        // (One with the Multiverse), with the usual timing.
        if free_casts && let Some(&top) = ps.library.last() {
            let def = self.pool.get(self.objects[top].def);
            if !def.faces.is_empty() {
                self.free_face_options(p, top, sorcery_timing, &mut options);
            }
            if !def.is_land()
                && def.layout != Layout::Split
                && self.timing_ok(p, def, top, sorcery_timing)
            {
                self.free_cast_options(p, top, &mut options);
            }
        }
        // CR 702.34a: a card given flashback ("The flashback cost is
        // equal to its mana cost"), with its usual timing.
        for id in &self.granted_flashback {
            let Some(o) = self.objects.get(*id) else {
                continue;
            };
            if o.zone != Zone::Graveyard || o.owner != p || options.contains(&Choice::Cast(*id)) {
                continue;
            }
            let def = self.pool.get(o.def);
            let castable_as = |d: &crate::card::CardDef| {
                if self.granted_flashback_free.contains(id) {
                    // "flashback {0}": without paying its mana cost.
                    self.free_flashback_castable(p, d, *id, sorcery_timing, &sources, &changers)
                } else {
                    self.castable(p, d, *id, sorcery_timing, &sources, &changers)
                }
            };
            if def.flashback.is_none() && def.layout == Layout::Split && def.faces.len() >= 2 {
                // CR 709.3: a split card is cast as one half, never as
                // the whole card.
                for (i, f) in def.faces.iter().take(2).enumerate() {
                    if self.as_face(*id, *f, || castable_as(self.pool.get(*f))) {
                        options.push(Choice::CastFace {
                            card: *id,
                            face: u8::try_from(i).unwrap_or(0),
                        });
                    }
                }
            } else if castable_as(def) {
                // A card with flashback of its own may be cast for either
                // cost (Snapcaster Mage's ruling): its own is listed below.
                let way = if def.flashback.is_none() {
                    Choice::Cast(*id)
                } else {
                    Choice::CastFlashback(*id)
                };
                if !options.contains(&way) {
                    options.push(way);
                }
            }
        }
        // "Creature cards in your graveyard gain \"You may cast this card
        // from your graveyard\" until end of turn.": for its costs, with its
        // usual timing (CR 601.3).
        for id in &self.granted_graveyard_cast {
            let Some(o) = self.objects.get(*id) else {
                continue;
            };
            let def = self.pool.get(o.def);
            if o.zone != Zone::Graveyard || o.owner != p {
                continue;
            }
            self.graveyard_face_down_option(p, *id, def, sorcery_timing, &sources, &mut options);
            if def.is_land() {
                continue;
            }
            // CR 715.3, 709.3, 712.11: the permission is to cast the card,
            // so also as its Adventure, a half, or its back face: only that
            // face's characteristics say whether it can be cast (715.3a).
            if matches!(def.layout, Layout::Adventure | Layout::Omen | Layout::Split) {
                for (i, f) in def.faces.iter().enumerate() {
                    let face = self.pool.get(*f);
                    let way = Choice::CastFace {
                        card: *id,
                        face: u8::try_from(i).unwrap_or(0),
                    };
                    // An aftermath half has its own way (CR 702.127a);
                    // fused halves only from a hand (CR 702.102a).
                    if face.keywords.contains(Keyword::Aftermath)
                        || (def.layout == Layout::Split && i >= 2)
                        || options.contains(&way)
                    {
                        continue;
                    }
                    if self.as_face(*id, *f, || {
                        self.castable(p, face, *id, sorcery_timing, &sources, &changers)
                    }) {
                        options.push(way);
                    }
                }
            }
            if def.layout == Layout::ModalDfc
                && let Some(&back) = def.faces.first()
                && !self.pool.get(back).is_land()
                && !options.contains(&Choice::CastFace { card: *id, face: 0 })
            {
                self.back_face_option(
                    p,
                    *id,
                    back,
                    sorcery_timing,
                    &sources,
                    &changers,
                    &mut options,
                );
            }
            if def.layout != Layout::Split
                && !options.contains(&Choice::Cast(*id))
                && self.castable(p, def, *id, sorcery_timing, &sources, &changers)
            {
                options.push(Choice::Cast(*id));
            }
            if free_casts {
                self.free_elsewhere_options(p, *id, sorcery_timing, |_| true, &mut options);
            }
            // CR 118.9a: for an alternative cost too, a permanent's or its
            // own ("You may also pay alternative costs", Kethis's ruling).
            if self.pool.alt_grants && !changers.is_empty() {
                self.granted_alt_options(
                    p,
                    def,
                    *id,
                    sorcery_timing,
                    &sources,
                    &changers,
                    |_| true,
                    &mut options,
                );
            }
            self.own_way_options(
                p,
                *id,
                false,
                sorcery_timing,
                &sources,
                &changers,
                &mut options,
            );
        }
        // CR 702.180a: a card given harmonize, its harmonize cost its mana
        // cost.
        for id in &self.granted_harmonize {
            let Some(o) = self.objects.get(*id) else {
                continue;
            };
            if o.zone == Zone::Graveyard && o.owner == p {
                self.harmonize_options(
                    p,
                    *id,
                    true,
                    sorcery_timing,
                    &sources,
                    &changers,
                    &mut options,
                );
            }
        }
        // CR 702.128a: a card given embalm, its embalm cost its mana cost,
        // activated from the graveyard as a sorcery.
        if !self.granted_embalm.is_empty() {
            let a = self.pool.embalm_grant();
            if let AbilityDef::Activated(ab) = self.pool.ability(a) {
                for id in &self.granted_embalm {
                    if self
                        .objects
                        .get(*id)
                        .is_some_and(|o| o.zone == Zone::Graveyard && o.owner == p)
                    {
                        self.graveyard_ability_options(
                            p,
                            *id,
                            a,
                            ab,
                            sorcery_timing,
                            &sources,
                            &mut options,
                        );
                    }
                }
            }
        }
        // CR 113.6b: ways to cast and abilities a permanent gives cards in a
        // hand or graveyard ("Each instant and sorcery card in your
        // graveyard has flashback.").
        if self.card_grants_live() {
            self.card_grant_options(p, sorcery_timing, &sources, &changers, &mut options);
        }
        // "You may play a card you own from outside the game this turn."
        // (Wish; CR 400.11a).
        if !self.outside_plays.is_empty()
            && self.outside_plays.contains(&p)
            && !ps.outside.is_empty()
        {
            self.outside_options(p, sorcery_timing, &sources, &changers, &mut options);
        }
        // CR 702.34a: instants and sorceries with flashback may be cast
        // from the graveyard for their flashback cost.
        if ps.flashback_in_graveyard > 0 {
            for id in &ps.graveyard {
                let def = self.pool.get(self.objects[*id].def);
                // CR 702.84a and friends: abilities activated from the
                // graveyard (unearth).
                if def.graveyard_active() {
                    for a in &def.ability_ids {
                        if let AbilityDef::Activated(ab) = self.pool.ability(*a) {
                            self.graveyard_ability_options(
                                p,
                                *id,
                                *a,
                                ab,
                                sorcery_timing,
                                &sources,
                                &mut options,
                            );
                        }
                    }
                }
                // CR 702.146a: cast transformed for the disturb cost.
                if def.disturb.is_some()
                    && self.disturb_castable(p, def, *id, sorcery_timing, &sources, &changers)
                {
                    options.push(Choice::CastDisturb(*id));
                }
                // CR 702.180a: cast for the harmonize cost, tapping up to
                // one untapped creature.
                if def.harmonize.is_some() {
                    self.harmonize_options(
                        p,
                        *id,
                        false,
                        sorcery_timing,
                        &sources,
                        &changers,
                        &mut options,
                    );
                }
                // "You may cast this card from your graveyard using its
                // warp ability." (CR 702.185a, 601.3).
                if def.warp_graveyard
                    && def.warp.is_some()
                    && self.warp_castable(p, def, *id, sorcery_timing, &sources, &changers)
                {
                    options.push(Choice::CastWarp(*id));
                }
                // "You may cast this card from your graveyard using its
                // mutate ability." (CR 702.140a, 601.3).
                if def.mutate_graveyard
                    && let Some(face) = def.mutate_face
                    && self.mutate_castable(p, def, face, *id, sorcery_timing, &sources, &changers)
                {
                    options.push(Choice::CastMutate(*id));
                }
                // "You may cast this card from your graveyard using its
                // bestow ability." (Detective's Phoenix; CR 702.103a,
                // 601.3).
                if def.bestow_graveyard
                    && let Some(face) = def.bestow_face
                    && self.bestow_castable(p, def, face, *id, sorcery_timing, &sources, &changers)
                {
                    options.push(Choice::CastBestow(*id));
                }
                // "You may cast this card from your graveyard using its
                // blitz ability." (CR 702.152a, 601.3).
                if def.blitz_graveyard
                    && def.blitz
                    && self.alt_castable(p, def, *id, sorcery_timing, &sources, &changers)
                {
                    options.push(Choice::CastAlt(*id));
                }
                // CR 702.127a: a split card's aftermath half, for its mana
                // cost (`Choice::Cast` of the card in the graveyard).
                if def.keywords.contains(Keyword::Aftermath) {
                    if let Some(face) = self.aftermath_face(*id)
                        && self.as_face(*id, face, || {
                            self.castable(
                                p,
                                self.pool.get(face),
                                *id,
                                sorcery_timing,
                                &sources,
                                &changers,
                            )
                        })
                    {
                        options.push(Choice::Cast(*id));
                    }
                    continue;
                }
                // CR 118.9d, 702.81a, 702.133a: the permission printed on it
                // (retrace, jump-start, "You may cast this card from your
                // graveyard") covers a cast for an alternative cost, the
                // discard still paid.
                if (def.retrace || def.jump_start)
                    && (def.other_casts
                        || free_casts
                        || (self.pool.alt_grants && !changers.is_empty()))
                {
                    self.graveyard_alt_options(
                        p,
                        *id,
                        def,
                        sorcery_timing,
                        &sources,
                        &changers,
                        &mut options,
                    );
                }
                if def.flashback.is_none() {
                    // A land's mayhem: "You may play this card from your
                    // graveyard if you discarded it this turn. Timing rules
                    // still apply." (CR 305.1).
                    if def.mayhem.is_some() && def.is_land() {
                        if self.land_timing(p, def, *id, sorcery_timing)
                            && self.mayhem_discarded.contains(id)
                            && self.may_play_another_land(p)
                            && !options.contains(&Choice::PlayLand(*id))
                        {
                            options.push(Choice::PlayLand(*id));
                        }
                        continue;
                    }
                    if (def.escape.is_some() && self.escape_castable(p, *id, sorcery_timing))
                        || (def.mayhem.is_some() && self.mayhem_castable(p, *id, sorcery_timing))
                    {
                        options.push(Choice::Cast(*id));
                    }
                    continue;
                }
                let Some(fb) = &def.flashback else {
                    continue;
                };
                // "You may cast this card from your graveyard as long as
                // you control a Zombie."
                if let Some(c) = def.graveyard_cast.as_ref().and_then(|g| g.condition)
                    && !self.condition_now(self.pool.condition(c), p, *id)
                {
                    continue;
                }
                if !self.timing_ok(p, def, *id, sorcery_timing) {
                    continue;
                }
                // The flashback cost, the card's additional costs, and its
                // cost changes, as payment charges them (`cost_of`).
                let b = CostBasis {
                    flashback: true,
                    ..self.offer_basis(p, *id, def, AltCast::None)
                };
                if !self.basis_payable(&b, &sources, &changers) {
                    continue;
                }
                if fb.life > 0
                    && self.payable_cost_life(p) < i32::try_from(fb.life).unwrap_or(i32::MAX)
                {
                    continue;
                }
                // Jump-start, retrace: a card to discard (CR 702.133a,
                // 702.81a).
                if fb.discard > 0
                    && self
                        .discard_candidates(p, fb.discard_filter.as_ref(), *id)
                        .len()
                        < fb.discard as usize
                {
                    continue;
                }
                // "Flashback—Sacrifice a Mountain.", "Flashback—Tap three
                // untapped white creatures you control."
                // "Flashback—{1}{R}, Behold three Elementals.": its other
                // parts too (CR 601.2h, 702.34a).
                if !(if fb.sacrifice.is_some() && fb.taps_chosen() {
                    let req = self.cost_of(&b, &changers);
                    self.cost_option_payable(p, fb, *id, &sources, req, 0)
                } else {
                    self.additional_payable(p, fb, *id)
                }) {
                    continue;
                }
                if self.way_targets_available(&b) {
                    options.push(Choice::Cast(*id));
                }
            }
        }
        self.activation_options(p, sorcery_timing, &sources, &mut options);
        // What a "can't" rule forbids (CR 101.2), last: each is one test
        // of a choice, the same for every way of listing it.
        self.retain_permitted(p, &mut options);
        if self.pays_by_hand(p) {
            self.tap_for_mana_options(p, &mut options);
        }
        options.push(Choice::Pass);
        options
    }

    /// `eval_num` for a static ability of `source`'s, outside any
    /// resolution (an "as this is turned face up" amount).
    pub(crate) fn eval_num_of(
        &self,
        n: crate::card::Num,
        source: ObjId,
        controller: PlayerId,
    ) -> u32 {
        self.eval_num_triggered(n, source, controller, None)
    }

    /// `eval_num_of` for a triggered ability about `trigger_obj` ("choose
    /// up to X, where X is the number of times you chose a mode for that
    /// spell", judged as the ability goes on the stack).
    pub(crate) fn eval_num_triggered(
        &self,
        n: crate::card::Num,
        source: ObjId,
        controller: PlayerId,
        trigger_obj: Option<ObjId>,
    ) -> u32 {
        let ctx = EffectCtx {
            trigger_obj,
            ..EffectCtx::new(source, controller)
        };
        self.eval_num(n, &ctx)
    }

    /// The count of a target's bound in an ability of `source`'s, or in one
    /// it was granted (`bound_def`), with the triggering event's object and
    /// amount ("target creature card with mana value X or less, where X is
    /// the amount of damage this creature dealt to that player", Venerable
    /// Warsinger).
    pub(crate) fn eval_bound(
        &self,
        b: crate::card::StatBound,
        source: ObjId,
        controller: PlayerId,
        trigger_obj: Option<ObjId>,
        trigger_amount: u32,
    ) -> i64 {
        let ctx = EffectCtx {
            trigger_obj,
            trigger_amount,
            // "the amassed Army's power": the object a reflexive ability
            // carries is what the resolution created or amassed.
            created: trigger_obj,
            counts: if b.granted {
                self.bound_def(b, source)
            } else {
                None
            },
            ..EffectCtx::new(source, controller)
        };
        self.eval_threshold(b.n, &ctx)
    }

    /// `n` to compare something with ("power less than or equal to the
    /// sacrificed creature's power"): one object's power or toughness below
    /// zero counts as it is (CR 107.1b).
    pub(super) fn eval_threshold(&self, n: crate::card::Num, ctx: &EffectCtx) -> i64 {
        use crate::card::CountExpr;
        let expr = match n {
            crate::card::Num::Count(i) => ctx
                .counts
                .or_else(|| {
                    self.objects
                        .get(ctx.source)
                        .or_else(|| self.lki.get(&ctx.source).map(|l| &l.object))
                        .map(|o| o.def)
                })
                .and_then(|d| self.pool.get(d).counts.get(usize::from(i))),
            _ => None,
        };
        match expr {
            Some(
                e @ (CountExpr::SourcePower
                | CountExpr::SourceToughness
                | CountExpr::TargetStat { .. }
                | CountExpr::TriggerStat(_)
                | CountExpr::CreatedStat(_)
                | CountExpr::CardStat(_)
                | CountExpr::AttachedStat(_)
                | CountExpr::MovedStat {
                    greatest: false,
                    total: false,
                    ..
                }),
            ) => self.signed_count(e, ctx),
            _ => i64::from(self.eval_num(n, ctx)),
        }
    }

    /// A count for `source`'s controller outside any resolution (a
    /// condition such as "if there are five colors among permanents you
    /// control").
    pub(crate) fn eval_count_of(
        &self,
        c: &crate::card::CountExpr,
        source: ObjId,
        controller: PlayerId,
    ) -> u32 {
        let ctx = EffectCtx::new(source, controller);
        self.eval_count(c, &ctx)
    }

    /// A variable amount's value as an effect happens: X from the spell, or
    /// one of the source card's counts (CR 107.3 for X; "the number of
    /// ..." judged from the effect's controller).
    pub(super) fn eval_num(&self, n: crate::card::Num, ctx: &EffectCtx) -> u32 {
        use crate::card::Num;
        let i = match n {
            Num::Count(i) => i as usize,
            Num::ThatMuch => return ctx.trigger_amount,
            Num::ThatMuchTimes(n) => return ctx.trigger_amount.saturating_mul(n),
            other => return other.eval(ctx.x),
        };
        let def = ctx.counts.or_else(|| {
            self.objects
                .get(ctx.source)
                .map(|o| o.def)
                .or_else(|| self.lki.get(&ctx.source).map(|l| l.object.def))
        });
        let pool = std::sync::Arc::clone(&self.pool);
        let Some(expr) = def
            .and_then(|d| pool.get(d).counts.get(i))
            .or_else(|| self.granted_count(ctx, i))
        else {
            return 0;
        };
        self.eval_count(expr, ctx)
    }

    /// Whether `a` and `b` are the same amount in words, for one X named
    /// twice in a sentence: the same count, perhaps listed twice on the
    /// card.
    pub(super) fn same_num(
        &self,
        a: crate::card::Num,
        b: crate::card::Num,
        ctx: &EffectCtx,
    ) -> bool {
        let (crate::card::Num::Count(i), crate::card::Num::Count(j)) = (a, b) else {
            return a == b;
        };
        i == j
            || ctx
                .counts
                .or_else(|| {
                    self.objects
                        .get(ctx.source)
                        .map(|o| o.def)
                        .or_else(|| self.lki.get(&ctx.source).map(|l| l.object.def))
                })
                .is_some_and(|d| {
                    let counts = &self.pool.get(d).counts;
                    let first = counts.get(usize::from(i));
                    first.is_some() && first == counts.get(usize::from(j))
                })
    }

    /// Whether `n` is "your devotion to that color" (`DevotionChosen`).
    pub(super) fn is_devotion_chosen(&self, n: crate::card::Num, ctx: &EffectCtx) -> bool {
        let crate::card::Num::Count(i) = n else {
            return false;
        };
        let def = ctx
            .counts
            .or_else(|| self.objects.get(ctx.source).map(|o| o.def));
        def.and_then(|d| self.pool.get(d).counts.get(i as usize))
            .is_some_and(|c| matches!(c, crate::card::CountExpr::DevotionChosen))
    }

    /// `you`'s devotion to `colors` (CR 700.5): the mana symbols of those
    /// colors in the mana costs of permanents they control (a face-down
    /// one has none, CR 708.2).
    pub(super) fn devotion(&self, you: PlayerId, colors: crate::mana::ColorSet) -> u32 {
        self.permanents_of(you)
            .filter(|id| self.characteristics(*id).is_some())
            .map(|id| self.mana_cost_of(&self.objects[id]).devotion(colors))
            .sum::<u32>()
            + self.devotion_bonus(you, |id| self.objects[id].controller)
    }

    /// A count the source's own definition doesn't have, outside a
    /// resolution that names its definition: one of an ability another
    /// card granted it, judged as its targets are chosen (a bound on the
    /// target itself: `bound_def`).
    fn granted_count(&self, ctx: &EffectCtx, i: usize) -> Option<&crate::card::CountExpr> {
        if ctx.counts.is_some() {
            return None;
        }
        let o = self.objects.get(ctx.source)?;
        if o.zone != Zone::Battlefield {
            return None;
        }
        let c = self.characteristics(ctx.source)?;
        c.abilities.iter().find_map(|a| {
            self.pool
                .counts_owner(*a)
                .filter(|d| *d != o.def)
                .and_then(|d| self.pool.get(d).counts.get(i))
        })
    }

    /// A count's value as an effect happens, judged from its controller.
    #[allow(clippy::too_many_lines)] // one arm per count
    /// The `i`th count of `spell`'s definition, a `CountExpr::AsCast`,
    /// judged now as `player` casts it.
    pub(super) fn cast_count_now(&self, spell: ObjId, player: PlayerId, i: u8) -> u32 {
        let def = self.pool.get(self.objects[spell].def);
        let Some(crate::card::CountExpr::AsCast(inner)) = def.counts.get(usize::from(i)) else {
            return 0;
        };
        let ctx = EffectCtx::new(spell, player);
        self.eval_count(inner, &ctx)
    }

    #[allow(clippy::too_many_lines)] // one arm per count
    fn eval_count(&self, expr: &crate::card::CountExpr, ctx: &EffectCtx) -> u32 {
        use crate::card::CountExpr;
        let you = ctx.controller;
        let n = match expr {
            // Judged as the spell was cast and kept as its X.
            CountExpr::AsCast(_) => return self.x_of(ctx.source),
            CountExpr::Times(k, inner) => return k.saturating_mul(self.eval_count(inner, ctx)),
            // "for each of those cards that are still exiled".
            CountExpr::ThoseStillExiled => {
                let Some(group) = (ctx.trigger_amount as usize)
                    .checked_sub(1)
                    .and_then(|i| self.remembered_exiles.get(i))
                else {
                    return 0;
                };
                return u32::try_from(
                    group
                        .iter()
                        .filter(|id| {
                            self.objects
                                .get(**id)
                                .is_some_and(|o| o.zone == Zone::Exile)
                        })
                        .count(),
                )
                .unwrap_or(u32::MAX);
            }
            CountExpr::ExiledWith(f) => self
                .exiled_by(ctx.source, ctx.lent)
                .filter(|id| self.card_matches(*id, f.as_ref(), you))
                .count(),
            CountExpr::NotedNumber => return self.noted_number(ctx.source),
            CountExpr::ExiledStat(_) | CountExpr::ExiledColors => {
                return self.exiled_with_count(ctx.source, expr);
            }
            // Only a grant's source (`Modification::AddActivatedOf`); and
            // one judged per recipient (`Effect::AddCounters`).
            CountExpr::LastChosen | CountExpr::PowerOverBase => return 0,
            CountExpr::CardsInExile {
                filter,
                graveyard,
                mana_value,
            } => {
                // "or are named Slime Against Humanity": the name filled
                // in from the source.
                let f = filter.as_ref().map(|f| self.chosen_filter_chain(f, ctx));
                if *mana_value {
                    return self.owned_in_exile_mana_value(
                        you,
                        f.as_ref(),
                        *graveyard,
                        Some(ctx.source),
                    );
                }
                self.owned_in_exile(you, f.as_ref(), *graveyard, Some(ctx.source))
            }
            CountExpr::Divided { by, up, inner } => {
                return CountExpr::divide(self.eval_count(inner, ctx), *by, *up);
            }
            // "for each creature that crewed it this turn" (Luxurious
            // Locomotive): those gone from the battlefield count too.
            CountExpr::Permanents(f)
                if matches!(
                    f.combat_with,
                    Some(crate::card::CombatWith::Crewed | crate::card::CombatWith::Saddled)
                ) =>
            {
                // "if an Assassin crewed it this turn" (Adrestia): the
                // filter's other qualities judge each crew member as it
                // was when tapped for the cost (Adrestia's rulings).
                let mut g = crate::card::ObjFilter::clone(f);
                g.combat_with = None;
                let any = g == crate::card::ObjFilter::default();
                let fits = |w: &&crate::state::Crewing| {
                    w.vehicle == ctx.source
                        && (any
                            || g.matches(
                                w.crew,
                                w.controller,
                                &w.was,
                                Some(ctx.source),
                                Some(ctx.controller),
                            ))
                };
                // One that crewed it twice is still one creature.
                let mut crew: SmallVec<[ObjId; 4]> = SmallVec::new();
                for w in self.crewed.iter().filter(fits) {
                    if !crew.contains(&w.crew) {
                        crew.push(w.crew);
                    }
                }
                crew.len()
            }
            CountExpr::Permanents(f) => {
                let f = &*self.chosen_filter(f, ctx);
                // "for each Curse attached to you": a player host
                // (`group_into` likewise, w28-rules-17).
                let to_you = f.attached_to == Some(crate::card::AttachedTo::Controller);
                let host = f
                    .attached_to
                    .filter(|_| !to_you)
                    .map(|a| self.attached_host(ctx, a));
                let was = f.attached_to.and_then(|a| self.attached_was(ctx, a));
                // "for each creature target player controls".
                let Some(that) = self.that_player_in(f, ctx) else {
                    return 0;
                };
                // "creatures those players control": each legal player
                // target's.
                let players: SmallVec<[PlayerId; 2]> =
                    if f.that_player == Some(crate::card::ThatPlayer::Targets) {
                        ctx.targets
                            .iter()
                            .enumerate()
                            .filter(|(i, _)| ctx.legal.get(*i).copied().unwrap_or(true))
                            .filter_map(|(_, t)| match t {
                                Target::Player(p) => Some(*p),
                                Target::Object(_) => None,
                            })
                            .collect()
                    } else {
                        SmallVec::new()
                    };
                let all_targets = f.that_player == Some(crate::card::ThatPlayer::Targets);
                // The host has left: what was attached to it then, the Auras
                // gone to the graveyard since included (CR 608.2h; Valduk's
                // ruling).
                let there: Vec<ObjId>;
                let among: &[ObjId] = match was {
                    Some(w) => {
                        there = w.iter().map(|a| a.id).collect();
                        &there
                    }
                    None => &self.battlefield,
                };
                among
                    .iter()
                    .filter(|id| {
                        // As it was attached: a bestowed Aura has since
                        // become a creature.
                        let then = was.and_then(|w| w.iter().find(|a| a.id == **id));
                        let Some(o) = self.object_or_lki(**id) else {
                            return false;
                        };
                        let controller = then.map_or(o.controller, |a| a.controller);
                        let gone = self
                            .lki
                            .get(id)
                            .filter(|_| !self.objects.contains_key(**id));
                        let side = if f.status.that_owns {
                            o.owner
                        } else {
                            controller
                        };
                        that.is_none_or(|p| side == p)
                            && (!all_targets || players.contains(&controller))
                            && (!f.status.you_own || o.owner == you)
                            && (!f.status.not_own || o.owner != you)
                            && (was.is_some()
                                || host.is_none_or(|h| h.is_some() && o.attached_to == h))
                            && (!to_you || o.attached_player() == Some(you))
                            && then
                                .map(|a| a.characteristics)
                                .or_else(|| self.characteristics_or_lki(**id))
                                .is_some_and(|c| {
                                    f.matches(**id, controller, &c, Some(ctx.source), Some(you))
                                })
                            && match gone {
                                Some(l) => self.lki_status_ok(f, **id, l),
                                None => self.status_ok(f, **id),
                            }
                            // "for each creature blocked by it" (Guardian
                            // of the Gateless, CR 509.1g).
                            && self.combat_with_ok(f.combat_with, Some(ctx.source), **id)
                            // "for each creature attacking you" (Blessed
                            // Reversal).
                            && (!f.status.player_quals()
                                || self.player_quals_ok(&f.status, **id, you))
                    })
                    .count()
            }
            CountExpr::SpentColors => self.spent_on(ctx.source).colors() as usize,
            CountExpr::Convoked => self
                .convoked
                .iter()
                .find(|(s, _)| *s == ctx.source)
                .map_or(0, |(_, c)| c.len()),
            // "the number of abilities from among flying, ... found among
            // creatures you control" (Odric, Blood-Cursed): each once.
            CountExpr::KeywordsAmong(ks, f) => {
                let f = &*self.chosen_filter(f, ctx);
                let found = self
                    .battlefield
                    .iter()
                    .filter_map(|id| {
                        let o = &self.objects[*id];
                        let c = self.characteristics(*id)?;
                        (f.matches(*id, o.controller, &c, Some(ctx.source), Some(you))
                            && self.status_ok(f, *id))
                        .then_some(c.keywords)
                    })
                    .fold(KeywordSet::NONE, KeywordSet::union);
                // Rulings: a variant counts as its ability ("hexproof from
                // blue" as hexproof).
                let found = if found.contains(Keyword::HexproofFromFilter) {
                    found.union(crate::card::KeywordSet::of([Keyword::Hexproof]))
                } else {
                    found
                };
                ks.iter().filter(|k| found.contains(*k)).count()
            }
            // "for each Aura you controlled that was attached to it"
            // (Hateful Eidolon): on the battlefield still, or as they last
            // existed.
            CountExpr::TriggerYourAuras => ctx.trigger_obj.map_or(0, |t| self.auras_on(t, you)),
            CountExpr::EnergyPaid => ctx.x as usize,
            CountExpr::TimesMutated => self.times_mutated(ctx.source) as usize,
            CountExpr::TimesKicked => self
                .objects
                .get(ctx.source)
                .map(|o| (o.cast, o.def))
                .or_else(|| {
                    self.lki
                        .get(&ctx.source)
                        .map(|l| (l.object.cast, l.object.def))
                })
                .map_or(0, |(c, d)| {
                    c.times_kicked(self.pool.get(d).kicker2.is_some()) as usize
                }),
            // Another creature entering under a replacement of the source
            // ("Other creatures you control enter with an additional +1/+1
            // counter on them for each mana from a Treasure spent to cast
            // them.", Kalain): the entering creature's spell.
            CountExpr::SpentTreasure => {
                let of = match (ctx.counts, ctx.trigger_obj) {
                    (Some(_), Some(t)) => t,
                    _ => ctx.source,
                };
                self.spent_on(of).count(crate::card::SpentKind::Treasure) as usize
            }
            CountExpr::SpentCave => usize::from(self.spent_on(ctx.source).cave),
            CountExpr::SpentSnow => usize::from(self.spent_on(ctx.source).snow),
            CountExpr::SpentPairs(c) => {
                usize::from(self.spent_on(ctx.source).colored[*c as usize] / 2)
            }
            CountExpr::SpentTotal => self
                .spent_on(ctx.source)
                .count(crate::card::SpentKind::Total) as usize,
            CountExpr::ThatSpellKicks => ctx.trigger_obj.map_or(0, |t| {
                self.objects
                    .get(t)
                    .map(|o| (o.cast, o.def))
                    .or_else(|| self.lki.get(&t).map(|l| (l.object.cast, l.object.def)))
                    // A single kicker sets only `kicked` (CR 702.33d).
                    .map_or(0, |(c, d)| {
                        c.times_kicked(self.pool.get(d).kicker2.is_some()) as usize
                    })
            }),
            CountExpr::ThatSpellSpent => ctx.trigger_obj.map_or(0, |t| {
                self.spent_on(t).count(crate::card::SpentKind::Total) as usize
            }),
            CountExpr::ThatSpellSpentColors => ctx
                .trigger_obj
                .map_or(0, |t| self.spent_on(t).colors() as usize),
            CountExpr::ThatSpellX => ctx.trigger_obj.map_or(0, |t| self.x_of(t) as usize),
            CountExpr::ModesChosen => ctx.trigger_obj.map_or(0, |t| self.modes_chosen_of(t)),
            CountExpr::TimesResolved => usize::from(self.resolution_number),
            CountExpr::ThatSpellSymbols(colors) => ctx
                .trigger_obj
                .and_then(|t| {
                    self.objects
                        .get(t)
                        .or_else(|| self.lki.get(&t).map(|l| &l.object))
                })
                .map_or(0, |o| self.mana_cost_of(o).devotion(*colors) as usize),
            CountExpr::Domain => self.basic_land_types(you),
            CountExpr::CardsInHand => self.cards_in_hand(you),
            CountExpr::CardsInLibrary => self.player(you).library.len(),
            CountExpr::OpponentMostCards => self
                .players_in_game()
                .filter(|p| *p != you)
                .map(|p| self.cards_in_hand(p))
                .max()
                .unwrap_or(0),
            CountExpr::HighestOpponentLife => {
                return self
                    .players_in_game()
                    .filter(|p| *p != you)
                    .map(|p| self.player(p).life)
                    .max()
                    .map_or(0, |l| u32::try_from(l.max(0)).unwrap_or(0));
            }
            CountExpr::MostControlled(f) => {
                let f = &*self.chosen_filter(f, ctx);
                self.players_in_game()
                    .map(|p| {
                        self.battlefield
                            .iter()
                            .filter(|id| {
                                let o = &self.objects[**id];
                                o.controller == p
                                    && self.characteristics(**id).is_some_and(|c| {
                                        f.matches(**id, p, &c, Some(ctx.source), Some(you))
                                    })
                                    && self.status_ok(f, **id)
                            })
                            .count()
                    })
                    .max()
                    .unwrap_or(0)
            }
            // "the greatest number of cards a player discarded this way"
            // (Whispering Madness): each player's own, the most of any.
            // "the amassed Army's power": what the resolution amassed onto;
            // a reflexive ability carries it as its object (CR 603.12).
            CountExpr::CreatedStat(stat) => {
                return ctx
                    .created
                    .or(ctx.trigger_obj)
                    .map_or(0, |id| self.stat_value(id, *stat));
            }
            CountExpr::MostThisWay(verb) => {
                return self.this_way.as_ref().map_or(0, |log| {
                    self.players_in_game()
                        .map(|p| {
                            log.moved
                                .iter()
                                .filter(|m| m.is(*verb) && m.owner == p)
                                .count()
                        })
                        .max()
                        .map_or(0, |n| u32::try_from(n).unwrap_or(u32::MAX))
                });
            }
            CountExpr::AttachedToEnchantedPlayer(f) => {
                let Some(p) = self.attached_player_of(ctx.source) else {
                    return 0;
                };
                let f = &*self.chosen_filter(f, ctx);
                self.battlefield
                    .iter()
                    .filter(|id| {
                        let o = &self.objects[**id];
                        o.attached_player() == Some(p)
                            && self.characteristics(**id).is_some_and(|c| {
                                f.matches(**id, o.controller, &c, Some(ctx.source), Some(you))
                            })
                    })
                    .count()
            }
            CountExpr::GraveyardSymbols(colors) => self
                .player(you)
                .graveyard
                .iter()
                .map(|id| self.mana_cost_of(&self.objects[*id]).devotion(*colors) as usize)
                .sum(),
            // CR 608.2h: the moved object as it last existed.
            CountExpr::MovedSymbols { verb, colors } => self.this_way.as_ref().map_or(0, |log| {
                log.moved.iter().find(|m| m.is(*verb)).map_or(0, |m| {
                    self.objects
                        .get(m.old)
                        .or_else(|| self.lki.get(&m.old).map(|l| &l.object))
                        .map_or(0, |o| self.mana_cost_of(o).devotion(*colors) as usize)
                })
            }),
            CountExpr::RevealedSameManaValue => {
                // A revealed card's X is 0 (CR 202.3b).
                let mvs: Vec<u32> = ctx
                    .revealed
                    .iter()
                    .filter_map(|id| self.mana_value_or_lki(*id))
                    .collect();
                mvs.iter()
                    .filter(|v| mvs.iter().filter(|w| w == v).count() > 1)
                    .count()
            }
            CountExpr::RevealedSymbols(colors) => ctx
                .revealed
                .iter()
                .filter_map(|id| {
                    let id = if self.objects.contains_key(*id) {
                        *id
                    } else {
                        self.current_object(*id)?
                    };
                    self.objects
                        .get(id)
                        .map(|o| self.mana_cost_of(o).devotion(*colors) as usize)
                })
                .sum(),
            CountExpr::DifferentManaCosts(filter) => {
                let f = filter.as_ref().map(|f| self.chosen_filter(f, ctx));
                let f = f.as_deref();
                let mut seen: Vec<crate::mana::ManaCost> = Vec::new();
                for id in &self.player(you).graveyard {
                    let o = &self.objects[*id];
                    // "A card with no mana cost is never counted" (its
                    // ruling; CR 202.1b), one of {0} is.
                    if self.pool.get(o.def).no_mana_cost {
                        continue;
                    }
                    let c = self.zone_characteristics(*id, o);
                    if f.is_none_or(|f| {
                        f.matches(*id, o.owner, &c, None, Some(you)) && self.status_ok(f, *id)
                    }) {
                        let cost = self.mana_cost_of(o).normalized();
                        if !seen.contains(&cost) {
                            seen.push(cost);
                        }
                    }
                }
                seen.len()
            }
            // CR 102.2: your opponents are the other players still in the
            // game.
            CountExpr::Players { opponents } => self
                .players_in_game()
                .filter(|p| !*opponents || *p != you)
                .count(),
            CountExpr::RadCounters { all } => {
                return self
                    .players_in_game()
                    .filter(|p| *all || *p == you)
                    .fold(0u32, |a, p| a.saturating_add(self.player(p).rad));
            }
            CountExpr::OpponentsPoison => {
                return self
                    .players_in_game()
                    .filter(|p| *p != you)
                    .fold(0u32, |a, p| a.saturating_add(self.player(p).poison));
            }
            CountExpr::ItsColors => {
                return self
                    .characteristics(ctx.source)
                    .map_or(0, |c| u32::try_from(c.colors.iter().count()).unwrap_or(0));
            }
            CountExpr::ItsManaValue => {
                return self
                    .objects
                    .get(ctx.source)
                    .map_or(0, |o| self.mana_value(o));
            }
            CountExpr::ItsCounters(kind) => {
                return self
                    .objects
                    .get(ctx.source)
                    .map_or(0, |o| o.counters(*kind));
            }
            CountExpr::ItsAttacks => {
                return u32::try_from(self.times_attacked(ctx.source)).unwrap_or(u32::MAX);
            }
            CountExpr::MakerCounters(kind) => return self.maker_counters(ctx.source, *kind),
            CountExpr::ItsBushido => {
                return self.characteristics(ctx.source).map_or(0, |c| {
                    let counts = &self.pool.get(c.def).counts;
                    self.pool.bushido_points(c.abilities.iter().copied(), |i| {
                        counts
                            .get(usize::from(i))
                            .map_or(0, |n| self.eval_count(n, ctx))
                    })
                });
            }
            CountExpr::ItsSymbols(colors) => self
                .objects
                .get(ctx.source)
                .map_or(0, |o| self.mana_cost_of(o).devotion(*colors) as usize),
            // "it gets +1/+0 until end of turn for each other attacking
            // creature that shares a creature type with it" (Shared
            // Animosity): the triggering creature, else the source.
            CountExpr::SharesTypeWithIt(f) => {
                let it = ctx.trigger_obj.unwrap_or(ctx.source);
                // As it last existed if it has left (CR 608.2h).
                let Some(me) = self.characteristics_or_lki(it) else {
                    return 0;
                };
                let f = &*self.chosen_filter(f, ctx);
                self.battlefield
                    .iter()
                    .filter(|id| {
                        **id != it
                            && self.characteristics(**id).is_some_and(|c| {
                                c.shares_creature_type(&me)
                                    && f.matches(
                                        **id,
                                        self.objects[**id].controller,
                                        &c,
                                        Some(ctx.source),
                                        Some(you),
                                    )
                            })
                            && self.status_ok(f, **id)
                    })
                    .count()
            }
            // A resolving effect has no affected object: the triggering
            // object's, else the source's (as `SharesTypeWithIt`).
            CountExpr::NamedLikeIt(f) => {
                let it = ctx.trigger_obj.unwrap_or(ctx.source);
                let Some(me) = self.characteristics(it) else {
                    return 0;
                };
                let f = &*self.chosen_filter(f, ctx);
                self.battlefield
                    .iter()
                    .filter(|id| {
                        **id != it
                            && self.characteristics(**id).is_some_and(|c| {
                                self.pool.shares_name(c.name, me.name)
                                    && f.matches(
                                        **id,
                                        self.objects[**id].controller,
                                        &c,
                                        Some(ctx.source),
                                        Some(you),
                                    )
                            })
                            && self.status_ok(f, **id)
                    })
                    .count()
            }
            CountExpr::Plus(k, inner) => return k.saturating_add(self.eval_count(inner, ctx)),
            CountExpr::Difference(k, inner) => {
                return k.saturating_sub(self.eval_count(inner, ctx));
            }
            // "for each other Zombie that entered the battlefield under
            // your control this turn" (Geralf, the Fleshwright): the
            // filtered entered count less the triggering permanent, if it
            // was counted (another Zombie may have entered as something
            // else and triggered as it is now).
            CountExpr::Less(1, inner)
                if ctx.trigger_obj.is_some()
                    && matches!(&**inner, CountExpr::Happened(tc)
                        if tc.kind == crate::card::TurnEvent::Entered && tc.filter.is_some()) =>
            {
                let n = self.eval_count(inner, ctx);
                let (Some(t), CountExpr::Happened(tc)) = (ctx.trigger_obj, &**inner) else {
                    return n;
                };
                let f = tc.filter.as_deref().expect("a filter");
                let counted = self.entered_as.iter().any(|(controller, id, ch)| {
                    *id == t && f.matches(*id, *controller, ch, Some(ctx.source), Some(you))
                });
                return if counted { n.saturating_sub(1) } else { n };
            }
            CountExpr::Less(k, inner) => return self.eval_count(inner, ctx).saturating_sub(*k),
            // A turn count of the target player's or the triggering
            // player's events, judged as if they controlled the ability.
            CountExpr::HappenedTo { count, target } => {
                let p = match target {
                    Some(n) => match ctx.targets.get(*n) {
                        Some(Target::Player(p)) => Some(*p),
                        _ => None,
                    },
                    None => ctx.trigger_player,
                };
                return p.map_or(0, |p| self.turn_count(count, p, ctx.source));
            }
            CountExpr::HappenedToEnchanted(count) => {
                return self
                    .attached_player_of(ctx.source)
                    .map_or(0, |p| self.turn_count(count, p, ctx.source));
            }
            CountExpr::DifferentManaValues { filter, graveyard } => {
                let f = filter.as_ref().map(|f| self.chosen_filter(f, ctx));
                let f = f.as_deref();
                let mut v: SmallVec<[u32; 16]> = if *graveyard {
                    self.player(you)
                        .graveyard
                        .iter()
                        .filter_map(|id| {
                            let o = &self.objects[*id];
                            let c = self.zone_characteristics(*id, o);
                            f.is_none_or(|f| {
                                f.matches(*id, o.owner, &c, None, Some(you))
                                    && self.status_ok(f, *id)
                            })
                            .then(|| self.mana_value(o))
                        })
                        .collect()
                } else {
                    self.battlefield
                        .iter()
                        .filter_map(|id| {
                            let o = &self.objects[*id];
                            let c = self.characteristics(*id)?;
                            f.is_none_or(|f| {
                                f.matches(*id, o.controller, &c, Some(ctx.source), Some(you))
                                    && self.status_ok(f, *id)
                            })
                            .then(|| self.mana_value(o))
                        })
                        .collect()
                };
                v.sort_unstable();
                v.dedup();
                v.len()
            }
            CountExpr::DifferentManaValuesInHand => {
                let mut v: SmallVec<[u32; 16]> = self
                    .player(you)
                    .hand
                    .iter()
                    .map(|id| self.mana_value(&self.objects[*id]))
                    .collect();
                v.sort_unstable();
                v.dedup();
                v.len()
            }
            CountExpr::CardsInGraveyard(f) => {
                let f = f.as_ref().map(|f| self.chosen_filter(f, ctx));
                // "for each other creature card in your graveyard" (Risen
                // Executioner): not the source itself.
                let other = f
                    .as_deref()
                    .is_some_and(|f| f.relation == crate::card::Relation::Other);
                if other {
                    let f = f.as_deref().expect("other");
                    return self
                        .player(you)
                        .graveyard
                        .iter()
                        .filter(|id| {
                            **id != ctx.source && {
                                let o = &self.objects[**id];
                                let c = self.zone_characteristics(**id, o);
                                f.matches(**id, o.owner, &c, None, Some(you))
                                    && self.status_ok(f, **id)
                            }
                        })
                        .count()
                        .try_into()
                        .unwrap_or(u32::MAX);
                }
                self.graveyard_count(std::slice::from_ref(&you), f.as_deref(), you)
            }
            CountExpr::CardsInAllGraveyards(f) => {
                let f = f.as_ref().map(|f| self.chosen_filter(f, ctx));
                let players: SmallVec<[PlayerId; 4]> = self.players_in_game().collect();
                self.graveyard_count(&players, f.as_deref(), you)
            }
            CountExpr::TargetLoyalty(n) => {
                use crate::card::CounterKind;
                let Some(Target::Object(id)) = ctx.targets.get(*n) else {
                    return 0;
                };
                return match self.objects.get(*id) {
                    Some(o) if o.zone == Zone::Battlefield => o.counters(CounterKind::Loyalty),
                    _ => self
                        .lki
                        .get(id)
                        .map_or(0, |l| l.object.counters(CounterKind::Loyalty)),
                };
            }
            CountExpr::TargetCounters(n) => {
                let Some(Target::Object(id)) = ctx.targets.get(*n) else {
                    return 0;
                };
                let all = |o: &GameObject| o.counters.iter().map(|(_, k)| *k).sum::<u32>();
                return match self.objects.get(*id) {
                    Some(o) if o.zone == Zone::Battlefield => all(o),
                    _ => self.lki.get(id).map_or(0, |l| all(&l.object)),
                };
            }
            CountExpr::Life => return u32::try_from(self.player(you).life.max(0)).unwrap_or(0),
            CountExpr::LifeBelowStarting => {
                return u32::try_from((self.starting_life - self.player(you).life).max(0))
                    .unwrap_or(0);
            }
            CountExpr::Speed => return u32::from(self.desig.speed(you)),
            CountExpr::Votes(i) => {
                return match ctx.chosen {
                    Chosen::Votes(v) => u32::from(v.get(usize::from(*i)).copied().unwrap_or(0)),
                    _ => 0,
                };
            }
            // Parley: "For each nonland card revealed this way" (every
            // player's top card, `Effect::RevealTop`).
            CountExpr::ThisWay(crate::card::ThisWay::Revealed, f) => {
                // "with the chosen name": the resolution's choice.
                let f = f.as_ref().map(|f| self.chosen_filter(f, ctx));
                ctx.revealed
                    .iter()
                    .filter(|id| {
                        // A revealed card the resolution moved since is found
                        // as the card it became (Madcap Experiment).
                        let id = if self.objects.contains_key(**id) {
                            **id
                        } else {
                            match self.current_object(**id) {
                                Some(n) => n,
                                None => return false,
                            }
                        };
                        let Some(o) = self.objects.get(id) else {
                            return false;
                        };
                        f.as_ref().is_none_or(|f| {
                            let c = self.zone_characteristics(id, o);
                            f.matches(id, o.owner, &c, Some(ctx.source), Some(ctx.controller))
                        })
                    })
                    .count()
            }
            CountExpr::ThisWay(verb, f) => self.this_way.as_ref().map_or(0, |log| {
                // "Each player discards all the cards in their hand, then
                // draws that many cards" (Incendiary Command): while each
                // player draws, the cards that player discarded.
                // "Each player shuffles the cards from their hand into
                // their library, then draws that many cards." (Winds of
                // Change): likewise the cards that player shuffled.
                let acting = match verb {
                    crate::card::ThisWay::Discarded | crate::card::ThisWay::Shuffled
                        if log.each_draws =>
                    {
                        log.acting
                    }
                    _ => None,
                };
                // CR 712.21e: a merged permanent is one object that moved,
                // but as many cards as it had: "Draw a card for each card
                // returned to your hand this way" (Paradoxical Outcome's
                // `permanent you own`, and its ruling).
                let cards = matches!(
                    *verb,
                    crate::card::ThisWay::Returned | crate::card::ThisWay::PutInHand
                ) && f
                    .as_ref()
                    .is_some_and(|f| f.status.you_own && f.types.is_empty());
                log.moved
                    .iter()
                    .filter(|m| {
                        m.is(*verb)
                            && (!m.component()
                                || cards
                                    && self.lki.get(&m.old).is_some_and(|l| {
                                        l.object.kind == crate::state::ObjKind::Card
                                    }))
                            && acting.is_none_or(|p| m.owner == p)
                            && f.as_ref().is_none_or(|f| self.moved_matches(ctx, m, f))
                    })
                    .count()
            }),
            CountExpr::LifeLostThisWay => {
                return self.this_way.as_ref().map_or(0, |log| log.life_lost);
            }
            CountExpr::HostHand => {
                return self
                    .objects
                    .get(ctx.source)
                    .and_then(|o| o.attached_to)
                    .and_then(|h| self.objects.get(h))
                    .map_or(0, |h| {
                        u32::try_from(self.cards_in_hand(h.controller)).unwrap_or(0)
                    });
            }
            CountExpr::ChosenHand { .. } if ctx.chosen.player().is_some() => {
                return ctx
                    .chosen
                    .player()
                    .map_or(0, |p| u32::try_from(self.cards_in_hand(p)).unwrap_or(0));
            }
            CountExpr::ChosenHand { .. } => {
                let chosen = match self.objects.get(ctx.source) {
                    Some(o) => o.chosen,
                    None => self
                        .lki
                        .get(&ctx.source)
                        .map(|l| l.object.chosen)
                        .unwrap_or_default(),
                };
                return chosen
                    .player()
                    .map_or(0, |p| u32::try_from(self.cards_in_hand(p)).unwrap_or(0));
            }
            CountExpr::Their(what) => {
                let Some(p) = self.acting() else {
                    return 0;
                };
                let ps = self.player(p);
                match what {
                    crate::card::PlayerCount::Hand => self.cards_in_hand(p),
                    crate::card::PlayerCount::Library => ps.library.len(),
                    crate::card::PlayerCount::Graveyard => self.cards_in_graveyard(p),
                    crate::card::PlayerCount::Life => {
                        return u32::try_from(ps.life.max(0)).unwrap_or(0);
                    }
                    crate::card::PlayerCount::LifePaidThisWay => {
                        return self
                            .life_paid_round
                            .iter()
                            .find(|(q, _)| *q == p)
                            .map_or(0, |(_, n)| *n);
                    }
                    crate::card::PlayerCount::LifeLostThisTurn => {
                        return self.tallied(crate::card::TurnEvent::LifeLost, p);
                    }
                    crate::card::PlayerCount::Poison => return ps.poison,
                    crate::card::PlayerCount::Drawn => {
                        return self.tallied(crate::card::TurnEvent::Drew, p);
                    }
                    crate::card::PlayerCount::DrawnThisWay => {
                        self.this_way.as_ref().map_or(0, |log| {
                            log.moved
                                .iter()
                                .filter(|m| m.is(crate::card::ThisWay::Drawn) && m.owner == p)
                                .count()
                        })
                    }
                }
            }
            // "the number of nonbasic lands that player controls": the
            // player a per-player effect is acting on.
            CountExpr::TheirPermanents(f) => {
                let Some(p) = self.acting() else {
                    return 0;
                };
                let f = &*self.chosen_filter(f, ctx);
                self.battlefield
                    .iter()
                    .filter(|id| {
                        let o = &self.objects[**id];
                        o.controller == p
                            && self.characteristics(**id).is_some_and(|c| {
                                f.matches(**id, o.controller, &c, Some(ctx.source), Some(p))
                            })
                            && self.status_ok(f, **id)
                    })
                    .count()
            }
            // "the number of opponents who control an artifact".
            CountExpr::OpponentsControlling(f) => {
                let f = &*self.chosen_filter(f, ctx);
                self.players_in_game()
                    .filter(|p| *p != you)
                    .filter(|p| {
                        self.battlefield.iter().any(|id| {
                            let o = &self.objects[*id];
                            o.controller == *p
                                && self.characteristics(*id).is_some_and(|c| {
                                    f.matches(*id, o.controller, &c, Some(ctx.source), Some(*p))
                                })
                                && self.status_ok(f, *id)
                        })
                    })
                    .count()
            }
            CountExpr::UnlockedDoors => return self.unlocked_doors(you),
            CountExpr::Prime(inner) => {
                return CountExpr::prime_or_zero(self.eval_count(inner, ctx));
            }
            CountExpr::ItsCreatureTypes(max) => {
                return self
                    .characteristics(ctx.source)
                    .map_or(0, |c| crate::layers::creature_type_count(&c).min(*max));
            }
            CountExpr::LibraryTop => usize::from(!self.player(ctx.controller).library.is_empty()),
            CountExpr::PlayersDidntDiscard { n, filter } => {
                let Some(log) = self.this_way.as_ref() else {
                    return 0;
                };
                log.asked
                    .iter()
                    .filter(|p| {
                        let did = log
                            .moved
                            .iter()
                            .filter(|m| {
                                m.owner == **p
                                    && m.is(crate::card::ThisWay::Discarded)
                                    && filter
                                        .as_ref()
                                        .is_none_or(|f| self.moved_matches(ctx, m, f))
                            })
                            .count();
                        (did as u64) < u64::from(*n)
                    })
                    .count()
            }
            CountExpr::OpponentsControlledThisWay { verb, filter } => {
                let Some(log) = self.this_way.as_ref() else {
                    return 0;
                };
                let mut who: SmallVec<[PlayerId; 4]> = SmallVec::new();
                for m in &log.moved {
                    if !m.is(*verb) || !self.moved_matches(ctx, m, filter) {
                        continue;
                    }
                    if let Some(c) = self.lki.get(&m.old).map(|l| l.object.controller)
                        && c != ctx.controller
                        && !who.contains(&c)
                    {
                        who.push(c);
                    }
                }
                who.len()
            }
            CountExpr::ChosenNumber => {
                return match self.resolution_chosen(ctx) {
                    Chosen::Number(n) => u32::from(n),
                    _ => 0,
                };
            }
            CountExpr::BlockingIt { beyond } => {
                let n = u32::try_from(self.blocking_it(ctx).len()).unwrap_or(u32::MAX);
                return n.saturating_sub(*beyond);
            }
            // "that card's mana value": the card revealed this way, as it
            // last existed once it has moved (CR 608.2h).
            CountExpr::CardManaValue if ctx.milled_together().len() > 1 => {
                return ctx
                    .milled_together()
                    .iter()
                    .filter_map(|id| self.objects.get(*id))
                    .map(|o| self.mana_value(o))
                    .fold(0, u32::saturating_add);
            }
            CountExpr::CardStat(stat) if ctx.milled_together().len() > 1 => {
                return ctx
                    .milled_together()
                    .iter()
                    .map(|id| self.stat_value(*id, *stat))
                    .fold(0, u32::saturating_add);
            }
            CountExpr::CardManaValue => {
                if let Some(v) = ctx.created.and_then(|id| self.returned_mana_value(id)) {
                    return v;
                }
                let obj = ctx.created.and_then(|id| {
                    self.objects
                        .get(id)
                        .or_else(|| self.lki.get(&id).map(|l| &l.object))
                });
                return obj.map_or(0, |o| self.mana_value(o));
            }
            CountExpr::CardStat(stat) => {
                return ctx.created.map_or(0, |id| self.stat_value(id, *stat));
            }
            CountExpr::ExiledCardManaValue => {
                // "Exile another card from a graveyard. When you do, ...
                // where X is the mana value of the exiled card" (Cemetery
                // Desecrator): a choose-exile links nothing to the source,
                // but the card it moved is the resolution's (or, in the
                // reflexive ability, the ability's) object.
                if let Some(o) = ctx.created.and_then(|id| self.objects.get(id))
                    && o.zone == Zone::Exile
                {
                    return self.mana_value(o);
                }
                return self
                    .linked_exiles
                    .iter()
                    .filter(|l| l.is_of(ctx.source, ctx.lent))
                    .filter_map(|l| self.objects.get(l.card))
                    .filter(|o| o.zone == Zone::Exile)
                    .map(|o| self.mana_value(o))
                    .sum();
            }
            CountExpr::TargetsManaValue => {
                // CR 202.3e: X in a card's mana cost is 0 off the stack.
                return ctx
                    .targets
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| ctx.known_target(*i).is_some())
                    .filter_map(|(_, t)| {
                        if let Target::Object(id) = t {
                            self.objects.get(*id)
                        } else {
                            None
                        }
                    })
                    .map(|o| self.mana_value(o))
                    .sum();
            }
            CountExpr::TargetManaValue(n) => {
                let Some(Target::Object(id)) = ctx.known_target(*n) else {
                    return 0;
                };
                if let Some(v) = self.returned_mana_value(*id) {
                    return v;
                }
                let obj = self
                    .objects
                    .get(*id)
                    .or_else(|| self.lki.get(id).map(|l| &l.object));
                // CR 202.3e: on the stack, X is its chosen value.
                return obj.map_or(0, |o| {
                    let cost = &self.pool.get(o.def).mana_cost;
                    let xs = cost
                        .symbols()
                        .iter()
                        .filter(|s| matches!(s, crate::mana::ManaSymbol::X))
                        .count();
                    self.mana_value(o) + self.x_of(*id) * u32::try_from(xs).unwrap_or(0)
                });
            }
            CountExpr::GreatestPower(f) => {
                return u32::try_from(self.greatest_power(f, ctx).max(0)).unwrap_or(0);
            }
            // CR 702.82c: "for each creature it devoured", the sacrificed
            // permanents as they last existed.
            CountExpr::Devoured(f) => self
                .enter_notes
                .iter()
                .filter(|(o, note)| {
                    *o == ctx.source
                        && matches!(note, crate::state::EnterNote::Devoured(d)
                        if self.lki.get(d).is_some_and(|l| f.matches(
                            *d,
                            l.object.controller,
                            &l.characteristics,
                            Some(ctx.source),
                            Some(you),
                        )))
                })
                .count(),
            CountExpr::DifferentlyNamed(f) => {
                let f = &*self.chosen_filter(f, ctx);
                let mut names: SmallVec<[crate::card::NameId; 8]> = SmallVec::new();
                for id in &self.battlefield {
                    let o = &self.objects[*id];
                    if let Some(c) = self.characteristics(*id)
                        && f.matches(*id, o.controller, &c, Some(ctx.source), Some(you))
                        && self.status_ok(f, *id)
                    {
                        // A face-down permanent has no name (CR 708.2a).
                        if let Some(name) = self.name_key(&c)
                            && !self.pool.name_text(name).is_empty()
                            && !names.contains(&name)
                        {
                            names.push(name);
                        }
                    }
                }
                names.len()
            }
            // "if you control eight or more artifacts with the same name as
            // one another" (Mechanized Production).
            CountExpr::MostSameNamed(f) => {
                let f = &*self.chosen_filter(f, ctx);
                let mut names: SmallVec<[(crate::card::NameId, usize); 8]> = SmallVec::new();
                for id in &self.battlefield {
                    let o = &self.objects[*id];
                    if let Some(c) = self.characteristics(*id)
                        && f.matches(*id, o.controller, &c, Some(ctx.source), Some(you))
                        && self.status_ok(f, *id)
                    {
                        // Those with no name, a face-down permanent among
                        // them, share none (CR 201.2a, 708.2a).
                        let Some(name) = self
                            .name_key(&c)
                            .filter(|n| !self.pool.name_text(*n).is_empty())
                        else {
                            continue;
                        };
                        match names.iter_mut().find(|(n, _)| *n == name) {
                            Some((_, k)) => *k += 1,
                            None => names.push((name, 1)),
                        }
                    }
                }
                names.iter().map(|(_, k)| *k).max().unwrap_or(0)
            }
            CountExpr::Party(roles) => {
                // CR 700.8: the largest set of creatures you control
                // filling distinct roles. With four roles, the reachable
                // sets of filled roles fit in sixteen bits.
                let mut reachable: u16 = 1; // bit `s`: the role set `s`
                for id in self.permanents_of(you) {
                    let Some(c) = self.characteristics(id) else {
                        continue;
                    };
                    let mut mask = 0u8;
                    for (r, f) in roles.iter().enumerate() {
                        if f.matches(id, you, &c, Some(ctx.source), Some(you)) {
                            mask |= 1 << r;
                        }
                    }
                    if mask == 0 {
                        continue;
                    }
                    let mut next = reachable;
                    for s in 0..16u16 {
                        if reachable & (1 << s) != 0 {
                            for r in 0..4u16 {
                                if mask & (1 << r) != 0 && s & (1 << r) == 0 {
                                    next |= 1 << (s | (1 << r));
                                }
                            }
                        }
                    }
                    reachable = next;
                }
                return (0..16u16)
                    .filter(|s| reachable & (1 << s) != 0)
                    .map(u16::count_ones)
                    .max()
                    .unwrap_or(0);
            }
            // CR 700.5: each permanent's mana cost (a face-down one has
            // none, CR 708.2).
            CountExpr::Devotion(colors) => return self.devotion(you, *colors),
            // "your devotion to that color": the color this resolution
            // chose, else the source's.
            CountExpr::DevotionChosen => {
                let c = match ctx.chosen {
                    Chosen::Color(c) => Some(c),
                    _ => self.chosen_color_of(ctx),
                };
                return c.map_or(0, |c| {
                    self.devotion(you, crate::mana::ColorSet::default().with(c))
                });
            }
            CountExpr::UnspentMana(c) => return self.unspent_mana_of(you, *c),
            CountExpr::TargetLibrary(n) => match ctx.known_target(*n) {
                Some(Target::Player(p)) => self.player(*p).library.len(),
                _ => 0,
            },
            CountExpr::GreatestManaValueOf(f) => {
                let f = &*self.chosen_filter(f, ctx);
                return self
                    .battlefield
                    .iter()
                    .filter_map(|id| {
                        let o = &self.objects[*id];
                        let c = self.characteristics(*id)?;
                        (f.matches(*id, o.controller, &c, Some(ctx.source), Some(you))
                            && self.status_ok(f, *id))
                        .then(|| self.mana_value(o))
                    })
                    .max()
                    .unwrap_or(0);
            }
            CountExpr::GreatestManaValueInGraveyard(f) => {
                return self.greatest_mana_value_in_graveyard(you, f.as_ref());
            }
            CountExpr::GreatestManaValueInExile => {
                return self
                    .players
                    .iter()
                    .flat_map(|p| p.exile.iter())
                    .filter_map(|id| {
                        let o = &self.objects[*id];
                        (o.kind == crate::state::ObjKind::Card
                            && o.marks & crate::state::OBJ_FACE_DOWN_EXILE == 0)
                            .then(|| self.mana_value(o))
                    })
                    .max()
                    .unwrap_or(0);
            }
            CountExpr::AtLeast(k, inner) => return (*k).max(self.eval_count(inner, ctx)),
            CountExpr::ThatSpellColors => ctx.trigger_obj.map_or(0, |t| {
                self.characteristics_or_lki(t)
                    .map_or(0, |c| c.colors.iter().count())
            }),
            CountExpr::ThatSpellChosenColors => {
                // As the source last existed, once it has left (CR 608.2h).
                let chosen = match self.object_or_lki(ctx.source).map(|o| o.chosen) {
                    Some(Chosen::Colors(s)) => s,
                    Some(Chosen::Color(c)) => crate::mana::ColorSet::of([c]),
                    _ => crate::mana::ColorSet::default(),
                };
                ctx.trigger_obj.map_or(0, |t| {
                    self.characteristics_or_lki(t).map_or(0, |c| {
                        c.colors.iter().filter(|k| chosen.contains(*k)).count()
                    })
                })
            }
            // "where X is the amount of damage dealt" (Kotis).
            CountExpr::TriggerAmount => return ctx.trigger_amount,
            // "The amount of damage dealt to it this turn": dealt to the
            // source as the permanent it is or last was (CR 608.2h),
            // whether marked or dealt as counters (wither, CR 120.3d), and
            // whatever damage has been removed since.
            CountExpr::SourceDamage => {
                return self
                    .damage_dealt_to_this_turn
                    .iter()
                    .find(|(x, _)| *x == ctx.source)
                    .map_or(0, |(_, n)| *n);
            }
            CountExpr::TargetSpent(n) => match ctx.known_target(*n) {
                Some(Target::Object(id)) => {
                    self.spent_on(*id).count(crate::card::SpentKind::Total) as usize
                }
                _ => 0,
            },
            CountExpr::TargetColors(n) => match ctx.known_target(*n) {
                Some(Target::Object(id)) => self
                    .characteristics_or_lki(*id)
                    .map_or(0, |c| c.colors.iter().count()),
                _ => 0,
            },
            CountExpr::GreatestManaValue => {
                return self
                    .permanents_of(you)
                    .filter(|id| self.characteristics(*id).is_some())
                    .map(|id| self.mana_value(&self.objects[id]))
                    .max()
                    .unwrap_or(0);
            }
            CountExpr::InstantSorceryCastThisTurn => {
                let n = self
                    .casts_this_turn()
                    .filter(|s| {
                        s.caster == you
                            && (s.chars.types.contains(crate::card::CardType::Instant)
                                || s.chars.types.contains(crate::card::CardType::Sorcery))
                    })
                    .count();
                return u32::try_from(n).unwrap_or(u32::MAX);
            }
            CountExpr::OtherInstantSorceryCast { before } => {
                // The spell itself: the triggering spell, or the source.
                let spell = ctx.trigger_obj.unwrap_or(ctx.source);
                let def = self
                    .objects
                    .get(spell)
                    .or_else(|| self.lki.get(&spell).map(|l| &l.object))
                    .filter(|o| !o.cast.copy())
                    .map(|o| o.def);
                let casts = &self.cast_this_turn;
                // Its own cast: that spell's, else the latest of that card
                // by you. A copy wasn't cast (CR 707.10), so the original
                // is another spell for it.
                let own = casts.iter().rposition(|r| r.spell == spell).or_else(|| {
                    def.and_then(|d| casts.iter().rposition(|r| r.caster == you && r.def == d))
                });
                let upto = if *before {
                    own.unwrap_or(casts.len())
                } else {
                    casts.len()
                };
                // As each was cast (`casts_this_turn`).
                let n = self
                    .casts_this_turn()
                    .take(upto)
                    .filter(|s| {
                        s.caster == you
                            && (s.chars.types.contains(crate::card::CardType::Instant)
                                || s.chars.types.contains(crate::card::CardType::Sorcery))
                    })
                    .count();
                let n = if *before {
                    n
                } else {
                    n.saturating_sub(usize::from(own.is_some()))
                };
                return u32::try_from(n).unwrap_or(u32::MAX);
            }
            CountExpr::ColorsAmongPermanents => {
                let mut seen = crate::mana::ColorSet::default();
                for id in self.permanents_of(you) {
                    if let Some(c) = self.characteristics(id) {
                        for col in c.colors.iter() {
                            seen = seen.with(col);
                        }
                    }
                }
                seen.iter().count()
            }
            CountExpr::Seat(c) => self.seat_count(*c, you),
            CountExpr::OpponentsAttacked => {
                let Some(combat) = &self.combat else {
                    return 0;
                };
                let mut seen: SmallVec<[PlayerId; 4]> = SmallVec::new();
                for a in &combat.attackers {
                    if let Target::Player(p) = a.attacking
                        && p != you
                        && self.objects.get(a.id).is_some_and(|o| o.controller == you)
                        && !seen.contains(&p)
                    {
                        seen.push(p);
                    }
                }
                seen.len()
            }
            CountExpr::CardsInOpponentsGraveyards(f) => {
                let f = f.as_ref().map(|f| self.chosen_filter(f, ctx));
                let players: SmallVec<[PlayerId; 4]> =
                    self.players_in_game().filter(|p| *p != you).collect();
                self.graveyard_count(&players, f.as_deref(), you)
            }
            CountExpr::GreatestPowerInGraveyard(f) => {
                return u32::try_from(self.greatest_power_in_graveyard(you, f).max(0)).unwrap_or(0);
            }
            CountExpr::ThoseObjects => {
                return self
                    .this_way
                    .as_ref()
                    .map_or(0, |log| u32::try_from(log.group.len()).unwrap_or(u32::MAX));
            }
            // CR 608.2h: the triggering object as it last existed.
            CountExpr::TriggerCounters(kind) => {
                return ctx.trigger_obj.map_or(0, |id| match self.objects.get(id) {
                    Some(o) if o.zone == Zone::Battlefield => o.counters(*kind),
                    o => self
                        .lki
                        .get(&id)
                        .map(|l| l.object.counters(*kind))
                        .or_else(|| o.map(|o| o.counters(*kind)))
                        .unwrap_or(0),
                });
            }
            CountExpr::TriggerStat(stat) => {
                return ctx.trigger_obj.map_or(0, |id| {
                    self.stat_value(self.before_exile(id).unwrap_or(id), *stat)
                });
            }
            CountExpr::AttachedStat(stat) => {
                // "If Bind the Monster is no longer on the battlefield ...
                // use the power of the creature it was last enchanting"
                // (its ruling, CR 608.2h).
                return match self.objects.get(ctx.source) {
                    Some(o) if o.zone == Zone::Battlefield => o.attached_to,
                    _ => self.lki.get(&ctx.source).and_then(|l| l.object.attached_to),
                }
                .map_or(0, |id| self.stat_value(id, *stat));
            }
            CountExpr::GroupPower => {
                return self.this_way.as_ref().map_or(0, |log| {
                    let total: i64 = log
                        .group
                        .iter()
                        .map(|id| self.signed_stat(*id, crate::card::Stat::Power))
                        .sum();
                    u32::try_from(total.max(0)).unwrap_or(u32::MAX)
                });
            }
            // "the milled card's mana value" with more than one card milled
            // by a replacement: the sum of the answers (CR 701.17d; Heed the
            // Mists under Bruvac).
            CountExpr::MovedStat {
                verb: crate::card::ThisWay::Milled,
                stat,
                greatest: false,
                total: false,
                there: false,
            } => {
                return self.this_way.as_ref().map_or(0, |log| {
                    log.moved
                        .iter()
                        .filter(|m| m.is(crate::card::ThisWay::Milled))
                        .map(|m| self.stat_value(m.old, *stat))
                        .sum()
                });
            }
            // CR 608.2h: the moved object as it last existed.
            CountExpr::MovedStat {
                verb,
                stat,
                total: true,
                ..
            } => {
                // A negative power counts as it is; only the total can't be
                // below 0 (CR 107.1b; Reign of the Pit's ruling).
                return self.this_way.as_ref().map_or(0, |log| {
                    let total: i64 = log
                        .moved
                        .iter()
                        .filter(|m| m.is(*verb))
                        .map(|m| self.signed_stat(m.old, *stat))
                        .sum();
                    u32::try_from(total.max(0)).unwrap_or(u32::MAX)
                });
            }
            CountExpr::MovedStat {
                verb,
                stat,
                greatest: true,
                ..
            } => {
                return self.this_way.as_ref().map_or(0, |log| {
                    log.moved
                        .iter()
                        .filter(|m| m.is(*verb))
                        .filter_map(|m| {
                            // A card that wasn't a permanent is read where
                            // it went (Tarmogoyf in the graveyard, CR
                            // 604.3).
                            let was = self.lki.get(&m.old).map(|l| l.object.zone);
                            let id = if was == Some(Zone::Battlefield) {
                                m.old
                            } else {
                                m.new
                            };
                            // "the greatest power among creature cards put
                            // into your graveyard this way" (Discerning
                            // Taste): not a Vehicle card's.
                            (*stat == crate::card::Stat::ManaValue
                                || self
                                    .characteristics_or_lki(id)
                                    .is_some_and(|c| c.is_creature()))
                            .then(|| self.stat_value(id, *stat))
                        })
                        .max()
                        .unwrap_or(0)
                });
            }
            CountExpr::TargetHand(n) => match ctx.known_target(*n) {
                Some(Target::Player(p)) => self.cards_in_hand(*p),
                _ => 0,
            },
            CountExpr::TargetPoison(n) => match ctx.known_target(*n) {
                Some(Target::Player(p)) => return self.player(*p).poison,
                _ => 0,
            },
            CountExpr::TargetExile(n) => match ctx.known_target(*n) {
                Some(Target::Player(p)) => self.owned_in_exile(*p, None, false, Some(ctx.source)),
                _ => 0,
            },
            CountExpr::GreatestPowerOrToughness(f) => {
                let f = &*self.chosen_filter(f, ctx);
                let best = self
                    .battlefield
                    .iter()
                    .filter_map(|id| {
                        let o = &self.objects[*id];
                        let c = self.characteristics(*id)?;
                        (f.matches(*id, o.controller, &c, Some(ctx.source), Some(you))
                            && self.status_ok(f, *id))
                        .then(|| c.power().max(c.toughness()))
                    })
                    .max()
                    .unwrap_or(0);
                return u32::try_from(best.max(0)).unwrap_or(0);
            }
            CountExpr::GreatestToughness(f) => {
                let f = &*self.chosen_filter(f, ctx);
                let best = self
                    .battlefield
                    .iter()
                    .filter_map(|id| {
                        let o = &self.objects[*id];
                        let c = self.characteristics(*id)?;
                        (f.matches(*id, o.controller, &c, Some(ctx.source), Some(you))
                            && self.status_ok(f, *id))
                        .then(|| c.toughness())
                    })
                    .max()
                    .unwrap_or(0);
                return u32::try_from(best.max(0)).unwrap_or(0);
            }
            // CR 107.1b: a negative power or toughness counts as it is, and
            // only the total can't be below 0 (Phthisis's ruling).
            CountExpr::Sum(..)
            | CountExpr::SourcePower
            | CountExpr::SourceToughness
            | CountExpr::TargetStat { .. }
            | CountExpr::MovedStat { .. } => {
                return u32::try_from(self.signed_count(expr, ctx).max(0)).unwrap_or(u32::MAX);
            }
            CountExpr::Happened(c) => return self.turn_count(c, you, ctx.source),
            // CR 608.2h: once the source has left the battlefield, the
            // counters it had there.
            CountExpr::SourceCounters(kind) => {
                return match self.objects.get(ctx.source) {
                    Some(o) if o.zone == Zone::Battlefield => o.counters(*kind),
                    o => self
                        .lki
                        .get(&ctx.source)
                        .map(|l| l.object.counters(*kind))
                        .or_else(|| o.map(|o| o.counters(*kind)))
                        .unwrap_or(0),
                };
            }
            CountExpr::DefendingGraveyard(f) => {
                let p = self.defending_player(ctx.trigger_obj, Some(ctx.source));
                let f = f.as_ref().map(|f| self.chosen_filter(f, ctx));
                self.graveyard_count(std::slice::from_ref(&p), f.as_deref(), you)
            }
            CountExpr::HostControllerOthers(f) => {
                let Some(host) = self
                    .objects
                    .get(ctx.source)
                    .and_then(|o| o.attached_to)
                    .filter(|h| self.objects.contains_key(*h))
                else {
                    return 0;
                };
                let p = self.objects[host].controller;
                let ids: Vec<ObjId> = self.permanents_of(p).filter(|id| *id != host).collect();
                ids.into_iter()
                    .filter(|id| {
                        self.characteristics(*id)
                            .is_some_and(|c| f.matches(*id, p, &c, Some(ctx.source), Some(you)))
                    })
                    .count()
            }
            CountExpr::HostGraveyard(f) => {
                let host = self
                    .objects
                    .get(ctx.source)
                    .and_then(|o| o.attached_to)
                    .and_then(|h| self.objects.get(h));
                let Some(owner) = host.map(|h| h.controller) else {
                    return 0;
                };
                let f = f.as_ref().map(|f| self.chosen_filter(f, ctx));
                self.graveyard_count(std::slice::from_ref(&owner), f.as_deref(), you)
            }
            CountExpr::CardTypesInAllGraveyards => {
                return self
                    .players_in_game()
                    .flat_map(|p| self.player(p).graveyard.iter())
                    .map(|id| &self.objects[*id])
                    .filter(|o| o.kind != crate::state::ObjKind::Token)
                    .fold(crate::card::TypeSet::default(), |acc, o| {
                        acc.union(self.card_types(o))
                    })
                    .len();
            }
            CountExpr::DamageThisWay { excess } => {
                return self
                    .this_way
                    .as_ref()
                    .map_or(0, |log| if *excess { log.excess } else { log.damage })
                    // Of damage whose results still wait.
                    + if *excess {
                        self.damage_results.dealt.iter().map(super::super::state::DamageDealt::excess).sum()
                    } else {
                        0
                    };
            }
            CountExpr::CounteredThisWay => {
                return self.this_way.as_ref().map_or(0, |log| log.countered);
            }
            CountExpr::DiscoveredMv => {
                return self
                    .this_way
                    .as_ref()
                    .and_then(|log| log.discovered)
                    // No card discovered has no mana value: "less than 10"
                    // fails and "the difference" is 0.
                    .unwrap_or(u32::MAX);
            }

            CountExpr::OpponentsHandAtMost(n) => self
                .players_in_game()
                .filter(|p| *p != you && self.cards_in_hand(*p) <= *n as usize)
                .count(),
            CountExpr::OpponentsMoreCards => {
                let mine = self.cards_in_hand(you);
                self.players_in_game()
                    .filter(|p| *p != you && self.cards_in_hand(*p) > mine)
                    .count()
            }
            // X of the resolving spell (the source), or the source's X.
            CountExpr::TwoToX => return 1u32 << self.x_of(ctx.source).min(31),
            // CR 608.2h: once the source has left the battlefield, the
            // counters it had there.
            CountExpr::SourceAllCounters => {
                let total = |o: &crate::state::GameObject| o.counters.iter().map(|(_, n)| *n).sum();
                return match self.objects.get(ctx.source) {
                    Some(o) if o.zone == Zone::Battlefield => total(o),
                    o => self
                        .lki
                        .get(&ctx.source)
                        .map(|l| total(&l.object))
                        .or_else(|| o.map(total))
                        .unwrap_or(0),
                };
            }
            CountExpr::CardTypesInGraveyard => {
                return self
                    .player(you)
                    .graveyard
                    .iter()
                    .map(|id| &self.objects[*id])
                    .filter(|o| o.kind != crate::state::ObjKind::Token)
                    .fold(crate::card::TypeSet::default(), |acc, o| {
                        acc.union(self.card_types(o))
                    })
                    .len();
            }
            CountExpr::ColorsAmong(_)
            | CountExpr::CardTypesAmong(_)
            | CountExpr::CreatureTypesAmong(_)
            | CountExpr::PlaneswalkerTypesAmong(_)
            | CountExpr::ColorPairsAmong(_)
            | CountExpr::CountersAmong(..)
            | CountExpr::CounterKindsAmong(_)
            | CountExpr::DifferentPowers(_)
            | CountExpr::SharingCreatureType(_) => {
                let (CountExpr::ColorsAmong(f)
                | CountExpr::CardTypesAmong(f)
                | CountExpr::CreatureTypesAmong(f)
                | CountExpr::PlaneswalkerTypesAmong(f)
                | CountExpr::ColorPairsAmong(f)
                | CountExpr::CountersAmong(_, f)
                | CountExpr::CounterKindsAmong(f)
                | CountExpr::DifferentPowers(f)
                | CountExpr::SharingCreatureType(f)) = expr
                else {
                    unreachable!()
                };
                let f = &*self.chosen_filter(f, ctx);
                let group: SmallVec<[(ObjId, crate::state::Characteristics); 16]> = self
                    .battlefield
                    .iter()
                    .filter_map(|id| {
                        let o = &self.objects[*id];
                        let c = self.characteristics(*id)?;
                        (f.matches(*id, o.controller, &c, Some(ctx.source), Some(you))
                            && self.status_ok(f, *id))
                        .then_some((*id, c))
                    })
                    .collect();
                return self.group_count(expr, &group);
            }
            CountExpr::CardTypesCastThisTurn => {
                return self
                    .casts_this_turn()
                    .filter(|s| s.caster == you)
                    .fold(crate::card::TypeSet::default(), |acc, s| {
                        acc.union(s.chars.types)
                    })
                    .len();
            }
            // CR 608.2h: the moved cards as they last existed.
            CountExpr::CardTypesThisWay(verb) => {
                return self.this_way.as_ref().map_or(0, |log| {
                    log.moved
                        .iter()
                        .filter(|m| m.is(*verb))
                        .filter_map(|m| {
                            self.lki
                                .get(&m.old)
                                .map(|l| l.characteristics.types)
                                .or_else(|| self.objects.get(m.new).map(|o| self.card_types(o)))
                        })
                        .fold(crate::card::TypeSet::default(), crate::card::TypeSet::union)
                        .len()
                });
            }
            CountExpr::PermanentTypesInGraveyard => {
                return self.permanent_types_in_graveyard(you);
            }
            CountExpr::GraveyardsWithAtLeast(n) => {
                return self.graveyards_with_at_least(*n);
            }
            // CR 608.2h: the triggering object as it last existed.
            CountExpr::TriggerPtDifference => {
                return ctx.trigger_obj.map_or(0, |id| {
                    self.characteristics_or_lki(id)
                        .map_or(0, |c| (c.power() - c.toughness()).unsigned_abs())
                });
            }
            CountExpr::CoinsHeads => return u32::from(self.coins_heads),
            // "its total toxic value" (CR 702.164c: toxic values add up).
            CountExpr::ChosenToxic => {
                let chosen = self.this_way.as_ref().map_or(&[][..], |l| &l.chosen[..]);
                return chosen.first().map_or(0, |(_, id)| {
                    self.characteristics(*id).map_or(0, |c| {
                        c.abilities
                            .iter()
                            .map(|a| match self.pool.ability(*a) {
                                crate::card::AbilityDef::Toxic(n) => *n,
                                _ => 0,
                            })
                            .sum()
                    })
                });
            }
            // "your Ring-bearer's power" (CR 701.54a).
            CountExpr::RingBearerPower => {
                return self
                    .ring_bearer(you)
                    .and_then(|b| self.characteristics(b))
                    .map_or(0, |c| u32::try_from(c.power.max(0)).unwrap_or(0));
            }
            CountExpr::DungeonsCompletedNames => {
                return self.desig.completed_names(you).count_ones();
            }
            // "for each creature card in that player's graveyard": the
            // player a per-player effect is acting on.
            CountExpr::TheirGraveyard(f) => {
                let Some(p) = self.acting() else {
                    return 0;
                };
                let f = &*self.chosen_filter(f, ctx);
                self.player(p)
                    .graveyard
                    .iter()
                    .filter(|id| {
                        let o = &self.objects[**id];
                        let c = self.zone_characteristics(**id, o);
                        f.matches(**id, o.owner, &c, None, Some(you)) && self.status_ok(f, **id)
                    })
                    .count()
            }
            CountExpr::ChosenPowerDifference => {
                let chosen = self.this_way.as_ref().map_or(&[][..], |l| &l.chosen[..]);
                let power = |id: ObjId| self.characteristics(id).map_or(0, |c| i32::from(c.power));
                return match chosen {
                    [(_, a), (_, b), ..] => (power(*a) - power(*b)).unsigned_abs(),
                    _ => 0,
                };
            }
            CountExpr::X => return ctx.x,
            // CR 107.1b: an amount below 0 is 0.
            CountExpr::Minus(a, b) => {
                if self.count_undetermined(a, ctx) || self.count_undetermined(b, ctx) {
                    return 0;
                }
                return u32::try_from(self.signed_count(expr, ctx).max(0)).unwrap_or(u32::MAX);
            }
            CountExpr::Const(n) => return *n,
            CountExpr::HighestLife => {
                return self
                    .players_in_game()
                    .map(|p| self.player(p).life)
                    .max()
                    .map_or(0, |l| u32::try_from(l.max(0)).unwrap_or(0));
            }
            CountExpr::CardsInOpponentsHands => self
                .players_in_game()
                .filter(|p| *p != you)
                .map(|p| self.cards_in_hand(p))
                .sum(),
            CountExpr::CardTypesInOpponentsGraveyards => self
                .players_in_game()
                .filter(|p| *p != you)
                .flat_map(|p| self.player(p).graveyard.iter())
                .map(|id| &self.objects[*id])
                .filter(|o| o.kind != crate::state::ObjKind::Token)
                .fold(crate::card::TypeSet::default(), |acc, o| {
                    acc.union(self.card_types(o))
                })
                .len() as usize,
            // The target player, or the target's controller as it last
            // existed (CR 608.2h).
            CountExpr::TargetPlayerCards {
                n,
                graveyard,
                controller,
                filter,
            } => {
                let p = match ctx.known_target(*n) {
                    Some(Target::Player(p)) if !*controller => Some(*p),
                    Some(Target::Object(id)) if *controller => self
                        .objects
                        .get(*id)
                        .map(|o| o.controller)
                        .or_else(|| self.lki.get(id).map(|l| l.object.controller)),
                    _ => None,
                };
                let Some(p) = p else { return 0 };
                if *graveyard {
                    let f = filter.as_ref().map(|f| self.chosen_filter(f, ctx));
                    self.graveyard_count(std::slice::from_ref(&p), f.as_deref(), you)
                } else {
                    self.cards_in_hand(p)
                }
            }
            // CR 107.1b: a negative total is 0.
            CountExpr::Total(stat, f) => {
                let f = &*self.chosen_filter(f, ctx);
                let sum: i64 = self
                    .battlefield
                    .iter()
                    .filter_map(|id| {
                        let o = &self.objects[*id];
                        let c = self.characteristics(*id)?;
                        (f.matches(*id, o.controller, &c, Some(ctx.source), Some(you))
                            && self.status_ok(f, *id))
                        .then(|| match stat {
                            crate::card::Stat::Power => i64::from(c.power()),
                            crate::card::Stat::Toughness => i64::from(c.toughness()),
                            crate::card::Stat::ManaValue => i64::from(self.mana_value(o)),
                        })
                    })
                    .sum();
                return u32::try_from(sum.max(0)).unwrap_or(u32::MAX);
            }
        };
        u32::try_from(n).unwrap_or(u32::MAX)
    }

    /// Whether a creature tapped for a station cost counts its toughness as
    /// the ability resolves ("each creature you control with toughness
    /// greater than its power stations permanents using its toughness"). One
    /// that has left is judged as it last existed, but against what its
    /// last controller controls now (Tapestry Warden's rulings).
    fn stations_with_toughness(&self, id: ObjId) -> bool {
        let there = |x: ObjId| {
            self.objects
                .get(x)
                .is_some_and(|o| o.zone == Zone::Battlefield)
        };
        if there(id) {
            return self
                .characteristics(id)
                .is_some_and(|c| c.has(Keyword::StationsToughness));
        }
        let Some(l) = self.lki.get(&id) else {
            return false;
        };
        let last = &l.characteristics;
        if !last.is_creature() || last.toughness() <= last.power() {
            return false;
        }
        self.permanents_of(l.object.controller).any(|w| {
            self.characteristics(w).is_some_and(|c| {
                c.abilities.iter().any(|a| {
                    matches!(self.pool.ability(*a), AbilityDef::Static(s)
                        if s.parts.iter().any(|p| matches!(p,
                            crate::card::Modification::AddKeywords(ks)
                                if ks.contains(Keyword::StationsToughness))))
                })
            })
        })
    }

    /// The permanent `source` is attached to, or was as it last existed
    /// (CR 608.2h), whether or not that permanent is still there.
    pub(crate) fn attached_or_was(&self, source: ObjId) -> Option<ObjId> {
        match self.objects.get(source) {
            Some(o) if o.zone == Zone::Battlefield => o.attached_to,
            _ => self.lki.get(&source).and_then(|l| l.object.attached_to),
        }
    }

    /// An object's power, toughness, or mana value, as it last existed if
    /// it has left its zone (CR 608.2h); a negative value counts as 0.
    fn stat_value(&self, id: ObjId, stat: crate::card::Stat) -> u32 {
        u32::try_from(self.signed_stat(id, stat).max(0)).unwrap_or(u32::MAX)
    }

    /// `CountExpr::GreatestPower`, negative where the greatest is.
    fn greatest_power(&self, f: &crate::card::ObjFilter, ctx: &EffectCtx) -> i32 {
        let f = &*self.chosen_filter(f, ctx);
        // "the greatest power among creatures they control" after "target
        // player" (`they 1 control`, Inscription of Abundance): that
        // player's.
        let Some(that) = self.that_player_in(f, ctx) else {
            return 0;
        };
        self.battlefield
            .iter()
            .filter_map(|id| {
                let o = &self.objects[*id];
                if that.is_some_and(|p| o.controller != p) {
                    return None;
                }
                let c = self.characteristics(*id)?;
                (f.matches(
                    *id,
                    o.controller,
                    &c,
                    Some(ctx.source),
                    Some(ctx.controller),
                ) && self.status_ok(f, *id))
                .then(|| c.power())
            })
            .max()
            .unwrap_or(0)
    }

    /// `n` for an effect that sets a base power or toughness to it: a power
    /// or toughness below zero counts as it is (CR 107.1b; the rulings of
    /// Arni Brokenbrow and Eldrazi Mimic).
    pub(super) fn eval_base_pt(&self, n: crate::card::Num, ctx: &EffectCtx) -> i32 {
        use crate::card::CountExpr;
        let whole = || i32::try_from(self.eval_num(n, ctx)).unwrap_or(i32::MAX);
        let crate::card::Num::Count(i) = n else {
            return whole();
        };
        let expr = self
            .objects
            .get(ctx.source)
            .or_else(|| self.lki.get(&ctx.source).map(|l| &l.object))
            .map(|o| ctx.counts.unwrap_or(o.def))
            .and_then(|d| self.pool.get(d).counts.get(usize::from(i)));
        let (plus, inner) = match expr {
            Some(CountExpr::Plus(k, inner)) => (*k, &**inner),
            Some(e) => (0, e),
            None => return whole(),
        };
        let value = match inner {
            CountExpr::GreatestPower(f) => self.greatest_power(f, ctx),
            CountExpr::SourcePower
            | CountExpr::SourceToughness
            | CountExpr::TargetStat { .. }
            | CountExpr::TriggerStat(_)
            | CountExpr::CreatedStat(_)
            | CountExpr::CardStat(_)
            | CountExpr::AttachedStat(_) => {
                i32::try_from(self.signed_count(inner, ctx)).unwrap_or(i32::MAX)
            }
            _ => return whole(),
        };
        value.saturating_add(i32::try_from(plus).unwrap_or(i32::MAX))
    }

    /// `eval_count` as a term of a sum or difference: one object's power or
    /// toughness is negative where it is (CR 107.1b).
    fn signed_count(&self, expr: &crate::card::CountExpr, ctx: &EffectCtx) -> i64 {
        use crate::card::{CountExpr, Stat};
        let of = |id: Option<ObjId>, stat| id.map_or(0, |id| self.signed_stat(id, stat));
        match expr {
            CountExpr::Sum(a, b) => self.signed_count(a, ctx) + self.signed_count(b, ctx),
            CountExpr::Minus(a, b) => self.signed_count(a, ctx) - self.signed_count(b, ctx),
            CountExpr::SourcePower => self.signed_stat(ctx.source, Stat::Power),
            CountExpr::SourceToughness => self.signed_stat(ctx.source, Stat::Toughness),
            CountExpr::TargetStat { n, toughness } => match ctx.known_target(*n) {
                Some(Target::Object(id)) if *toughness => self.signed_stat(*id, Stat::Toughness),
                Some(Target::Object(id)) => self.signed_stat(*id, Stat::Power),
                _ => 0,
            },
            CountExpr::TriggerStat(stat) => of(
                ctx.trigger_obj
                    .map(|id| self.before_exile(id).unwrap_or(id)),
                *stat,
            ),
            CountExpr::CreatedStat(stat) => of(ctx.created.or(ctx.trigger_obj), *stat),
            CountExpr::CardStat(stat) => of(ctx.created, *stat),
            CountExpr::AttachedStat(stat) => of(self.attached_or_was(ctx.source), *stat),
            CountExpr::MovedStat {
                verb,
                stat,
                greatest: false,
                total: false,
                there,
            } => self
                .this_way
                .as_ref()
                .and_then(|log| log.moved.iter().find(|m| m.is(*verb)))
                .map_or(0, |m| {
                    // "that card's power" after "discard a card at random":
                    // as it exists in the graveyard (Cragganwick Cremator's
                    // ruling).
                    if *there {
                        return self.signed_stat(m.new, *stat);
                    }
                    // Station's "the tapped creature's power" (the only
                    // tapped stat): Tapestry Warden's creatures station
                    // using their toughness (CR 702.184a).
                    let stat = if *verb == crate::card::ThisWay::Tapped
                        && *stat == Stat::Power
                        && self.stations_with_toughness(m.old)
                    {
                        Stat::Toughness
                    } else {
                        *stat
                    };
                    self.signed_stat(m.old, stat)
                }),
            _ => i64::from(self.eval_count(expr, ctx)),
        }
    }

    /// Whether `id` is a noncreature permanent, or was as it last existed:
    /// it has no power or toughness, whatever is printed on it (CR 208.3).
    /// A noncreature card or spell elsewhere has the printed ones.
    fn permanent_without_pt(&self, id: ObjId, c: &crate::state::Characteristics) -> bool {
        !c.is_creature()
            && self
                .objects
                .get(id)
                .or_else(|| self.lki.get(&id).map(|l| &l.object))
                .is_some_and(|o| matches!(o.zone, Zone::Battlefield | Zone::PhasedOut))
    }

    /// `stat_value`, a negative power or toughness as it is.
    fn signed_stat(&self, id: ObjId, stat: crate::card::Stat) -> i64 {
        use crate::card::Stat;
        match stat {
            Stat::Power | Stat::Toughness => self.characteristics_or_lki(id).map_or(0, |c| {
                if self.permanent_without_pt(id, &c) {
                    return 0;
                }
                i64::from(if stat == Stat::Power {
                    c.power()
                } else {
                    c.toughness()
                })
            }),
            Stat::ManaValue => {
                let obj = self
                    .objects
                    .get(id)
                    .or_else(|| self.lki.get(&id).map(|l| &l.object));
                // CR 202.3e: on the stack, X is its chosen value.
                obj.map_or(0, |o| {
                    let cost = &self.pool.get(o.def).mana_cost;
                    let xs = cost
                        .symbols()
                        .iter()
                        .filter(|s| matches!(s, crate::mana::ManaSymbol::X))
                        .count();
                    i64::from(self.mana_value(o) + self.x_of(id) * u32::try_from(xs).unwrap_or(0))
                })
            }
        }
    }

    /// What `Effect::ChooseAct` may act on, for its controller.
    #[allow(clippy::too_many_lines)] // one arm per act
    pub(in crate::engine::casting) fn act_candidates(
        &self,
        ctx: &EffectCtx,
        act: crate::card::ChooseAct,
        filter: &crate::card::ObjFilter,
    ) -> Vec<ObjId> {
        use crate::card::ChooseAct;
        let p = ctx.controller;
        // "Any opponent may sacrifice a creature" (Desecration Demon): not
        // Sigarda's controller (its ruling).
        if (act == ChooseAct::Sacrifice && self.sacrifice_barred(p))
            || (act == ChooseAct::Discard && self.discard_barred(p))
        {
            return Vec::new();
        }
        // "Choose a creature type. Return up to two creature cards of that
        // type from your graveyard to the battlefield." (Haunting Voyage):
        // the type the resolution chose.
        let chosen_filled;
        // "a permanent you control that shares a creature type with
        // equipped creature": the relation filled in as it resolves.
        let filter = if filter.chosen
            || filter.same.is_some_and(|s| {
                matches!(
                    s.of,
                    crate::card::SameOf::Host
                        | crate::card::SameOf::YouControl(_)
                        | crate::card::SameOf::YouControlOrGraveyard
                        | crate::card::SameOf::TopOfLibrary
                        | crate::card::SameOf::TriggeringOther
                ) || (s.of == crate::card::SameOf::Triggering
                    // "attached to a creature that shares a creature type
                    // with that creature" (Reins of the Vinesteed), "a
                    // creature card with lesser mana value than the creature
                    // that died" (Death's Oasis): the triggering object, as
                    // it last existed (CR 608.2h), not the source.
                    && matches!(
                        s.what,
                        crate::card::SameWhat::LesserManaValue
                            | crate::card::SameWhat::GreaterManaValue
                            | crate::card::SameWhat::ManaValueAtMost
                            | crate::card::SameWhat::Color
                            | crate::card::SameWhat::SharesType
                            | crate::card::SameWhat::SharesPermanentType
                            | crate::card::SameWhat::SharesCreatureType
                    ))
            }) {
            chosen_filled = self.chosen_filter_chain(filter, ctx);
            &chosen_filled
        } else {
            filter
        };
        // "four cards named Dragon's Approach": "named ~" filled in.
        let filled;
        let filter = if filter.same.is_some() {
            filled = self.with_same_of(filter, Some(ctx.source));
            &filled
        } else {
            filter
        };
        // "return a creature card with mana value X or less from your
        // graveyard": X of the resolving spell (CR 107.3).
        let with_x;
        let filter = if filter.status.mana_value_x {
            let mut g = filter.clone();
            g.status.mana_value_x = false;
            g.mana_value = g.mana_value.map(|(cmp, n)| {
                (
                    cmp,
                    u8::try_from(ctx.x).unwrap_or(u8::MAX).saturating_add(n),
                )
            });
            with_x = g;
            &with_x
        } else {
            filter
        };
        // "a permanent card with mana value less than or equal to <a
        // count>": the count as the effect happens (unfilled, the bound
        // wouldn't restrict at all).
        let bounded;
        let filter = if let Some(b) = filter.status.bound {
            let mut g = filter.clone();
            let v = self.eval_threshold(b.n, ctx);
            GameState::fill_bound(&mut g, v);
            bounded = g;
            &bounded
        } else {
            filter
        };
        // "If you sacrificed a permanent this way, you may return another
        // permanent card from your graveyard to your hand" (Deadly Brew):
        // "another" is other than the card the resolution put there.
        let moved_here = |id: ObjId| {
            filter.relation == crate::card::Relation::Other
                && self.this_way.as_ref().is_some_and(|log| {
                    log.moved
                        .iter()
                        .skip(log.paid)
                        .any(|m| m.new == id && m.sacrificed)
                })
        };
        let card_ok = |id: ObjId| {
            let o = &self.objects[id];
            let c = self.zone_characteristics(id, o);
            filter.matches(id, p, &c, Some(ctx.source), Some(p))
                && self.status_ok(filter, id)
                && !moved_here(id)
        };
        // "When this creature dies, exile another card from a graveyard"
        // (Cemetery Desecrator, Resplendent Marshal): other than the card
        // the source became too (CR 603.10a).
        let not_the_source = |id: ObjId| {
            filter.relation != crate::card::Relation::Other
                || ctx.source_left
                || self.current_object_from_battlefield(ctx.source) != Some(id)
        };
        // "return an enchantment to its owner's hand": with no controller
        // named, any permanent (Drake Familiar); a sacrifice or tap is of
        // the player's own (CR 701.21a).
        // "Choose a creature an opponent controls" (Zenos yae Galvus): a
        // choice is of anyone's, the filter's controller judged as usual.
        let any_controller = (matches!(
            act,
            ChooseAct::Bounce | ChooseAct::Untap | ChooseAct::RemoveCounter(_)
        ) && filter.who.is_none())
            || matches!(act, ChooseAct::Choose | ChooseAct::Host(_))
            // "attach an Equipment that was attached to Zack Fair":
            // whoever controls it.
            || (matches!(act, ChooseAct::AttachToTarget(_))
                && filter.who.is_none()
                && filter.attached_to == Some(crate::card::AttachedTo::Source));
        // What is to be attached to the permanent chosen; none yet (an
        // earlier part of the same offer makes it) restricts nothing.
        let guests = match act {
            ChooseAct::Host(what) => self.named_objects(ctx, what).unwrap_or_default(),
            _ => SmallVec::new(),
        };
        match act {
            // CR 702.154a: not attacking, and able to pay {T} (CR 302.6).
            ChooseAct::Enlist => self
                .battlefield
                .iter()
                .copied()
                .filter(|id| {
                    let o = &self.objects[*id];
                    o.controller == p
                        && !o.tapped
                        && *id != ctx.source
                        && !self
                            .combat
                            .as_ref()
                            .is_some_and(|cb| cb.attackers.iter().any(|a| a.id == *id))
                        && self.characteristics(*id).is_some_and(|c| {
                            filter.matches(*id, p, &c, Some(ctx.source), Some(p))
                                && (o.controlled_since_turn_start || c.has(Keyword::Haste))
                        })
                })
                .collect(),
            ChooseAct::Tap
            | ChooseAct::Untap
            | ChooseAct::Sacrifice
            | ChooseAct::Bounce
            | ChooseAct::PermanentToTop
            | ChooseAct::Transform
            | ChooseAct::Exile
            | ChooseAct::ExileUntil { .. }
            | ChooseAct::Choose
            | ChooseAct::Host(_)
            | ChooseAct::RemoveCounter(_)
            | ChooseAct::AttachToTarget(_)
            | ChooseAct::AttachToCreated => self
                .battlefield
                .iter()
                .copied()
                .filter(|id| any_controller || self.objects[*id].controller == p)
                // "an artifact other than Dire Blunderbuss": not the
                // granter of the resolving ability.
                .filter(|id| {
                    !filter.not_granter
                        || self.this_way.as_ref().and_then(|l| l.granter) != Some(*id)
                })
                // "a permanent other than that creature or this Equipment"
                // (Saw): not the creature the ability triggered on, though
                // the Equipment has moved since; else not what the source
                // is attached to, or was as it last existed (CR 608.2h).
                .filter(|id| {
                    !filter.not_attached
                        || ctx
                            .trigger_obj
                            .filter(|t| *t != ctx.source)
                            .or_else(|| self.attached_or_was(ctx.source))
                            != Some(*id)
                })
                .filter(|id| {
                    (act != ChooseAct::Tap || !self.objects[*id].tapped)
                        && (act != ChooseAct::Sacrifice || self.can_be_sacrificed(*id))
                        && (act != ChooseAct::Untap || self.objects[*id].tapped)
                        // "attach an Equipment that was attached to Zack
                        // Fair": attached to the source, or until the
                        // source left (CR 704.5n unattached it).
                        && (!matches!(act, ChooseAct::AttachToTarget(_))
                            || filter.attached_to != Some(crate::card::AttachedTo::Source)
                            || self.objects[*id].attached_to == Some(ctx.source)
                            || self.unattached_from.contains(&(*id, ctx.source)))
                        // Only a permanent with such a counter to remove.
                        && match act {
                            ChooseAct::RemoveCounter(k) => self.objects[*id]
                                .counters
                                .iter()
                                .any(|(c, n)| *n > 0 && (k == CounterKind::Any || *c == k)),
                            _ => true,
                        }
                        && self.characteristics(*id).is_some_and(|c| {
                            filter.matches(
                                *id,
                                self.objects[*id].controller,
                                &c,
                                Some(ctx.source),
                                Some(p),
                            )
                        })
                        && self.status_ok_from(filter, *id, ctx.source)
                        && (!filter.status.tapped_this_way || self.tapped_this_way(*id))
                        // "a creature that saddled it this turn".
                        && self.combat_with_ok(filter.combat_with, Some(ctx.source), *id)
                        // "a creature of their choice that's blocking it"
                        // (Labyrinth Raptor).
                        && self.block_anchor_ok(filter, ctx, *id)
                        && (guests.is_empty()
                            || guests.iter().any(|g| self.could_put_on(*g, *id, p)))
                })
                .collect(),
            ChooseAct::Discard
            | ChooseAct::HandToBottom
            | ChooseAct::RevealFromHand
            | ChooseAct::ExileFromHand => self
                .player(p)
                .hand
                .iter()
                .copied()
                .filter(|id| card_ok(*id))
                .collect(),
            ChooseAct::ExileFromGraveyard
            | ChooseAct::FromGraveyard
            | ChooseAct::ExileWithThisSpell
            | ChooseAct::ReturnFromGraveyard
            | ChooseAct::ReturnFromGraveyardOpponentChooses
            | ChooseAct::GraveyardToBattlefield { .. }
            | ChooseAct::GraveyardToTop
            | ChooseAct::GraveyardToBottom
            | ChooseAct::GraveyardShuffle
            | ChooseAct::ReturnRandomFromGraveyard
            | ChooseAct::RandomGraveyardToBattlefield
            | ChooseAct::ExileRandomFromGraveyard => self
                .player(p)
                .graveyard
                .iter()
                .copied()
                .filter(|id| card_ok(*id) && not_the_source(*id))
                // "If you sacrificed a permanent this way, you may return
                // another permanent card from your graveyard" (Deadly
                // Brew): other than what the resolution took off the
                // battlefield (a cost's sacrifice may come back: Blood
                // for Bones).
                .filter(|id| {
                    filter.relation != crate::card::Relation::Other
                        || !self.this_way.as_ref().is_some_and(|l| {
                            l.moved[l.paid.min(l.moved.len())..].iter().any(|m| {
                                m.new == *id
                                        // Or a card of a merged permanent.
                                        && matches!(m.from, Zone::Battlefield | Zone::PhasedOut)
                            })
                        })
                })
                .collect(),
            // "Destroy up to one Equipment attached to that creature".
            ChooseAct::Destroy => {
                let to_you = filter.attached_to == Some(crate::card::AttachedTo::Controller);
                let host = filter
                    .attached_to
                    .filter(|_| !to_you)
                    .map(|a| self.attached_host(ctx, a));
                self.battlefield
                    .iter()
                    .copied()
                    .filter(|id| {
                        host.is_none_or(|h| h.is_some() && self.objects[*id].attached_to == h)
                            && (!to_you
                                || self.objects[*id].attached_player() == Some(ctx.controller))
                    })
                    .filter(|id| {
                        let ctl = self.objects[*id].controller;
                        self.characteristics(*id).is_some_and(|c| {
                            filter.matches(*id, ctl, &c, Some(ctx.source), Some(p))
                        }) && self.status_ok(filter, *id)
                    })
                    .collect()
            }
            // "unattach an Equipment from a creature you control".
            ChooseAct::UnattachFromYours => self
                .battlefield
                .iter()
                .copied()
                .filter(|id| {
                    self.objects[*id].attached_to.is_some_and(|h| {
                        self.objects.get(h).is_some_and(|o| {
                            o.zone == Zone::Battlefield && o.controller == ctx.controller
                        }) && self.characteristics(h).is_some_and(|c| c.is_creature())
                    })
                })
                .filter(|id| {
                    let ctl = self.objects[*id].controller;
                    self.characteristics(*id)
                        .is_some_and(|c| filter.matches(*id, ctl, &c, Some(ctx.source), Some(p)))
                        && self.status_ok(filter, *id)
                })
                .collect(),
            // "from your hand or graveyard": the hand's cards first.
            ChooseAct::HandToBattlefield { graveyard, .. } => {
                let ps = self.player(p);
                let gy: &[ObjId] = if graveyard { &ps.graveyard } else { &[] };
                ps.hand
                    .iter()
                    .chain(gy)
                    .copied()
                    .filter(|id| card_ok(*id))
                    .collect()
            }
            // "one of them": the permanents the resolution put onto the
            // battlefield, still there.
            ChooseAct::AttachThisWayTo(_) => self.this_way.as_ref().map_or_else(Vec::new, |log| {
                log.moved
                    .iter()
                    .filter(|m| m.is(crate::card::ThisWay::PutOntoBattlefield))
                    .map(|m| m.new)
                    .filter(|id| {
                        self.objects
                            .get(*id)
                            .is_some_and(|o| o.zone == Zone::Battlefield)
                            && card_ok(*id)
                    })
                    .collect()
            }),
            // "one of those cards": the resolution's cards put into a
            // hand, still there.
            ChooseAct::ThisWayHandToBattlefield => {
                self.this_way.as_ref().map_or_else(Vec::new, |log| {
                    log.moved
                        .iter()
                        .filter(|m| m.is(crate::card::ThisWay::PutInHand))
                        .map(|m| m.new)
                        .filter(|id| {
                            self.objects
                                .get(*id)
                                .is_some_and(|o| o.zone == Zone::Hand && o.owner == p)
                                && card_ok(*id)
                        })
                        .collect()
                })
            }
            // "a creature card put into your graveyard this way": the
            // resolution's cards put into a graveyard, still there.
            ChooseAct::ThisWayToBattlefield { any } => {
                self.this_way.as_ref().map_or_else(Vec::new, |log| {
                    log.moved
                        .iter()
                        .map(|m| m.new)
                        .filter(|id| {
                            self.objects
                                .get(*id)
                                .is_some_and(|o| o.zone == Zone::Graveyard && (any || o.owner == p))
                                && card_ok(*id)
                        })
                        .collect()
                })
            }
            // "a creature card exiled this way": the resolution's cards
            // put into exile, still there.
            ChooseAct::ExiledThisWayToBattlefield => {
                self.this_way.as_ref().map_or_else(Vec::new, |log| {
                    log.moved
                        .iter()
                        .map(|m| m.new)
                        .filter(|id| {
                            self.objects
                                .get(*id)
                                .is_some_and(|o| o.zone == Zone::Exile && !o.exiled_face_down())
                                && card_ok(*id)
                        })
                        .collect()
                })
            }
            // "land cards that player owns from exile" (Oblivion Sower):
            // any face-up exiled card of that player's, however exiled.
            ChooseAct::OwnedExileToBattlefield => {
                let Some(that) = self.that_player_in(filter, ctx) else {
                    return Vec::new();
                };
                let f = crate::card::ObjFilter {
                    who: None,
                    that_player: None,
                    ..filter.clone()
                };
                self.players
                    .iter()
                    .flat_map(|ps| ps.exile.iter().copied())
                    .filter(|id| {
                        let o = &self.objects[*id];
                        !o.exiled_face_down()
                            && that.is_none_or(|t| o.owner == t)
                            && f.matches(
                                *id,
                                o.owner,
                                &self.zone_characteristics(*id, o),
                                Some(ctx.source),
                                Some(p),
                            )
                    })
                    .collect()
            }
            // "exile a card from an opponent's graveyard" (Deadly
            // Cover-Up): `who` is judged by the graveyard's owner.
            // "Exile up to one noncreature, nonland card from that
            // player's graveyard" (Hama, the Bloodbender): the graveyard of
            // the player the filter's `that_player` names, none if that
            // player is gone (an illegal target, CR 608.2b).
            ChooseAct::ExileFromAnyGraveyard
            | ChooseAct::AnyGraveyardToBattlefield
            | ChooseAct::AnyGraveyardToBattlefieldTapped => {
                let that = if filter.that_player.is_some() {
                    self.that_player_in(filter, ctx)
                } else {
                    Some(None)
                };
                self.players_in_game()
                    .filter(|q| match filter.who {
                        Some(crate::card::Who::Opponents) => *q != p,
                        Some(crate::card::Who::You) => *q == p,
                        _ => true,
                    })
                    .filter(|q| that.is_some_and(|t| t.is_none_or(|t| t == *q)))
                    .flat_map(|q| self.player(q).graveyard.iter().copied())
                    .filter(|id| {
                        let o = &self.objects[*id];
                        let c = self.zone_characteristics(*id, o);
                        let f = crate::card::ObjFilter {
                            who: None,
                            that_player: None,
                            ..filter.clone()
                        };
                        f.matches(*id, p, &c, Some(ctx.source), Some(p)) && self.status_ok(&f, *id)
                    })
                    .filter(|id| not_the_source(*id))
                    .collect()
            }
            // CR 404.2: the most recent matching cards first.
            ChooseAct::ExileTopOfGraveyard | ChooseAct::TopGraveyardToBattlefield => self
                .player(p)
                .graveyard
                .iter()
                .rev()
                .copied()
                .filter(|id| card_ok(*id))
                .collect(),
            // "a card you own ... from exile into your hand".
            ChooseAct::ExileToHand => self
                .players
                .iter()
                .flat_map(|ps| ps.exile.iter().copied())
                .filter(|id| {
                    let o = &self.objects[*id];
                    let c = self.zone_characteristics(*id, o);
                    o.owner == p
                        && filter.matches(*id, o.owner, &c, Some(ctx.source), Some(p))
                        && self.status_ok(filter, *id)
                })
                .collect(),
            // "a card an opponent owns from exile": any exile, judged by
            // the card's owner.
            ChooseAct::ExileToGraveyard | ChooseAct::ExileFaceUpToGraveyard => self
                .players
                .iter()
                .flat_map(|ps| ps.exile.iter().copied())
                .filter(|id| {
                    let o = &self.objects[*id];
                    if act == ChooseAct::ExileFaceUpToGraveyard && o.exiled_face_down() {
                        return false;
                    }
                    // "a card ... that player owns" (Memory Theft): the
                    // target player's, none if that target is gone.
                    if let Some(crate::card::ThatPlayer::Target(n)) = filter.that_player
                        && !matches!(ctx.targets.get(usize::from(n)),
                            Some(Target::Player(q)) if *q == o.owner)
                    {
                        return false;
                    }
                    let c = self.zone_characteristics(*id, o);
                    filter.matches(*id, o.owner, &c, Some(ctx.source), Some(p))
                        // "a card that has an Adventure" (Memory Theft).
                        && self.status_ok(filter, *id)
                })
                .collect(),
            // CR 603.2c: the batch's cards (not tokens), as printed.
            ChooseAct::FromBatch => self.this_way.as_ref().map_or_else(Vec::new, |log| {
                log.batch
                    .iter()
                    .copied()
                    .filter(|id| {
                        self.objects.get(*id).is_some_and(|o| {
                            o.kind != crate::state::ObjKind::Token
                                && !o.exiled_face_down()
                                && filter.matches(
                                    *id,
                                    o.owner,
                                    &self.zone_characteristics(*id, o),
                                    None,
                                    Some(p),
                                )
                        })
                    })
                    .collect()
            }),
            // CR 607.2a: "a creature card exiled with this land", judged
            // as a card for its owner ("you own").
            // "a creature card with mana value X exiled with Ashiok": the
            // mana value too (X filled in above).
            ChooseAct::ExiledWith | ChooseAct::ExiledWithRandom => self
                .exiled_by(ctx.source, ctx.lent)
                .filter(|id| {
                    let o = &self.objects[*id];
                    let c = self.zone_characteristics(*id, o);
                    filter.matches(*id, o.owner, &c, None, Some(p))
                        && (!filter.status.you_own || o.owner == p)
                        && filter
                            .mana_value
                            .is_none_or(|(cmp, n)| cmp.holds(self.mana_value(o), u32::from(n)))
                })
                .collect(),
            // "from among the milled cards": those still where they went, a
            // graveyard or, under Rest in Peace, exile (CR 400.7j, 701.17c).
            ChooseAct::MilledToHand
            | ChooseAct::MilledToBattlefield
            | ChooseAct::MilledToTop
            | ChooseAct::DiscardedToBattlefield
            | ChooseAct::DiscardedItToBattlefield
            | ChooseAct::DiscardedToExile => {
                let kind = if matches!(
                    act,
                    ChooseAct::DiscardedToBattlefield
                        | ChooseAct::DiscardedItToBattlefield
                        | ChooseAct::DiscardedToExile
                ) {
                    crate::card::ThisWay::Discarded
                } else {
                    crate::card::ThisWay::Milled
                };
                // "Exile the top ten cards of your library. Put all
                // artifact cards from among them onto the battlefield."
                // (Tezzeret, Master of the Bridge): with nothing milled,
                // the cards exiled this way, those still in exile.
                let exiled = act == ChooseAct::MilledToBattlefield
                    && self.this_way.as_ref().is_some_and(|log| {
                        !log.moved.iter().any(|m| m.is(kind))
                            && log.moved.iter().any(|m| m.is(crate::card::ThisWay::Exiled))
                    });
                let kind = if exiled {
                    crate::card::ThisWay::Exiled
                } else {
                    kind
                };
                // "put it from your graveyard onto the battlefield", "exile
                // it from your graveyard": not one that was exiled instead.
                let graveyard_only = matches!(
                    act,
                    ChooseAct::DiscardedItToBattlefield | ChooseAct::DiscardedToExile
                );
                self.this_way.as_ref().map_or_else(Vec::new, |log| {
                    log.moved
                        .iter()
                        .filter(|m| m.is(kind))
                        .map(|m| m.new)
                        .filter(|id| {
                            self.objects.get(*id).is_some_and(|o| {
                                o.zone == Zone::Exile && !graveyard_only
                                    || !exiled && o.zone == Zone::Graveyard
                            }) && card_ok(*id)
                        })
                        .collect()
                })
            }
        }
    }

    /// The card a resolving spell or ability comes from, for decisions
    /// that name it.
    /// The card whose `except` block a "copy ... except" effect reads: the
    /// one the resolving ability is printed on, also when another object
    /// has the ability (Conspicuous Snoop with Kiki-Jiki on top of the
    /// library, a Clone of Kiki-Jiki; CR 707.9a). For a spell, the face it
    /// shows if that is one of its card's faces (CR 712.8e), else its card.
    fn except_card(&self, ctx: &EffectCtx) -> Option<crate::card::CardRef> {
        if let Some(d) = ctx.counts
            && self.pool.get(d).copy_except.is_some()
        {
            return Some(d);
        }
        let source = ctx.source;
        let o = self
            .objects
            .get(source)
            .or_else(|| self.lki.get(&source).map(|l| &l.object))?;
        Some(if self.pool.get(o.card).faces.contains(&o.def) {
            o.def
        } else {
            o.card
        })
    }

    fn resolving_def(&self, ctx: &EffectCtx) -> crate::card::CardRef {
        self.objects
            .get(ctx.source)
            .map(|o| o.def)
            .or_else(|| self.lki.get(&ctx.source).map(|l| l.object.def))
            .expect("a resolving spell or its last known information exists")
    }

    /// `Effect::ThreePilesRandomSacrifice` (Whims of the Fates): each
    /// player from `first` in turn order builds a first pile (`choose
    /// "X"` each, `choose done`), then a second the same way; the rest are
    /// the third. Then a pile of each player's is chosen at random, and
    /// every permanent in those is sacrificed at once.
    #[cold]
    #[inline(never)]
    fn three_piles_random_sacrifice(&mut self, first: PlayerId) {
        let mut order: SmallVec<[PlayerId; 4]> = SmallVec::new();
        let mut p = first;
        for _ in 0..self.num_players() {
            if self.player(p).lost.is_none() {
                order.push(p);
            }
            p = self.next_player(p);
        }
        let mut doomed: Vec<ObjId> = Vec::new();
        for p in order {
            let mut rest: Vec<ObjId> = self.permanents_of(p).collect();
            let mut piles: [Vec<ObjId>; 3] = [Vec::new(), Vec::new(), Vec::new()];
            for pile in piles.iter_mut().take(2) {
                while !rest.is_empty() {
                    let mut options: Vec<Choice> = rest
                        .iter()
                        .map(|id| Choice::Target(Target::Object(*id)))
                        .collect();
                    options.push(Choice::Done);
                    let k = self.choose_mid(p, DecisionKind::ChooseCard, options);
                    if k >= rest.len() {
                        break;
                    }
                    pile.push(rest.remove(k));
                }
            }
            piles[2] = rest;
            let k = rand::Rng::random_range(&mut self.rng, 0..3usize);
            doomed.append(&mut piles[k]);
        }
        let together = self.begin_together(doomed.len());
        for id in doomed {
            if self
                .objects
                .get(id)
                .is_some_and(|o| o.zone == Zone::Battlefield)
            {
                self.sacrifice(id);
            }
        }
        self.end_together(together);
    }

    /// `Effect::Balance` (Restore Balance): for each step, the fewest
    /// any player has; each player in turn order from the active player
    /// chooses that many of theirs to keep (CR 608.2d; the ruling: each
    /// knows the choices before theirs), then the rest of every player's
    /// are sacrificed or discarded at the same time.
    #[cold]
    #[inline(never)]
    fn balance(&mut self, kinds: &[crate::card::BalanceKind]) {
        use crate::card::BalanceKind;
        let mut order: SmallVec<[PlayerId; 4]> = SmallVec::new();
        let mut p = self.active_player;
        for _ in 0..self.num_players() {
            if self.player(p).lost.is_none() {
                order.push(p);
            }
            p = self.next_player(p);
        }
        for kind in kinds {
            let of = |s: &Self, p: PlayerId| -> Vec<ObjId> {
                match kind {
                    BalanceKind::Hand => s.player(p).hand.clone().into_iter().collect(),
                    BalanceKind::Lands | BalanceKind::Creatures => s
                        .permanents_of(p)
                        .filter(|id| {
                            s.characteristics(*id).is_some_and(|c| {
                                if *kind == BalanceKind::Lands {
                                    c.is_land()
                                } else {
                                    c.is_creature()
                                }
                            })
                        })
                        .collect(),
                }
            };
            let Some(fewest) = order.iter().map(|p| of(self, *p).len()).min() else {
                return;
            };
            let mut gone: Vec<(PlayerId, ObjId)> = Vec::new();
            for &p in &order {
                let mut cands = of(self, p);
                let mut kept = 0;
                // Whatever is left once only enough to keep remains is
                // kept without asking.
                while kept < fewest {
                    if cands.len() <= fewest - kept {
                        cands.clear();
                        break;
                    }
                    let options: Vec<Choice> = cands
                        .iter()
                        .map(|c| match kind {
                            BalanceKind::Hand => Choice::Discard {
                                card: *c,
                                def: self.objects[*c].def,
                            },
                            _ => Choice::Sacrifice(*c),
                        })
                        .collect();
                    let k = if self.interchangeable(&cands) {
                        0
                    } else {
                        self.choose_mid(p, DecisionKind::ChooseCard, options)
                    };
                    cands.remove(k);
                    kept += 1;
                }
                gone.extend(cands.into_iter().map(|c| (p, c)));
            }
            let together = self.begin_together(gone.len());
            for (p, id) in gone {
                if !self.objects.contains_key(id) {
                    continue;
                }
                match kind {
                    BalanceKind::Hand => {
                        if self.objects[id].zone == Zone::Hand {
                            self.discard_card(p, id);
                        }
                    }
                    _ => {
                        if self.objects[id].zone == Zone::Battlefield {
                            self.sacrifice(id);
                        }
                    }
                }
            }
            self.end_together(together);
        }
    }

    /// `Effect::ReshufflePermanents` (Glimpse of Tomorrow): `p`'s
    /// permanents into their library, shuffled (CR 701.24); then that
    /// many cards from the top revealed, the non-Aura permanent cards put
    /// onto the battlefield together, then the Aura cards (each attached
    /// to what its owner chooses, CR 303.4f, or left where it is), then
    /// the rest on the bottom in a random order.
    #[cold]
    #[inline(never)]
    fn reshuffle_permanents(&mut self, p: PlayerId) {
        let ids: Vec<ObjId> = self
            .battlefield
            .iter()
            .copied()
            .filter(|id| self.objects[*id].owner == p)
            .collect();
        let n = ids.len();
        let together = self.begin_together(n);
        for id in ids {
            if self
                .objects
                .get(id)
                .is_some_and(|o| o.zone == Zone::Battlefield)
            {
                self.move_object(id, Zone::Library, true);
            }
        }
        self.end_together(together);
        self.shuffle_library(p);
        // Tokens among them count, but aren't cards to shuffle or reveal
        // (the ruling; CR 111.7).
        let revealed: Vec<ObjId> = self
            .player(p)
            .library
            .iter()
            .rev()
            .copied()
            .filter(|id| self.objects[*id].kind != ObjKind::Token)
            .take(n)
            .collect();
        for id in &revealed {
            let def = self.objects[*id].def;
            self.emit(Event::Revealed { obj: *id, def });
        }
        let in_library =
            |s: &Self, id: ObjId| s.objects.get(id).is_some_and(|o| o.zone == Zone::Library);
        let (auras, others): (Vec<ObjId>, Vec<ObjId>) = revealed
            .iter()
            .copied()
            .filter(|id| self.pool.get(self.objects[*id].def).is_permanent_card())
            .partition(|id| self.pool.get(self.objects[*id].def).is_aura());
        for group in [others, auras] {
            let together = self.begin_together(group.len());
            self.entering.extend(&group);
            for id in group {
                if in_library(self, id) {
                    self.put_onto_battlefield(id, p);
                }
            }
            self.end_together(together);
            // "then do the same for Aura cards": the others have entered,
            // and an Aura may enchant one of them (`entered_together`).
            if !self.held_keep {
                self.release_enters();
            }
        }
        let mut rest: Vec<ObjId> = revealed
            .into_iter()
            .filter(|id| in_library(self, *id))
            .collect();
        rand::seq::SliceRandom::shuffle(rest.as_mut_slice(), &mut self.rng);
        let lib = &mut self.player_mut(p).library;
        lib.retain(|id| !rest.contains(id));
        // The bottom of a library is its front.
        lib.splice(0..0, rest);
    }

    /// `Effect::Trickery` (Tibalt's Trickery) for the countered `spell`:
    /// its controller mills 1, 2, or 3 cards at random, then exiles cards
    /// from the top of their library until a nonland card with a name
    /// other than the spell's (as it last existed), which they may cast
    /// without paying its mana cost; the rest of the exiled cards go on
    /// the bottom of their library in a random order.
    #[cold]
    #[inline(never)]
    fn trickery(&mut self, spell: ObjId) {
        let obj = self
            .objects
            .get(spell)
            .or_else(|| self.lki.get(&spell).map(|l| &l.object));
        let Some(obj) = obj else {
            return;
        };
        let (p, countered) = (obj.controller, obj.def);
        let n = rand::Rng::random_range(&mut self.rng, 1..=3u32);
        self.mill(p, n);
        let mut exiled: Vec<ObjId> = Vec::new();
        let mut hit = None;
        while let Some(top) = self.player(p).library.last().copied() {
            self.own_event();
            let new = self.move_object(top, Zone::Exile, true);
            let d = self.pool.get(self.objects[new].def);
            if !d.is_land() && !self.pool.defs_share_name(self.objects[new].def, countered) {
                hit = Some((new, top));
                break;
            }
            exiled.push(new);
        }
        // The decision names the card as it was in the library, which
        // existed before the resolution began.
        if let Some((h, shown)) = hit {
            if self.offer_exile_cast_shown(h, AltCast::Free, p, shown) {
                self.if_uncast(h, crate::state::IfUncast::LibraryBottom);
            } else {
                exiled.push(h);
            }
        }
        self.rest_to_bottom(exiled);
    }

    /// `Effect::ChooseFor` (CR 608.2d): for each player in turn order from
    /// the active player, the chooser picks each slot's permanents among
    /// that player's; what was chosen and what could have been are
    /// remembered for "the rest" and "chosen this way".
    #[allow(clippy::too_many_lines)] // the players, then each slot's picks
    fn choose_for(&mut self, ctx: &mut EffectCtx, spec: &crate::card::ChooseFor) {
        let mut players: SmallVec<[Option<PlayerId>; 4]> = SmallVec::new();
        match spec.who {
            None => players.push(None),
            Some(r) => {
                let named: SmallVec<[PlayerId; 4]> = self
                    .recipients(ctx, r)
                    .into_iter()
                    .filter_map(|t| match t {
                        Target::Player(p) => Some(p),
                        Target::Object(_) => None,
                    })
                    .collect();
                // "Starting with you, each player chooses ..." (The Legend
                // of Yangchen): from the controller.
                let mut p = if spec.starting_with_you {
                    ctx.controller
                } else {
                    self.active_player
                };
                for _ in 0..self.num_players() {
                    if named.contains(&p) {
                        players.push(Some(p));
                    }
                    p = self.next_player(p);
                }
            }
        }
        let source = Some(ctx.source);
        let from_you = spec.starting_with_you;
        let mut chosen: Vec<(PlayerId, ObjId)> = Vec::new();
        let mut unchosen: Vec<ObjId> = Vec::new();
        // "unless they pay X life" (`ChooseFor::life_each`): what each
        // chooser owes, paid once every choice is made.
        let mut owed: SmallVec<[(PlayerId, i32); 2]> = SmallVec::new();
        let x = i32::try_from(ctx.x).unwrap_or(i32::MAX);
        for p in players {
            let chooser = match p {
                Some(p) if !spec.by_you => p,
                _ => ctx.controller,
            };
            // CR 119.4: no more than the chooser can pay; X of 0 is free.
            let afford: Option<usize> = (spec.life_each && x > 0).then(|| {
                if self.life_cant_change(chooser) {
                    0
                } else {
                    usize::try_from(self.player(chooser).life.max(0) / x).unwrap_or(0)
                }
            });
            // "from among permanents your opponents control": judged for
            // the controller, whoever chooses.
            let you = if from_you { ctx.controller } else { chooser };
            let fits = |s: &Self, f: &crate::card::ObjFilter, id: ObjId| {
                let ctl = s.objects[id].controller;
                s.characteristics(id)
                    .is_some_and(|c| f.matches(id, ctl, &c, source, Some(you)))
                    && s.status_ok(f, id)
            };
            let pool: Vec<ObjId> = self
                .battlefield
                .iter()
                .copied()
                .filter(|id| from_you || p.is_none_or(|p| self.objects[*id].controller == p))
                .filter(|id| match &spec.among {
                    Some(f) => fits(self, f, *id),
                    None => spec.slots.iter().any(|s| fits(self, &s.filter, *id)),
                })
                .collect();
            let mut picked: Vec<ObjId> = Vec::new();
            // "a different permanent for each slot, as many as can be"
            // (`ChooseFor::distinct`): the permanents each slot unit may
            // take, for the matchings below.
            let units: Vec<Vec<ObjId>> = if spec.distinct {
                spec.slots
                    .iter()
                    .flat_map(|s| {
                        let fit: Vec<ObjId> = pool
                            .iter()
                            .copied()
                            .filter(|id| fits(self, &s.filter, *id))
                            .collect();
                        std::iter::repeat_n(fit, usize::from(s.count))
                    })
                    .collect()
            } else {
                Vec::new()
            };
            let mut unit_base = 0usize;
            // "with total power 4 or less": the power chosen so far.
            let mut total = 0i32;
            let power =
                |s: &Self, id: ObjId| s.characteristics(id).map_or(0, |c| i32::from(c.power));
            for slot in &spec.slots {
                let mut cands: Vec<ObjId> = pool
                    .iter()
                    .copied()
                    .filter(|id| fits(self, &slot.filter, *id))
                    .collect();
                let base = unit_base;
                unit_base += usize::from(slot.count);
                for n in 0..usize::from(slot.count) {
                    if spec.distinct {
                        cands.retain(|c| !picked.contains(c));
                        // Only a choice that leaves the rest as fillable
                        // as they can be.
                        let u = base + n;
                        let best = max_matching(&units[u..], &picked);
                        cands.retain(|c| {
                            let mut without = picked.clone();
                            without.push(*c);
                            1 + max_matching(&units[u + 1..], &without) == best
                        });
                    }
                    if cands.is_empty() || afford.is_some_and(|a| picked.len() >= a) {
                        break;
                    }
                    // A candidate may be chosen if the negative powers
                    // still choosable could bring the total back within
                    // the limit; stopping needs the total within it.
                    let mut allowed = cands.clone();
                    let mut may_stop = spec.up_to;
                    if let Some(limit) = spec.total_power {
                        let neg: i32 = cands.iter().map(|c| power(self, *c).min(0)).sum();
                        allowed.retain(|c| {
                            let p = power(self, *c);
                            total + p + (neg - p.min(0)) <= limit
                        });
                        may_stop = total <= limit;
                        if allowed.is_empty() {
                            break;
                        }
                    }
                    let id = if !may_stop && allowed.len() == 1 {
                        allowed[0]
                    } else {
                        let mut options: Vec<Choice> =
                            allowed.iter().map(|id| Choice::Sacrifice(*id)).collect();
                        if may_stop {
                            options.push(Choice::Done);
                        }
                        let k = self.choose_mid(chooser, DecisionKind::ChooseCard, options.clone());
                        match options[k] {
                            Choice::Sacrifice(id) => id,
                            _ => break,
                        }
                    };
                    cands.retain(|c| *c != id);
                    if !picked.contains(&id) {
                        total += power(self, id);
                        picked.push(id);
                    }
                }
            }
            for id in &picked {
                // Two players may choose the same permanent: once.
                if from_you && chosen.iter().any(|(_, c)| c == id) {
                    continue;
                }
                chosen.push((p.unwrap_or(self.objects[*id].controller), *id));
            }
            if afford.is_some() && !picked.is_empty() {
                let n = i32::try_from(picked.len()).unwrap_or(i32::MAX);
                owed.push((chooser, n.saturating_mul(x)));
            }
            if !from_you {
                unchosen.extend(pool.into_iter().filter(|id| !picked.contains(id)));
            }
        }
        for (p, life) in owed {
            self.pay_life(p, life);
        }
        ctx.did = !chosen.is_empty();
        ctx.created = chosen.last().map(|(_, id)| *id);
        if let Some(log) = self.this_way.as_mut() {
            log.group = chosen.iter().map(|(_, id)| *id).collect();
            log.chosen = chosen;
            log.unchosen = unchosen;
        }
    }

    /// Whether the resolution has tapped `id` so far ("creatures tapped
    /// this way", `StatusQuals::tapped_this_way`).
    fn tapped_this_way(&self, id: ObjId) -> bool {
        self.this_way.as_ref().is_some_and(|l| {
            l.moved
                .iter()
                .any(|m| m.new == id && m.is(crate::card::ThisWay::Tapped))
        })
    }

    /// Whether `id` passes a group filter's relations to the last choice
    /// of the resolution (`StatusQuals::unchosen`, `shares_chosen`).
    fn chosen_ok(&self, f: &crate::card::ObjFilter, id: ObjId) -> bool {
        if f.status.tapped_this_way && !self.tapped_this_way(id) {
            return false;
        }
        if !f.status.unchosen && f.status.shares_chosen.is_none() {
            return true;
        }
        let chosen: &[(PlayerId, ObjId)] = self.this_way.as_ref().map_or(&[], |l| &l.chosen);
        if f.status.unchosen && chosen.iter().any(|(_, c)| *c == id) {
            return false;
        }
        if let Some(want) = f.status.shares_chosen {
            let ctl = self.objects[id].controller;
            let shares = self.characteristics(id).is_some_and(|c| {
                chosen.iter().filter(|(p, _)| *p == ctl).any(|(_, other)| {
                    self.characteristics(*other)
                        .is_some_and(|o| c.shares_creature_type(&o))
                })
            });
            if shares != want {
                return false;
            }
        }
        true
    }

    /// Bolster N (CR 701.39a): N +1/+1 counters on a creature the
    /// controller controls with the least toughness among them, chosen if
    /// several are tied.
    fn bolster(&mut self, ctx: &EffectCtx, n: u32) {
        let p = ctx.controller;
        let creatures: SmallVec<[(ObjId, i32); 8]> = self
            .permanents_of(p)
            .filter_map(|id| {
                self.characteristics(id)
                    .filter(crate::state::Characteristics::is_creature)
                    .map(|c| (id, c.toughness()))
            })
            .collect();
        let Some(least) = creatures.iter().map(|(_, t)| *t).min() else {
            return;
        };
        let tied: SmallVec<[ObjId; 4]> = creatures
            .iter()
            .filter(|(_, t)| *t == least)
            .map(|(id, _)| *id)
            .collect();
        let id = if tied.len() == 1 {
            tied[0]
        } else {
            let options = tied
                .iter()
                .map(|id| Choice::Target(Target::Object(*id)))
                .collect();
            tied[self.choose_mid(p, DecisionKind::ChooseCard, options)]
        };
        self.add_counters(id, CounterKind::PlusOnePlusOne, n);
    }

    /// Populate (CR 701.36a): a copy of a creature token the controller
    /// controls, chosen; with none, nothing (CR 701.36b).
    fn populate(&mut self, ctx: &mut EffectCtx) {
        let p = ctx.controller;
        ctx.earlier_tokens.append(&mut ctx.created_tokens);
        let tokens: SmallVec<[ObjId; 4]> = self
            .permanents_of(p)
            .filter(|id| {
                self.objects[*id].kind == ObjKind::Token
                    && self.characteristics(*id).is_some_and(|c| c.is_creature())
            })
            .collect();
        let of = match tokens.len() {
            0 => return,
            1 => tokens[0],
            _ => {
                let options = tokens
                    .iter()
                    .map(|id| Choice::Target(Target::Object(*id)))
                    .collect();
                tokens[self.choose_mid(p, DecisionKind::ChooseCard, options)]
            }
        };
        // CR 614.1a: token-creation replacement effects apply.
        let (def, was) = (self.objects[of].def, self.objects[of].except);
        let taker = self.token_taker(p);
        for (d, k) in self.copies_to_create(taker, def, was, 1) {
            for _ in 0..k {
                let new = if d == def {
                    self.create_token_copy(of, taker, None, false)
                } else {
                    self.create_token(d, taker)
                };
                if self.objects.contains_key(new) {
                    ctx.created = Some(new);
                    self.note_maker(new, ctx.source);
                    ctx.created_tokens.push(new);
                }
            }
        }
    }

    /// Fabricate N (CR 702.123a): N +1/+1 counters on the source if its
    /// controller wants them, it is still on the battlefield, and they can
    /// be put there (not under Solemnity), otherwise N Servos.
    fn fabricate(&mut self, ctx: &mut EffectCtx, n: u32, token: crate::card::CardRef) {
        let p = ctx.controller;
        let here = self
            .objects
            .get(ctx.source)
            .filter(|o| o.zone == Zone::Battlefield)
            .map(|o| o.def);
        if let Some(def) = here
            && !self.counters_denied(ctx.source, CounterKind::PlusOnePlusOne)
            && self.choose_mid(
                p,
                DecisionKind::YouMay { def },
                vec![Choice::Accept, Choice::Decline],
            ) == 0
        {
            self.add_counters(ctx.source, CounterKind::PlusOnePlusOne, n);
            return;
        }
        let taker = self.token_taker(p);
        for (d, k) in self.tokens_to_create(taker, token, n) {
            for _ in 0..k {
                let new = self.create_token(d, taker);
                if self.objects.contains_key(new) {
                    ctx.created = Some(new);
                }
            }
        }
    }

    /// Whether the controller can do `e` now, for `Effect::OneOf`: a
    /// choice needs something to choose; anything else can be done.
    pub(super) fn can_do(&self, ctx: &EffectCtx, e: &Effect) -> bool {
        match e {
            // "pay life equal to its power": only with that much life (CR
            // 119.4).
            Effect::Pay {
                life_count: Some(n),
                ..
            } => {
                let life = self.eval_num(*n, ctx);
                self.payable_life(ctx.controller) >= i32::try_from(life).unwrap_or(i32::MAX)
            }
            Effect::Pay { mana, life, .. } => {
                let p = ctx.controller;
                self.can_pay_beside(p, &mana.requirements(0), *life)
            }
            // CR 701.17b: nobody can choose to mill more cards than their
            // library has.
            Effect::Mill {
                who: crate::card::Recipient::You,
                count,
            } => self.player(ctx.controller).library.len() >= self.eval_num(*count, ctx) as usize,
            // CR 121.3: a player who can't draw cards can't choose to.
            Effect::DrawCards {
                who: crate::card::Recipient::You,
                count,
            } => !self.cant_draw_all(ctx.controller, self.eval_num(*count, ctx)),
            Effect::Waterbend(mana) => {
                let p = ctx.controller;
                let req = mana.requirements(0);
                let mut sources = self.sources_for(p, &req);
                sources.extend(self.waterbend_sources(p, req.generic, None));
                let ps = self.player(p);
                self.payable(p, &sources, &ps.mana_pool, &req, ps.life, None)
            }
            Effect::ChooseAct {
                act,
                filter,
                count,
                up_to,
            } => {
                *up_to
                    || *count == crate::card::Num::N(u32::MAX)
                    || self.act_candidates(ctx, *act, filter).len()
                        >= self.eval_num(*count, ctx) as usize
            }
            // "Sacrifice it unless you discard two cards" (Avatar of
            // Discord): one card in hand can't pay it.
            Effect::Discard {
                who: crate::card::Recipient::You,
                count,
            } => {
                let n = self.eval_num(*count, ctx) as usize;
                self.can_discard(ctx.controller, n.max(1))
            }
            Effect::HandToLibrary {
                who: crate::card::Recipient::You,
                ..
            } => !self.player(ctx.controller).hand.is_empty(),
            Effect::DiscardRandom {
                who: crate::card::Recipient::You,
                ..
            } => self.can_discard(ctx.controller, 1),
            Effect::Behold(b) => {
                self.behold_candidates(ctx.controller, b, ctx.source).len() >= b.n as usize
            }
            // "Put a plague counter on this artifact or remove a plague
            // counter from it": "You can't choose to remove a counter if
            // there isn't one there." (Plague Boiler's ruling; CR 608.2d).
            // "Remove all" takes one, as does "up to".
            Effect::RemoveCounters { kind, count, to } => {
                let n = if *count == crate::card::Num::N(crate::card::REMOVE_ALL) {
                    1
                } else {
                    self.eval_num(*count, ctx).max(1)
                };
                self.counters_there(ctx, *to, *kind, n)
            }
            Effect::RemoveCounterChosen { to, kind, .. } => {
                self.counters_there(ctx, *to, kind.unwrap_or(CounterKind::Any), 1)
            }
            Effect::RemoveAllCounters { to } => self.counters_there(ctx, *to, CounterKind::Any, 1),
            // "or unlock a locked door of a Room you control".
            Effect::Door {
                own: true,
                lock: false,
                ..
            } => self.permanents_of(ctx.controller).any(|id| {
                let def = self.objects[id].def;
                self.pool
                    .get(def)
                    .doors
                    .as_deref()
                    .is_some_and(|d| d.unlocked(def).contains(&false))
            }),
            _ => true,
        }
    }

    /// Whether one of `to` (a permanent, a suspended card, or the source
    /// in exile, as `remove_counters_effect` finds them) has `n` counters
    /// of `kind` to remove.
    fn counters_there(
        &self,
        ctx: &EffectCtx,
        to: crate::card::Recipient,
        kind: CounterKind,
        n: u32,
    ) -> bool {
        self.named_objects(ctx, to).is_none_or(|ids| {
            ids.into_iter().any(|id| {
                let o = &self.objects[id];
                (o.zone == Zone::Battlefield
                    || self.is_suspended(o)
                    || o.zone == Zone::Exile && id == ctx.source)
                    && o.counters(kind) >= n
            })
        })
    }

    /// The objects `r` names one by one, as `recipients` finds them, for a
    /// question asked before the effect happens; `None` for a group, which
    /// is found only as it is acted on.
    fn named_objects(&self, ctx: &EffectCtx, r: Recipient) -> Option<SmallVec<[ObjId; 2]>> {
        let target = |i: usize| match ctx.targets.get(i) {
            Some(Target::Object(id)) if ctx.legal.get(i).copied().unwrap_or(false) => Some(*id),
            _ => None,
        };
        let mut out: SmallVec<[ObjId; 2]> = match r {
            Recipient::Source => self.source_now(ctx).into_iter().collect(),
            Recipient::Target(i) => target(i).into_iter().collect(),
            Recipient::Targets(first, n) => (usize::from(first)..)
                .take(usize::from(n))
                .filter_map(target)
                .collect(),
            Recipient::CreatedObject => ctx.created.into_iter().collect(),
            Recipient::PutOntoBattlefieldThisWay => self
                .this_way
                .iter()
                .flat_map(|log| &log.moved)
                .filter(|m| m.is(crate::card::ThisWay::PutOntoBattlefield))
                .map(|m| m.new)
                .collect(),
            _ => return None,
        };
        out.retain(|id| self.objects.contains_key(*id));
        Some(out)
    }

    /// `p` discards `n` cards of their choice (CR 701.9), one at a time.
    /// The player a per-player effect is acting on (`ThisWayLog::acting`).
    pub(super) fn acting(&self) -> Option<PlayerId> {
        self.this_way.as_ref().and_then(|l| l.acting)
    }

    pub(super) fn set_acting(&mut self, p: Option<PlayerId>) {
        if let Some(l) = &mut self.this_way {
            l.acting = p;
        }
    }

    /// A per-player act begins: forget who the last one asked.
    fn begin_asking(&mut self) {
        if let Some(l) = &mut self.this_way {
            l.asked.clear();
            l.declined.clear();
        }
    }

    /// `p` was asked by a per-player act, and didn't (or couldn't) do it.
    fn note_asked(&mut self, p: PlayerId, declined: bool) {
        if let Some(l) = &mut self.this_way {
            l.asked.push(p);
            if declined {
                l.declined.push(p);
            }
        }
    }

    fn discard_n(&mut self, p: PlayerId, n: u32) {
        for card in self.discard_picks(p, n) {
            self.discard_card(p, card);
        }
    }

    /// The `n` cards (or the whole hand, if fewer) `p` chooses to discard,
    /// one at a time, before any is discarded: the cards are discarded at
    /// once (CR 701.9a).
    fn discard_picks(&mut self, p: PlayerId, n: u32) -> SmallVec<[ObjId; 2]> {
        let mut picks: SmallVec<[ObjId; 2]> = SmallVec::new();
        // Nothing is chosen for a discard that can't be made.
        if self.discard_barred(p) {
            return picks;
        }
        for _ in 0..n {
            let options: Vec<Choice> = self
                .player(p)
                .hand
                .iter()
                .filter(|id| !picks.contains(id) && !self.entering.contains(id))
                .map(|id| Choice::Discard {
                    card: *id,
                    def: self.objects[*id].def,
                })
                .collect();
            if options.is_empty() {
                break;
            }
            let k = self.choose_mid(p, DecisionKind::Discard, options.clone());
            if let Choice::Discard { card, .. } = options[k] {
                picks.push(card);
            }
        }
        picks
    }

    /// Whether a card the resolution put onto the battlefield matches `f`
    /// as the permanent it became, or as that last existed (CR 608.2h).
    fn put_matches(&self, ctx: &EffectCtx, id: ObjId, f: &crate::card::ObjFilter) -> bool {
        let here = self.objects.get(id);
        let Some(o) = here.or_else(|| self.lki.get(&id).map(|l| &l.object)) else {
            return false;
        };
        o.zone == Zone::Battlefield
            && self.characteristics_or_lki(id).is_some_and(|c| {
                f.matches(id, o.controller, &c, Some(ctx.source), Some(ctx.controller))
            })
            && match self.lki.get(&id) {
                Some(l) if here.is_none() => self.lki_status_ok(f, id, l),
                _ => self.status_ok(f, id),
            }
    }

    /// Whether an object the resolution moved matches `f`, as it last
    /// existed before moving (CR 608.2h).
    fn moved_matches(
        &self,
        ctx: &EffectCtx,
        m: &crate::state::Moved,
        f: &crate::card::ObjFilter,
    ) -> bool {
        // "Choose a color. ... For each card of the chosen color exiled
        // this way, ..." (Oona, Queen of the Fae): the resolution's choice.
        let chosen_filled;
        let f = if f.chosen {
            chosen_filled = self.chosen_filter_chain(f, ctx);
            &chosen_filled
        } else {
            f
        };
        // "the number of creatures tapped this way": tapped for a cost, it
        // stayed where it was, with no last known information.
        if m.is(crate::card::ThisWay::Tapped) && !self.lki.contains_key(&m.old) {
            return self.objects.get(m.old).is_some_and(|o| {
                self.characteristics(m.old).is_some_and(|c| {
                    f.matches(
                        m.old,
                        o.controller,
                        &c,
                        Some(ctx.source),
                        Some(ctx.controller),
                    )
                })
            });
        }
        // Each alternative on its own, with "token" (a status qualifier
        // `matches` leaves to the caller) judged as the object last
        // existed: "a permanent you controlled or a token".
        self.lki.get(&m.old).is_some_and(|l| {
            let mut alt = Some(f);
            while let Some(a) = alt {
                let one = crate::card::ObjFilter {
                    or: None,
                    ..a.clone()
                };
                if one.matches(
                    m.old,
                    l.object.controller,
                    &l.characteristics,
                    Some(ctx.source),
                    Some(ctx.controller),
                ) && one
                    .status
                    .token
                    .is_none_or(|t| (l.object.kind == crate::state::ObjKind::Token) == t)
                    // "If the sacrificed creature was suspected" (Agency
                    // Coroner): as it last existed (CR 701.60).
                    && one.status.suspected.is_none_or(|s| l.object.suspected() == s)
                    // "If the modified creature was sacrificed" (Lethal
                    // Throwdown): as it was sacrificed (CR 700.9).
                    && (!one.status.modified || m.modified)
                    // "a card with mana value 4 or greater", which
                    // `matches` leaves to the caller: its card's mana cost.
                    && (one.status.mana_value_x
                        || one.mana_value.is_none_or(|(cmp, n)| {
                            cmp.holds(
                                self.mana_value(&l.object),
                                u32::from(n),
                            )
                        }))
                    // "each card returned to your hand this way" (CR 108.3,
                    // Paradoxical Outcome): the card's owner.
                    && (!one.status.you_own || m.owner == ctx.controller)
                {
                    return true;
                }
                alt = a.or.as_deref();
            }
            false
        })
    }

    /// "If a creature card was exiled this way" (CR 608.2c): what the
    /// resolution, or the costs paid for it, did.
    /// Whether an `Effect::IfCondition`'s condition holds as it resolves.
    /// "you control a Villain with greater mana value than that
    /// creature": the target's mana value as it is or last existed.
    fn you_control_greater_mv(
        &self,
        ctx: &EffectCtx,
        filter: &crate::card::ObjFilter,
        target: u8,
    ) -> bool {
        let Some(Target::Object(t)) = ctx.targets.get(usize::from(target)).copied() else {
            return false;
        };
        let Some(tc) = self
            .objects
            .get(t)
            .or_else(|| self.lki.get(&t).map(|l| &l.object))
        else {
            return false;
        };
        let mv = self.mana_value(tc);
        let you = ctx.controller;
        self.permanents_of(you).any(|id| {
            self.characteristics(id).is_some_and(|c| {
                filter.matches(id, you, &c, Some(ctx.source), Some(you))
                    && self.mana_value(&self.objects[id]) > mv
            }) && self.status_ok(filter, id)
        })
    }

    /// "if you control a white permanent other than that creature or
    /// Sorin": a permanent of yours matching `filter` that isn't the
    /// `target`th target.
    fn you_control_other_than_target(
        &self,
        ctx: &EffectCtx,
        filter: &crate::card::ObjFilter,
        target: u8,
    ) -> bool {
        let t = match ctx.targets.get(usize::from(target)) {
            Some(Target::Object(t)) => Some(*t),
            _ => None,
        };
        let you = ctx.controller;
        self.permanents_of(you).any(|id| {
            Some(id) != t
                && self
                    .characteristics(id)
                    .is_some_and(|c| filter.matches(id, you, &c, Some(ctx.source), Some(you)))
                && self.status_ok(filter, id)
        })
    }

    /// "If another creature died this turn": a creature matching `filter`
    /// died this turn that isn't the `target`th target (Chain
    /// Assassination: the destroyed target doesn't count, CR 700.4).
    fn died_other_than_target(
        &self,
        ctx: &EffectCtx,
        filter: &crate::card::ObjFilter,
        target: u8,
    ) -> bool {
        let t = match ctx.targets.get(usize::from(target)) {
            Some(Target::Object(t)) => Some(*t),
            _ => None,
        };
        self.died_this_turn.iter().any(|(id, controller, ch, _)| {
            Some(*id) != t && filter.matches(*id, *controller, ch, None, Some(ctx.controller))
        })
    }

    /// "if its controller has three or more poison counters": the
    /// controller of the `n`th target, as it is or last existed.
    fn target_controller_poison(&self, ctx: &EffectCtx, n: u8, at_least: u32) -> bool {
        match ctx.targets.get(usize::from(n)) {
            Some(Target::Object(id)) => self
                .objects
                .get(*id)
                .map(|o| o.controller)
                .or_else(|| self.lki.get(id).map(|l| l.object.controller))
                .is_some_and(|p| self.player(p).poison >= at_least),
            _ => false,
        }
    }

    /// Whether a triggered ability about to trigger meets its intervening
    /// "if" (`Condition::LeadingIf`, CR 603.4): its one `IfCondition`, or
    /// check of the triggering object, judged as the ability would judge it
    /// resolving now.
    #[cold]
    #[inline(never)]
    pub(super) fn leading_if_holds(&self, t: &crate::state::PendingTrigger) -> bool {
        let sa = &t.ability;
        let AbilityDef::Triggered(tr) = self.pool.ability(sa.ability) else {
            return true;
        };
        if tr.condition != Some(crate::card::Condition::LeadingIf) {
            return true;
        }
        let ctx = EffectCtx {
            trigger_obj: sa.trigger_obj,
            trigger_player: sa.trigger_player,
            trigger_amount: sa.trigger_amount,
            // A reflexive ability's "that token", as `resolve_ability`.
            created: if tr.trigger == crate::card::TriggerSpec::Reflexive {
                sa.trigger_obj
            } else {
                None
            },
            counts: self.pool.counts_owner(sa.ability),
            ..EffectCtx::new(sa.source, t.controller)
        };
        match tr.effects.as_slice() {
            [Effect::IfCondition(cond, _)] => self.if_condition_holds(&ctx, *cond),
            [
                Effect::IfTarget {
                    n: n @ crate::card::IF_TRIGGER_OBJ,
                    filter,
                    negated,
                    last_known,
                    ..
                },
            ] => self.nth_target_matches(&ctx, *n, filter, *last_known) != *negated,
            // "if you haven't played it" (Grinning Totem).
            [
                Effect::Procedure {
                    what: crate::card::Procedure::UnplayedToGraveyard,
                    ..
                },
            ] => self
                .exiled_by(sa.source, self.lent(sa.source, sa.ability))
                .any(|c| self.is_in(c, Zone::Exile)),
            _ => true,
        }
    }

    #[allow(clippy::too_many_lines)] // one arm per condition judged with targets
    fn if_condition_holds(&self, ctx: &EffectCtx, cond: u16) -> bool {
        let c = self.pool.condition(cond).clone();
        // CR 701.38: "If death gets more votes", the tally of this
        // resolution's vote.
        match c {
            crate::card::StaticCondition::MoreVotes { index, ties } => match &ctx.chosen {
                Chosen::Votes(v) => {
                    let mine = v.get(usize::from(index)).copied().unwrap_or(0);
                    let best = v
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| *i != usize::from(index))
                        .map(|(_, n)| *n)
                        .max()
                        .unwrap_or(0);
                    mine > best || (ties && mine == best)
                }
                _ => false,
            },
            crate::card::StaticCondition::YouControlGreaterMv { filter, target } => {
                self.you_control_greater_mv(ctx, &filter, target)
            }
            crate::card::StaticCondition::YouControlOtherThanTarget { filter, target } => {
                self.you_control_other_than_target(ctx, &filter, target)
            }
            crate::card::StaticCondition::DiedOtherThanTarget { filter, target } => {
                self.died_other_than_target(ctx, &filter, target)
            }
            crate::card::StaticCondition::TargetControllerPoison { n, at_least } => {
                self.target_controller_poison(ctx, n, at_least)
            }
            // "If they lost life this turn": the targeted player.
            crate::card::StaticCondition::WonClash => ctx.trigger_amount > 0,
            crate::card::StaticCondition::ExploitedThat => ctx
                .trigger_obj
                .is_some_and(|t| self.exploited.contains(&(ctx.source, t))),
            crate::card::StaticCondition::ThatLostLife => ctx
                .targets
                .iter()
                .find_map(|t| match t {
                    Target::Player(p) => Some(*p),
                    Target::Object(_) => None,
                })
                .is_some_and(|p| self.tallied(crate::card::TurnEvent::LifeLost, p) > 0),
            // "if any of those cards remain exiled" (Glimpse the
            // Impossible): the delayed ability's remembered group.
            // "If target player has fewer than nine poison counters"
            // (Vraska, Betrayal's Sting): the resolution's target.
            crate::card::StaticCondition::CountAtLeast(e, n)
                if *e == crate::card::CountExpr::ThoseStillExiled
                    || matches!(*e, crate::card::CountExpr::TargetPoison(_)) =>
            {
                self.eval_count(&e, ctx) >= n
            }
            crate::card::StaticCondition::Not(inner)
                if matches!(&*inner, crate::card::StaticCondition::CountAtLeast(e, _)
                    if matches!(**e, crate::card::CountExpr::TargetPoison(_))) =>
            {
                let crate::card::StaticCondition::CountAtLeast(e, n) = *inner else {
                    unreachable!()
                };
                self.eval_count(&e, ctx) < n
            }
            // "If X is 10 or more": the resolution's X (CR 107.3).
            crate::card::StaticCondition::XIs { n, at_least } => {
                if at_least {
                    ctx.x >= n
                } else {
                    ctx.x <= n
                }
            }
            // "remove all flood counters from this enchantment. If no
            // counters were removed this way, ..." (Bounty of the Luxa):
            // the number removed is the resolution's X.
            crate::card::StaticCondition::Not(inner)
                if matches!(&*inner, crate::card::StaticCondition::CountAtLeast(e, _)
                    if **e == crate::card::CountExpr::X) =>
            {
                let crate::card::StaticCondition::CountAtLeast(_, n) = *inner else {
                    unreachable!()
                };
                ctx.x < n
            }
            // "Prevent all damage that would be dealt to it this turn. If
            // it's renowned, untap it." (Enshrouding Mist): a spell is never
            // renowned; its target creature is.
            crate::card::StaticCondition::SourceRenowned
                if self
                    .objects
                    .get(ctx.source)
                    .is_some_and(|o| o.zone == Zone::Stack && o.ability.is_none()) =>
            {
                ctx.targets.iter().any(|t| match t {
                    Target::Object(id) => self
                        .objects
                        .get(*id)
                        .is_some_and(|o| o.zone == Zone::Battlefield && o.renowned()),
                    Target::Player(_) => false,
                })
            }
            // "Counter target spell if no mana was spent to cast it."
            // (Nix): in a spell, the target spell's.
            crate::card::StaticCondition::ThatNoneSpent { .. } if ctx.trigger_obj.is_none() => {
                let spell = ctx.targets.iter().find_map(|t| match t {
                    Target::Object(id)
                        if self.objects.get(*id).is_some_and(|o| o.zone == Zone::Stack) =>
                    {
                        Some(*id)
                    }
                    _ => None,
                });
                spell.is_some_and(|s| {
                    self.condition_about(&c, ctx.controller, ctx.source, Some(s), None)
                })
            }
            // "Counter target spell if you control more creatures than
            // that spell's controller" (Unified Will), "if that player or
            // that planeswalker's controller has more life than you"
            // (Pulse of the Forge): the targeted player, else the
            // controller of the first object target, as it last existed.
            // "target creature an opponent controls gets -2/-2 until end of
            // turn if that opponent controls no other creatures" (Skulking
            // Killer): the target's controller, as it last existed.
            crate::card::StaticCondition::TargetControllerNoOtherCreatures => {
                let Some(id) = ctx.targets.iter().find_map(|t| match t {
                    Target::Object(id) => Some(*id),
                    Target::Player(_) => None,
                }) else {
                    return false;
                };
                let Some(ctl) = self
                    .objects
                    .get(id)
                    .map(|o| o.controller)
                    .or_else(|| self.lki.get(&id).map(|l| l.object.controller))
                else {
                    return false;
                };
                !self.battlefield.iter().any(|other| {
                    *other != id
                        && self.objects[*other].controller == ctl
                        && self
                            .characteristics(*other)
                            .is_some_and(|c| c.is_creature())
                })
            }
            // "Choose target opponent. If they control fewer lands than
            // you" (Waking the Trolls, a chapter ability): the target.
            crate::card::StaticCondition::ThatFewerLands => {
                let that = ctx
                    .targets
                    .iter()
                    .find_map(|t| match t {
                        Target::Player(p) => Some(*p),
                        Target::Object(_) => None,
                    })
                    .or(ctx.trigger_player);
                self.condition_about(&c, ctx.controller, ctx.source, ctx.trigger_obj, that)
            }
            // "Choose an opponent. If that player has more cards in hand
            // than you" (Slithermuse): the player chosen as it resolves.
            crate::card::StaticCondition::ThatCompared { .. } if ctx.chosen.player().is_some() => {
                let that = ctx.chosen.player();
                self.condition_about(&c, ctx.controller, ctx.source, ctx.trigger_obj, that)
            }
            crate::card::StaticCondition::ThatCompared { .. } if ctx.trigger_player.is_none() => {
                let that = ctx.targets.iter().find_map(|t| match t {
                    Target::Player(p) => Some(*p),
                    Target::Object(_) => None,
                });
                let that = that.or_else(|| {
                    ctx.targets.iter().find_map(|t| match t {
                        Target::Object(id) => self
                            .objects
                            .get(*id)
                            .map(|o| o.controller)
                            .or_else(|| self.lki.get(id).map(|l| l.object.controller)),
                        Target::Player(_) => None,
                    })
                });
                self.condition_about(&c, ctx.controller, ctx.source, ctx.trigger_obj, that)
            }
            // "Return that card to the battlefield under its owner's
            // control. If it entered under your control, ..." (Phelia,
            // Exuberant Shepherd; Hallowed Respite): what this resolution
            // returned. A card that left exile on its own before then is a
            // new object (CR 400.7), which didn't enter this way.
            crate::card::StaticCondition::ItEnteredUnderYourControl => ctx
                .created
                .and_then(|id| self.objects.get(id))
                .is_some_and(|o| o.zone == Zone::Battlefield && o.controller == ctx.controller),
            // "Then if that player has more cards in hand than
            // you": the player the ability triggered for, else the
            // spell's targeted player.
            _ => {
                let that = ctx.trigger_player.or_else(|| {
                    ctx.targets.iter().find_map(|t| match t {
                        Target::Player(p) => Some(*p),
                        Target::Object(_) => None,
                    })
                });
                self.condition_about(&c, ctx.controller, ctx.source, ctx.trigger_obj, that)
            }
        }
    }

    /// Whether an `Effect::Instead` or `Effect::IfAny` check holds as it
    /// resolves (CR 608.2c).
    fn effect_cond_holds(&self, ctx: &EffectCtx, cond: &EffectCond) -> bool {
        match cond {
            EffectCond::Kicked => self.was_kicked(ctx.source),
            EffectCond::Static(i) => match self.pool.condition(*i) {
                crate::card::StaticCondition::YouControlGreaterMv { filter, target } => {
                    self.you_control_greater_mv(ctx, filter, *target)
                }
                crate::card::StaticCondition::YouControlOtherThanTarget { filter, target } => {
                    self.you_control_other_than_target(ctx, filter, *target)
                }
                crate::card::StaticCondition::DiedOtherThanTarget { filter, target } => {
                    self.died_other_than_target(ctx, filter, *target)
                }
                // "if its controller has three or more poison counters":
                // the target's controller, as it last existed once it has
                // left the battlefield or the stack.
                crate::card::StaticCondition::TargetControllerPoison { n, at_least } => {
                    self.target_controller_poison(ctx, *n, *at_least)
                }
                // "If X is 10 or more, instead ...": the
                // resolution's X (CR 107.3).
                crate::card::StaticCondition::XIs { n, at_least } => {
                    if *at_least {
                        ctx.x >= *n
                    } else {
                        ctx.x <= *n
                    }
                }
                c => {
                    let c = c.clone();
                    self.condition_for(&c, ctx.controller, ctx.source, ctx.trigger_obj)
                }
            },
            EffectCond::Target { n, filter } => self.nth_target_matches(ctx, *n, filter, false),
            EffectCond::ThisWay(c) => self.this_way_holds(ctx, c),
            EffectCond::Did | EffectCond::WonClash => ctx.did,
            EffectCond::DamageSource(f) => ctx
                .trigger_other
                .is_some_and(|src| self.source_matches(f, src, ctx.source, ctx.controller)),
        }
    }

    /// A permanent the resolution dealt damage matches a "dealt damage
    /// this way" check's filter, as it is or last existed (CR 608.2h).
    fn damaged_matches(&self, ctx: &EffectCtx, cond: &crate::card::ThisWayCond, id: ObjId) -> bool {
        self.damaged_is(ctx, cond.filter.as_deref(), id)
    }

    fn damaged_is(
        &self,
        ctx: &EffectCtx,
        filter: Option<&crate::card::ObjFilter>,
        id: ObjId,
    ) -> bool {
        filter.is_none_or(|f| {
            let controller = self
                .objects
                .get(id)
                .map(|o| o.controller)
                .or_else(|| self.lki.get(&id).map(|l| l.object.controller));
            controller.is_some_and(|c| {
                self.characteristics_or_lki(id)
                    .is_some_and(|ch| f.matches(id, c, &ch, Some(ctx.source), Some(ctx.controller)))
            })
        })
    }

    #[allow(clippy::too_many_lines)] // one arm per kind of check
    pub(super) fn this_way_holds(&self, ctx: &EffectCtx, cond: &crate::card::ThisWayCond) -> bool {
        // "That player reveals their hand. If a card with the chosen name
        // is revealed this way, ..." (Isperia the Inscrutable): the cards
        // the resolution revealed where they are (CR 701.20a), not moved.
        if cond.verb == crate::card::ThisWay::Revealed
            && !cond.negated
            && !ctx.revealed.is_empty()
            && self.eval_count(
                &crate::card::CountExpr::ThisWay(
                    crate::card::ThisWay::Revealed,
                    cond.filter.as_deref().cloned(),
                ),
                ctx,
            ) >= u32::from(cond.at_least.max(1))
        {
            return true;
        }
        // "If you didn't put a card into your hand this way" (no filter,
        // negated): nothing moved so.
        let nothing = cond.negated && cond.filter.is_none();
        let Some(log) = &self.this_way else {
            return nothing;
        };
        // "If you exiled a card this way" (Ardyn, the Usurper): the
        // ability's controller exiled it, whoever owns it; "if you
        // discarded" is about the cards you owned.
        let by_you = cond.by_you && cond.verb != crate::card::ThisWay::Exiled;
        // "If a Dragon is dealt damage this way, destroy it.", "If a player
        // is dealt damage this way, they discard a card.": not zone
        // changes; a permanent as it is or last existed (CR 608.2h).
        match cond.verb {
            crate::card::ThisWay::DamagedPlayer => {
                // "If this creature deals damage to you this way" (Minion
                // of Leshrac): not if it was redirected to another player.
                let any = if cond.by_you {
                    log.damaged_players.contains(&ctx.controller)
                } else {
                    !log.damaged_players.is_empty()
                };
                return any != cond.negated;
            }
            crate::card::ThisWay::Searched => return log.searched != cond.negated,
            // Fold into Aether: the counter removed it from the stack.
            crate::card::ThisWay::Countered => return (log.countered > 0) != cond.negated,
            // "When one or more Equipment become attached to that creature
            // this way": an Aura or Equipment the resolution attached,
            // matching the filter as it is.
            crate::card::ThisWay::Attached => {
                let any = log
                    .attached
                    .iter()
                    .any(|(obj, _)| self.damaged_matches(ctx, cond, *obj));
                return any != cond.negated;
            }
            crate::card::ThisWay::Damaged | crate::card::ThisWay::ExcessDamaged => {
                // "When excess damage is dealt to the creature an opponent
                // controls this way" (CR 120.4a).
                let ids = if cond.verb == crate::card::ThisWay::Damaged {
                    &log.damaged
                } else {
                    &log.excess_to
                };
                let any = ids.iter().any(|id| self.damaged_matches(ctx, cond, *id));
                return any != cond.negated;
            }
            _ => {}
        }
        if nothing {
            return !log
                .moved
                .iter()
                .any(|m| m.is(cond.verb) && (!by_you || m.owner == ctx.controller));
        }
        // "If two nonland cards that share a color were milled this way"
        // (Sphinx's Tutelage): among those matching the filter.
        if cond.shared_color {
            let colors: SmallVec<[crate::mana::ColorSet; 4]> = log
                .moved
                .iter()
                .filter(|m| m.is(cond.verb) && (!by_you || m.owner == ctx.controller))
                .filter(|m| {
                    cond.filter
                        .as_ref()
                        .is_none_or(|f| self.moved_matches(ctx, m, &self.chosen_filter(f, ctx)))
                })
                .filter_map(|m| {
                    self.characteristics_or_lki(m.new)
                        .or_else(|| self.characteristics_or_lki(m.old))
                        .map(|c| c.colors)
                })
                .collect();
            let shared = colors
                .iter()
                .enumerate()
                .any(|(i, a)| colors[i + 1..].iter().any(|b| a.intersects(*b)));
            return shared != cond.negated;
        }
        // "If the last card exiled isn't a land card" (Rally the Horde).
        if cond.last {
            return log
                .moved
                .iter()
                .rev()
                .find(|m| m.is(cond.verb) && (!by_you || m.owner == ctx.controller))
                .is_some_and(|m| {
                    cond.filter
                        .as_ref()
                        .is_none_or(|f| self.moved_matches(ctx, m, &self.chosen_filter(f, ctx)))
                        != cond.negated
                });
        }
        // "If two or more of those cards have the same name" (Scalpelexis).
        if cond.shared_name {
            let names: SmallVec<[crate::card::NameId; 4]> = log
                .moved
                .iter()
                .filter(|m| m.is(cond.verb) && (!by_you || m.owner == ctx.controller))
                .filter_map(|m| {
                    self.characteristics_or_lki(m.new)
                        .or_else(|| self.characteristics_or_lki(m.old))
                        .map(|c| c.name)
                })
                .collect();
            let shared = names
                .iter()
                .enumerate()
                .any(|(i, a)| names[i + 1..].iter().any(|b| self.pool.shares_name(*a, *b)));
            return shared != cond.negated;
        }
        if cond.shared_type {
            let types: SmallVec<[crate::card::TypeSet; 4]> = log
                .moved
                .iter()
                .filter(|m| m.is(cond.verb) && (!by_you || m.owner == ctx.controller))
                .filter_map(|m| {
                    self.characteristics_or_lki(m.new)
                        .or_else(|| self.characteristics_or_lki(m.old))
                        .map(|c| c.types)
                })
                .collect();
            let shared = types
                .iter()
                .enumerate()
                .any(|(i, a)| types[i + 1..].iter().any(|b| a.intersects(*b)));
            return shared != cond.negated;
        }
        let fits = |m: &crate::state::Moved| {
            m.is(cond.verb)
                && !m.component()
                && (!by_you || m.owner == ctx.controller)
                && cond
                    .filter
                    .as_ref()
                    // "a card with mana value less than or equal to the
                    // amount of life you gained this turn" (Enlightened
                    // Confidant): a bound by a count is filled in.
                    .is_none_or(|f| {
                        let f = self.chosen_filter(f, ctx);
                        let matches = if cond.as_put {
                            self.put_matches(ctx, m.new, &f)
                        } else {
                            self.moved_matches(ctx, m, &f)
                        };
                        matches != cond.negated
                    })
        };
        // "If you exiled four or more cards this way" (Portent of
        // Calamity): that many at least.
        if cond.at_least > 1 {
            return log.moved.iter().filter(|m| fits(m)).count() >= usize::from(cond.at_least);
        }
        log.moved.iter().any(fits)
    }

    /// Cards in `players`' graveyards matching `f` (all with none), judged
    /// for `you`.
    /// The greatest power among `you`'s graveyard cards matching `f`
    /// (printed power, CR 208.3), 0 with none.
    pub(crate) fn greatest_power_in_graveyard(
        &self,
        you: PlayerId,
        f: &crate::card::ObjFilter,
    ) -> i32 {
        self.player(you)
            .graveyard
            .iter()
            .filter_map(|id| {
                let o = &self.objects[*id];
                let c = self.zone_characteristics(*id, o);
                (f.matches(*id, o.owner, &c, None, Some(you)) && self.status_ok(f, *id))
                    .then(|| c.power())
            })
            .max()
            .unwrap_or(0)
    }

    /// "the greatest mana value among cards in your graveyard", all or
    /// matching the filter; 0 with none.
    pub(crate) fn greatest_mana_value_in_graveyard(
        &self,
        you: PlayerId,
        f: Option<&crate::card::ObjFilter>,
    ) -> u32 {
        self.player(you)
            .graveyard
            .iter()
            .filter_map(|id| {
                let o = &self.objects[*id];
                let c = self.zone_characteristics(*id, o);
                f.is_none_or(|f| {
                    f.matches(*id, o.owner, &c, None, Some(you)) && self.status_ok(f, *id)
                })
                .then(|| self.mana_value(o))
            })
            .max()
            .unwrap_or(0)
    }

    fn graveyard_count(
        &self,
        players: &[PlayerId],
        f: Option<&crate::card::ObjFilter>,
        you: PlayerId,
    ) -> usize {
        players
            .iter()
            .flat_map(|p| self.player(*p).graveyard.iter())
            .filter(|id| {
                f.is_none_or(|f| {
                    let o = &self.objects[**id];
                    let c = self.zone_characteristics(**id, o);
                    (f.matches(**id, o.owner, &c, None, Some(you))
                        || self.graveyard_alias_matches(f, o, &c, **id, you))
                        && self.status_ok(f, **id)
                })
            })
            .count()
    }

    /// "Effects from spells named Flame Burst count it as a card named
    /// Flame Burst" (Pardic Firecat): a graveyard card whose card names
    /// the filter's "named ~" (filled in with the counting spell) matches
    /// the rest of the filter.
    fn graveyard_alias_matches(
        &self,
        f: &crate::card::ObjFilter,
        o: &crate::state::GameObject,
        c: &crate::state::Characteristics,
        id: ObjId,
        you: PlayerId,
    ) -> bool {
        let Some((named, true)) = f.named else {
            return false;
        };
        let Some(alias) = &self.pool.get(o.def).graveyard_alias else {
            return false;
        };
        if *alias != self.pool.name_text(named) {
            return false;
        }
        let mut rest = f.clone();
        rest.set_named(None, &self.pool);
        rest.matches(id, o.owner, c, None, Some(you))
    }

    /// A split card's half with aftermath (CR 702.127a), by its index
    /// among the card's faces.
    pub(super) fn aftermath_index(&self, card: ObjId) -> Option<u8> {
        let d = self.pool.get(self.objects.get(card)?.def);
        if d.layout != Layout::Split || !d.keywords.contains(Keyword::Aftermath) {
            return None;
        }
        d.faces
            .iter()
            .position(|f| self.pool.get(*f).keywords.contains(Keyword::Aftermath))
            .and_then(|i| u8::try_from(i).ok())
    }

    /// The definition of that half.
    pub(super) fn aftermath_face(&self, card: ObjId) -> Option<crate::card::CardRef> {
        let i = self.aftermath_index(card)?;
        self.pool
            .get(self.objects[card].def)
            .faces
            .get(usize::from(i))
            .copied()
    }

    /// The land face a `CastFace` choice plays (a modal double-faced
    /// card's, CR 712.12), if it is one.
    pub(crate) fn land_face(&self, card: ObjId, face: u8) -> Option<crate::card::CardRef> {
        let o = self.objects.get(card)?;
        let f = *self.pool.get(o.def).faces.get(usize::from(face))?;
        (o.zone != Zone::Battlefield && self.pool.get(f).is_land()).then_some(f)
    }

    /// The back face of the modal double-faced card `card`, if it is a
    /// land: what lets a player play a land from among some cards covers
    /// a card with either face a land (Crucible of Worlds and Malakir
    /// Rebirth; CR 712.12 and the ruling).
    pub(super) fn land_back(&self, card: ObjId) -> Option<crate::card::CardRef> {
        let o = self.objects.get(card)?;
        (self.pool.get(o.def).layout == Layout::ModalDfc)
            .then(|| self.land_face(card, 0))
            .flatten()
    }

    /// Offer `card`'s land faces as land plays: the front, and the back of
    /// a modal double-faced card.
    pub(super) fn land_plays_of(&self, card: ObjId, options: &mut Vec<Choice>) {
        let front = self
            .pool
            .get(self.objects[card].def)
            .is_land()
            .then_some(Choice::PlayLand(card));
        let back = self
            .land_back(card)
            .map(|_| Choice::CastFace { card, face: 0 });
        for c in front.into_iter().chain(back) {
            if !options.contains(&c) {
                options.push(c);
            }
        }
    }

    /// Whether `def` has a prepare spell (CR 722.2a).
    pub(super) fn has_prepare_spell(&self, def: crate::card::CardRef) -> bool {
        let d = self.pool.get(def);
        d.layout == Layout::Prepare && !d.faces.is_empty()
    }

    /// The prepare spell a prepared permanent's copy has (CR 722.3c): the
    /// one it became prepared with (`GameState::prepared_spells`), none if
    /// it phased in prepared without one; for a permanent that isn't
    /// prepared, its copiable values' own, else (it has since become a copy
    /// of something without one) its card's.
    pub fn prepare_spell(&self, id: ObjId) -> Option<crate::card::CardRef> {
        let o = &self.objects[id];
        if o.prepared() {
            let entry = self.prepared_spells.iter().find(|(p, _)| *p == id);
            return entry.map(|(_, f)| *f);
        }
        [o.def, o.card]
            .into_iter()
            .find(|d| self.has_prepare_spell(*d))
            .map(|d| self.pool.get(d).faces[0])
    }

    /// Records the prepare spell `id` has as it becomes prepared
    /// (`GameState::prepared_spells`).
    pub(super) fn note_prepared(&mut self, id: ObjId) {
        let objects = &self.objects;
        self.prepared_spells.retain(|(p, _)| {
            *p != id
                && objects
                    .get(*p)
                    .is_some_and(|o| o.zone == Zone::Battlefield && o.prepared())
        });
        let d = self.pool.get(self.objects[id].def);
        if d.layout == Layout::Prepare
            && let Some(f) = d.faces.first()
        {
            self.prepared_spells.push((id, *f));
        }
    }

    #[cold]
    #[inline(never)]
    fn unlock_options(&self, p: PlayerId, sources: &Sources, options: &mut Vec<Choice>) {
        for id in self.permanents_of(p) {
            let def = self.objects[id].def;
            let Some(doors) = self.pool.get(def).doors.as_deref() else {
                continue;
            };
            let unlocked = doors.unlocked(def);
            for door in 0..2u8 {
                if unlocked[usize::from(door)] {
                    continue;
                }
                let cost = &self.pool.get(doors.half(door)).mana_cost;
                let ways = crate::card::SpendWays(crate::card::SpendWays::UNLOCK);
                if self.payable_for(p, sources, &self.unlock_cost(p, cost), Spend::Special(ways)) {
                    options.push(Choice::Unlock { obj: id, door });
                }
            }
        }
    }

    #[cold]
    #[inline(never)]
    fn search_ban_options(&self, p: PlayerId, sources: &Sources, options: &mut Vec<Choice>) {
        for (src, pay) in self.search_bans_payable(p) {
            let cost = crate::mana::ManaCost::generic(pay);
            let ways = crate::card::SpendWays::default();
            if self.payable_for(p, sources, &cost.requirements(0), Spend::Special(ways)) {
                options.push(Choice::IgnoreSearchBan(src));
            }
        }
    }

    #[cold]
    #[inline(never)]
    fn face_up_options(&self, p: PlayerId, sources: &Sources, options: &mut Vec<Choice>) {
        for id in self.permanents_of(p) {
            let o = &self.objects[id];
            if !self.pool.is_face_down(o.def) || self.face_up_banned(id) {
                continue;
            }
            let payable = |c: Cost| self.face_up_payable(p, id, &c, sources);
            // The mana cost first: whether the morph cost is there may take
            // a look at the permanent face up.
            if self.face_up_mana_cost(id).is_some_and(payable)
                || self.face_up_cost(id).is_some_and(payable)
            {
                options.push(Choice::TurnFaceUp(id));
            }
        }
    }

    /// "Suspend X—{X}{G}{G}. X can't be 0." (CR 702.62a): the values of X
    /// `p` can pay for, from 1.
    pub(super) fn suspend_x_options(
        &self,
        p: PlayerId,
        cost: &crate::mana::ManaCost,
    ) -> Vec<Choice> {
        const MAX_X: u32 = MAX_X_TRIED;
        (1..=MAX_X)
            .take_while(|&x| self.can_pay(p, &self.special_cost(p, cost.requirements(x))))
            .map(Choice::X)
            .collect()
    }

    /// Suspend `card` (CR 702.62a, a special action): pay its suspend cost
    /// with `x` for {X} and exile it with that many time counters (`x` for
    /// "Suspend X").
    pub(super) fn suspend_card(&mut self, p: PlayerId, card: ObjId, x: u32) {
        let def = self.pool.get(self.objects[card].def);
        if let Some((n, cost)) = def.suspend.as_deref().cloned() {
            let req = self.special_cost(p, cost.requirements(x));
            self.pay(p, &req);
            let new = self.move_object(card, Zone::Exile, true);
            let o = &mut self.objects[new];
            o.alt = AltCast::Suspended;
            o.add_counters(CounterKind::Time, if n == 0 { x } else { n });
            self.suspended_count += 1;
        }
    }

    /// Collect evidence `n` (CR 701.59a): exile cards from `p`'s graveyard
    /// (other than `except`) with total mana value `n` or greater, the
    /// engine picking them: the greatest mana values first, then dropping
    /// the smallest picks the total doesn't need. Sparing what the spell or
    /// ability being paid for targets. Whether it was done.
    /// CR 701.61a: `p` forages: exiles three cards from their graveyard
    /// (other than `except`) or sacrifices a Food. With both possible,
    /// `ask` (the source's definition) lets them choose which (`choose
    /// "1"` the cards, `choose "2"` a Food; unanswered, the cards); then
    /// which cards or Food, each the player's choice (unanswered, the
    /// oldest cards, the first Food). Whether they foraged.
    #[cold]
    #[inline(never)]
    pub(super) fn forage(
        &mut self,
        p: PlayerId,
        except: ObjId,
        ask: Option<crate::card::CardRef>,
        paid_for: crate::card::PaidFor,
    ) -> bool {
        let cards = self.forage_cards(p, except);
        let foods = self.forage_foods(p, paid_for);
        let can_exile = cards.len() >= 3;
        if !can_exile && foods.is_empty() {
            return false;
        }
        let exile = match ask {
            Some(def) if can_exile && !foods.is_empty() => {
                self.choose_mid_labeled(
                    p,
                    DecisionKind::ChooseOption { def },
                    vec![Choice::Mode(0), Choice::Mode(1)],
                    vec![
                        "forage by exiling three cards from your graveyard".to_string(),
                        "forage by sacrificing a Food".to_string(),
                    ],
                ) == 0
            }
            _ => can_exile,
        };
        if exile {
            for id in self.choose_cost_picks(p, cards, 3, None, false) {
                self.move_object(id, Zone::Exile, true);
            }
        } else if let Some(&food) = self.choose_cost_picks(p, foods, 1, None, true).first() {
            self.sacrifice(food);
        }
        self.emit(Event::Foraged { player: p });
        true
    }

    pub(super) fn collect_evidence(&mut self, p: PlayerId, n: u32, except: ObjId) -> bool {
        if !self.evidence_payable(p, n, except) {
            return false;
        }
        let mut cands = self.evidence_cards(p, except);
        let targeted = |s: &GameState, id: ObjId| {
            s.stack
                .last()
                .and_then(|t| s.objects.get(*t))
                .is_some_and(|top| top.targets.contains(&Target::Object(id)))
        };
        cands.sort_by_key(|(id, mv)| (targeted(self, *id), std::cmp::Reverse(*mv)));
        let mut picks: Vec<(ObjId, u32)> = Vec::new();
        let mut total = 0;
        for c in cands {
            if total >= n {
                break;
            }
            total += c.1;
            picks.push(c);
        }
        // Drop picks the total doesn't need, smallest first.
        picks.sort_by_key(|(_, mv)| *mv);
        let mut i = 0;
        while i < picks.len() {
            if total - picks[i].1 >= n {
                total -= picks[i].1;
                picks.remove(i);
            } else {
                i += 1;
            }
        }
        // The player chooses each card (CR 701.59a), one at a time with
        // "done" once the total is made; unanswered, the picks above.
        let mut rest: Vec<(ObjId, u32)> = self.evidence_cards(p, except);
        rest.sort_by_key(|(id, _)| picks.iter().position(|d| d.0 == *id).unwrap_or(usize::MAX));
        let mut gone: SmallVec<[ObjId; 4]> = SmallVec::new();
        let mut sum = 0;
        while !rest.is_empty() {
            let enough = sum >= n;
            let ids: Vec<ObjId> = rest.iter().map(|(c, _)| *c).collect();
            // Nothing to choose: every card left is needed, or they are
            // all alike.
            let left: u32 = rest.iter().map(|(_, mv)| *mv).sum();
            let all_needed = rest.iter().all(|(_, mv)| sum + left - mv < n);
            let k = if !enough && (all_needed || self.interchangeable(&ids)) {
                0
            } else {
                let mut options: Vec<Choice> = Vec::new();
                if enough {
                    options.push(Choice::Done);
                }
                options.extend(ids.iter().map(|c| cost_pick_choice(*c, false)));
                self.choose_mid(p, DecisionKind::ChooseCard, options)
            };
            if enough && k == 0 {
                break;
            }
            let (id, mv) = rest.remove(k - usize::from(enough));
            sum += mv;
            gone.push(id);
        }
        for id in gone {
            self.move_object(id, Zone::Exile, true);
        }
        self.emit(Event::CollectedEvidence { player: p });
        true
    }

    /// The values of X `p` can pay in the morph or disguise cost of a
    /// face-down permanent ("Disguise {X}{3}{W}", Aurelia's Vindicator;
    /// CR 107.3, 702.168): 0 up to the most the mana pays.
    pub(super) fn face_up_x_options(&self, p: PlayerId, id: ObjId, cost: &Cost) -> Vec<Choice> {
        const MAX_X: u32 = MAX_X_TRIED;
        let sources = self.mana_sources(p);
        let spend = Spend::Special(self.face_up_ways(id, cost));
        (0..=MAX_X)
            .take_while(|&x| {
                let req = self.special_cost(p, cost.mana.requirements(x));
                self.payable_for(p, &sources, &req, spend)
            })
            .map(Choice::X)
            .collect()
    }

    /// Whether some permanent may have abilities its definition lacks.
    pub(super) fn grants_exist(&self) -> bool {
        self.grant_sources > 0 || self.eot_grants > 0 || !self.merged.is_empty()
    }

    /// `grants_exist` for trigger detection: only grants that could give
    /// a triggered ability (`DefFlags::grants_triggers`), and a counter of a
    /// triggered keyword. `GameState::emit` asks it before detection, too.
    #[inline]
    pub(crate) fn trigger_grants_exist(&self) -> bool {
        self.trigger_grant_sources > 0
            || self.eot_grants > 0
            || self.trigger_counters
            // A merged permanent's abilities from under its top card
            // (CR 702.140e).
            || !self.merged.is_empty()
            || self.merged_leaving
    }

    /// The keywords `def` has as the spell (or card) `id` that `p` casts:
    /// its own, and those static abilities give it ("Spells you cast have
    /// delve"); and how many instances of storm it has (CR 702.40b: each
    /// triggers separately), its own and each given one.
    pub(super) fn spell_keywords(
        &self,
        p: PlayerId,
        def: &crate::card::CardDef,
        id: ObjId,
    ) -> (KeywordSet, usize) {
        let mut kw = def.keywords;
        let mut storms = usize::from(def.storm);
        if !self.turn_spell_changes.is_empty() {
            for tc in &self.turn_spell_changes {
                if let Some(g) = &tc.grant
                    && self.turn_change_applies(tc, p, def, id, self.x_of(id))
                    && self.grant_from_ok(g, p, id)
                {
                    kw = kw.union(g.keywords);
                    storms += usize::from(g.storm);
                }
            }
        }
        if self.cost_change_sources == 0 {
            return (kw, storms);
        }
        for src in self.cost_changers() {
            for a in self.own_abilities(src) {
                if let AbilityDef::CostChange(cc) = self.pool.ability(*a)
                    && let Some(g) = &cc.grant
                    && self.cost_change_applies(cc, p, def, id, src)
                {
                    kw = kw.union(g.keywords);
                    storms += usize::from(g.storm);
                }
            }
        }
        (kw, storms)
    }

    /// The keywords the spell `id` on the stack has beyond its card's: what
    /// static abilities give it ("Instant and sorcery spells you control
    /// have lifelink", "... have split second"; CR 702.15, 702.61) and
    /// what an effect gave it ("That spell gains deathtouch and
    /// lifelink"). The callers gate it on `cost_change_sources` and
    /// `spell_gains`.
    #[cold]
    #[inline(never)]
    pub(crate) fn stack_spell_keywords(&self, id: ObjId) -> KeywordSet {
        let Some(o) = self.objects.get(id) else {
            return KeywordSet::default();
        };
        if o.zone != Zone::Stack || o.kind == ObjKind::Ability {
            return KeywordSet::default();
        }
        let mut kw = KeywordSet::default();
        for (s, k) in &self.spell_gains {
            if *s == id {
                kw = kw.union(*k);
            }
        }
        if self.pool.stack_grants && self.cost_change_sources > 0 {
            let def = self.pool.get(o.def);
            kw = kw.union(self.spell_keywords(o.controller, def, id).0);
        }
        kw
    }

    /// The N of each instance of casualty (CR 702.153a, b) the spell
    /// `spell` being cast has: its own, then each a static ability gives it
    /// ("Each instant and sorcery spell you cast has casualty 1").
    pub(super) fn spell_casualties(&self, spell: ObjId) -> SmallVec<[u8; 2]> {
        let o = &self.objects[spell];
        let def = self.pool.get(o.def);
        let mut out = SmallVec::new();
        if def.casualty > 0 {
            out.push(def.casualty);
        }
        if self.cost_change_sources > 0 {
            self.for_spell_grants(o.controller, def, spell, |g| {
                if g.casualty > 0 {
                    out.push(g.casualty);
                }
            });
        }
        out
    }

    /// What `spell`'s caster could sacrifice for casualty `n`: not what
    /// another of its costs already takes.
    pub(super) fn casualty_choices(&self, spell: ObjId, n: u8) -> Vec<ObjId> {
        let taken = |c: &ObjId| {
            self.bargains
                .iter()
                .chain(&self.casualties)
                .any(|(s, t)| *s == spell && t == c)
        };
        let mut out = self.casualty_candidates(self.objects[spell].controller, n);
        out.retain(|c| !taken(c));
        // Nor one whose mana, made by sacrificing it, the spell needs.
        if out.iter().any(|c| self.leaves_for_mana(*c)) {
            let req = self.open_requirements(spell, 0);
            self.retain_spared(spell, &req, &mut out);
        }
        out
    }

    /// How many instances of conspire the spell `spell` being cast has
    /// (CR 702.78a, b): its own, and each one given ("Each noncreature
    /// spell you cast has conspire").
    pub(super) fn spell_conspire(&self, spell: ObjId) -> u8 {
        let o = &self.objects[spell];
        let def = self.pool.get(o.def);
        let mut n = u8::from(def.conspire);
        if self.cost_change_sources > 0 {
            self.for_spell_grants(o.controller, def, spell, |g| {
                n = n.saturating_add(u8::from(g.conspire));
            });
        }
        n
    }

    /// As `spell` becomes cast, the copies each of its instances of
    /// replicate makes, by what was paid for it (CR 702.56b: each triggers
    /// on its own); the mana paid for a creature spell's counters (Chorus
    /// of the Conclave) is noted for it instead.
    fn replicate_triggers(&mut self, spell: ObjId, copies: &mut SmallVec<[u32; 2]>) {
        let first = self.objects.get(spell).map_or(0, |o| o.cast.replicated());
        if first == 0 && self.more_replicates.is_empty() {
            return;
        }
        let mut paid: SmallVec<[(u8, u32); 2]> = SmallVec::new();
        if first > 0 {
            paid.push((0, first));
        }
        self.more_replicates.retain(|&(s, i, n)| {
            if s == spell {
                paid.push((i, n));
            }
            s != spell
        });
        let which = self.replicates(spell);
        for (i, n) in paid {
            if which.get(usize::from(i)) == Some(&costs::Replicate::Counters) {
                self.spell_counters.push((spell, n, true));
            } else {
                copies.push(n);
            }
        }
    }

    /// How many instances of cascade the spell `id` has as `p` casts it,
    /// each triggering separately (CR 702.85c): those printed on it, and
    /// one for each effect giving it cascade.
    #[cold]
    #[inline(never)]
    fn cascades(&self, p: PlayerId, def: &crate::card::CardDef, id: ObjId) -> usize {
        let has = |k: KeywordSet| usize::from(k.contains(Keyword::Cascade));
        let mut n = has(def.keywords)
            + def
                .repeated_keywords
                .iter()
                .filter(|k| **k == Keyword::Cascade)
                .count();
        // "This spell has cascade as long as ...", as it became cast.
        n += self
            .spell_gains
            .iter()
            .filter(|(s, _)| *s == id)
            .map(|(_, k)| has(*k))
            .sum::<usize>();
        for tc in &self.turn_spell_changes {
            if let Some(g) = &tc.grant
                && self.turn_change_applies(tc, p, def, id, self.x_of(id))
                && self.grant_from_ok(g, p, id)
            {
                n += has(g.keywords);
            }
        }
        if self.cost_change_sources > 0 {
            self.for_spell_grants(p, def, id, |g| n += has(g.keywords));
        }
        n
    }

    /// `SpellGrant::from_hand`: the spell `id` was cast from `p`'s hand, or
    /// is a card in it.
    fn grant_from_ok(&self, g: &crate::card::SpellGrant, p: PlayerId, id: ObjId) -> bool {
        !g.from_hand
            || self.objects.get(id).is_some_and(|o| {
                o.owner == p
                    && match o.zone {
                        Zone::Stack => o.cast.cast_from() == Some(Zone::Hand),
                        z => z == Zone::Hand,
                    }
            })
    }

    /// Calls `f` with each grant of a static ability that applies to the
    /// spell `id` that `p` casts or controls.
    fn for_spell_grants(
        &self,
        p: PlayerId,
        def: &crate::card::CardDef,
        id: ObjId,
        mut f: impl FnMut(&crate::card::SpellGrant),
    ) {
        for src in self.cost_changers() {
            for a in self.own_abilities(src) {
                if let AbilityDef::CostChange(cc) = self.pool.ability(*a)
                    && let Some(g) = &cc.grant
                    && self.cost_change_applies(cc, p, def, id, src)
                {
                    f(g);
                }
            }
        }
    }

    /// CR 702.188a: the tapped creatures `p` controls, any of which a
    /// web-slinging cost may return to its owner's hand. If the cost has
    /// mana to pay (`mana`), the untapped ones with "{T}: Add ..." after
    /// them: mana abilities are activated before costs are paid (CR
    /// 601.2g-h), so one may be tapped first (`tap_returned_for_mana`).
    pub(super) fn web_slinging_returns(&self, p: PlayerId, mana: bool) -> Vec<ObjId> {
        let mut out: Vec<ObjId> = self
            .creatures_of(p)
            .filter(|c| self.objects[*c].tapped)
            .collect();
        if mana {
            let sources = self.mana_sources(p);
            out.extend(self.creatures_of(p).filter(|c| {
                !self.objects[*c].tapped
                    && sources.iter().any(|(id, _)| id == c)
                    && !self.sacrifices_for_mana(*c)
            }));
            let more = self.settled_tappers(p).into_iter().map(|(c, _)| c);
            let more: SmallVec<[ObjId; 2]> = more
                .filter(|c| {
                    !out.contains(c) && self.characteristics(*c).is_some_and(|k| k.is_creature())
                })
                .collect();
            out.extend(more);
        }
        out
    }

    /// "{2}, Return a tapped creature you control to its owner's hand":
    /// the untapped creatures matching `f` but for that, which may be
    /// tapped for mana first and then returned (CR 602.2b, 601.2g-h;
    /// `tap_returned_for_mana`).
    #[cold]
    pub(super) fn returns_tapped_for_mana(
        &self,
        p: PlayerId,
        f: &crate::card::ObjFilter,
        source: ObjId,
    ) -> Vec<ObjId> {
        let mut untapped = f.clone();
        untapped.tapped = Some(false);
        let sources = self.mana_sources(p);
        let mut out = self.sacrifice_candidates(p, &untapped, source, None);
        let more = self.settled_tappers(p);
        out.retain(|c| {
            sources.iter().any(|(id, _)| id == c) && !self.sacrifices_for_mana(*c)
                || more.iter().any(|(id, _)| id == c)
        });
        out
    }

    /// What `p` could behold for `b` (CR 701.69a): matching permanents
    /// they control, then matching cards in their hand, never `this` (the
    /// spell being cast). For "and exile it" the hand comes first: the
    /// engine picks, and keeping its permanents is usually better.
    pub(super) fn behold_candidates(
        &self,
        p: PlayerId,
        b: &crate::card::Behold,
        this: ObjId,
    ) -> SmallVec<[ObjId; 4]> {
        // "you may choose a creature type and behold two creatures of that
        // type" (Celestial Reunion): the type chosen as the cost is paid
        // (`pay_behold`); before then, the most numerous type's.
        if b.filter.chosen {
            let chosen = self.objects.get(this).map(|o| o.chosen).unwrap_or_default();
            let chosen = match chosen {
                crate::state::Chosen::None => match self.behold_types(p, b, this).first() {
                    Some((t, _)) => crate::state::Chosen::Subtype(*t),
                    None => return SmallVec::new(),
                },
                c => c,
            };
            let filled = crate::card::Behold {
                filter: b.filter.with_chosen(chosen, &self.pool),
                ..b.clone()
            };
            return self.behold_candidates(p, &filled, this);
        }
        let mut board: SmallVec<[ObjId; 4]> = self.beheld_permanents(p, b, this).collect();
        // "a warped creature card you own in exile": the cards warp's
        // delayed trigger exiled, still castable later (CR 702.185a).
        let warped: SmallVec<[ObjId; 4]> = if b.warped {
            self.player(p)
                .exile
                .iter()
                .copied()
                .filter(|id| {
                    let o = &self.objects[*id];
                    o.marks & crate::state::OBJ_WARPED != 0
                        && o.owner == p
                        && b.filter
                            .matches_characteristics(&self.base_characteristics(o))
                })
                .collect()
        } else {
            SmallVec::new()
        };
        let hand = self.beheld_in_hand(p, b, this);
        if b.warped {
            board.extend(warped);
            return board;
        }
        if b.exile {
            let mut out: SmallVec<[ObjId; 4]> = hand.collect();
            out.extend(board);
            out
        } else {
            board.extend(hand);
            board
        }
    }

    /// `behold_candidates` on the battlefield.
    fn beheld_permanents<'a>(
        &'a self,
        p: PlayerId,
        b: &'a crate::card::Behold,
        this: ObjId,
    ) -> impl Iterator<Item = ObjId> + 'a {
        self.permanents_of(p).filter(move |s| {
            !b.hand
                && *s != this
                && self.characteristics(*s).is_some_and(|c| {
                    b.filter
                        .matches(*s, self.objects[*s].controller, &c, Some(this), Some(p))
                })
        })
    }

    /// `behold_candidates` in the hand.
    fn beheld_in_hand<'a>(
        &'a self,
        p: PlayerId,
        b: &'a crate::card::Behold,
        this: ObjId,
    ) -> impl Iterator<Item = ObjId> + 'a {
        self.player(p).hand.iter().copied().filter(move |h| {
            !b.warped
                && *h != this
                && self
                    .characteristics(*h)
                    .is_some_and(|c| b.filter.matches_characteristics(&c))
        })
    }

    /// Whether there are as many `behold_candidates` as `b` asks for:
    /// looked for only until there are.
    pub(super) fn enough_to_behold(
        &self,
        p: PlayerId,
        b: &crate::card::Behold,
        this: ObjId,
    ) -> bool {
        let n = b.n as usize;
        if b.filter.chosen || b.warped {
            return self.behold_candidates(p, b, this).len() >= n;
        }
        let all = self
            .beheld_in_hand(p, b, this)
            .chain(self.beheld_permanents(p, b, this));
        all.take(n).count() >= n
    }

    /// The creature types `p` could choose for a behold of a chosen type
    /// (`b.filter.chosen`): each with at least `b.n` matching permanents
    /// and hand cards, most first, with how many. Only the types the
    /// candidates list are offered; a changeling counts toward each.
    fn behold_types(
        &self,
        p: PlayerId,
        b: &crate::card::Behold,
        this: ObjId,
    ) -> SmallVec<[(Subtype, usize); 4]> {
        let mut base = b.clone();
        base.filter.chosen = false;
        let cands = self.behold_candidates(p, &base, this);
        let chars: SmallVec<[crate::state::Characteristics; 4]> = cands
            .iter()
            .filter_map(|c| self.characteristics(*c))
            .collect();
        let mut out: SmallVec<[(Subtype, usize); 4]> = SmallVec::new();
        for c in &chars {
            for &t in &c.subtypes {
                if !t.is_creature_type()
                    || t == Subtype::ALL_CREATURE_TYPES
                    || out.iter().any(|(s, _)| *s == t)
                {
                    continue;
                }
                let n = chars.iter().filter(|d| d.has_subtype(t)).count();
                if n >= b.n as usize {
                    out.push((t, n));
                }
            }
        }
        // A changeling has every creature type (CR 702.73a): with enough
        // of them, any type will do, listed or not.
        let changelings = chars.iter().filter(|c| c.every_creature_type()).count();
        if changelings >= b.n as usize {
            for t in (0..self.pool.subtype_count())
                .filter_map(|i| u16::try_from(i).ok().map(Subtype))
                .filter(|t| t.is_creature_type() && *t != Subtype::ALL_CREATURE_TYPES)
            {
                if !out.iter().any(|(s, _)| *s == t) {
                    let n = chars.iter().filter(|d| d.has_subtype(t)).count();
                    out.push((t, n));
                }
            }
        }
        out.sort_by_key(|(t, n)| (std::cmp::Reverse(*n), t.0));
        out
    }

    /// Pay a behold cost (CR 701.69a): choose the permanents or reveal
    /// the cards; "and exile it" exiles them, linked to `this` (CR
    /// 607.2a).
    #[cold]
    fn pay_behold(&mut self, p: PlayerId, b: &crate::card::Behold, this: ObjId) {
        // "you may choose a creature type and behold two creatures of that
        // type": the type is chosen as the cost is paid, among those it
        // could be paid with, and kept on the spell ("the chosen type").
        if b.filter.chosen
            && self
                .objects
                .get(this)
                .is_some_and(|o| o.chosen == crate::state::Chosen::None)
        {
            let types = self.behold_types(p, b, this);
            if types.is_empty() {
                return;
            }
            let options: Vec<Choice> = types.iter().map(|(t, _)| Choice::Subtype(*t)).collect();
            let k = if options.len() == 1 {
                0
            } else {
                self.choose_mid(p, DecisionKind::ChooseType, options)
            };
            let t = types[k.min(types.len() - 1)].0;
            self.objects[this].chosen = crate::state::Chosen::Subtype(t);
        }
        let mut cands = self.behold_candidates(p, b, this);
        // "choose a creature you control or reveal a creature card from
        // your hand": the greatest power, what its amount reads.
        if b.strongest {
            cands.sort_by_key(|c| {
                std::cmp::Reverse(self.characteristics(*c).map_or(i16::MIN, |ch| ch.power))
            });
        }
        if cands.len() < b.n as usize {
            return;
        }
        // The payer chooses each (CR 601.2h, 701.69a); unanswered, the
        // first: a permanent before a card in hand, the strongest for
        // `strongest`.
        let picks = self.choose_cost_picks(p, cands.into_vec(), b.n as usize, None, false);
        for id in picks {
            // "the power of the creature you chose" as the spell resolves
            // (or of the warped card chosen in exile).
            if b.strongest
                && matches!(self.objects[id].zone, Zone::Battlefield | Zone::Exile)
                && let Some(log) = &mut self.this_way
            {
                log.moved.push(crate::state::Moved {
                    old: id,
                    new: id,
                    from: Zone::Stack,
                    to: Zone::Stack,
                    owner: p,
                    sacrificed: false,
                    destroyed: false,
                    milled: false,
                    drawn: false,
                    returned: false,
                    modified: false,
                });
            }
            if self.objects[id].zone == Zone::Hand {
                self.reveal_in_hand(id);
                // "the revealed card's mana value" as the spell resolves.
                if let Some(log) = &mut self.this_way {
                    log.moved.push(crate::state::Moved {
                        old: id,
                        new: id,
                        from: Zone::Hand,
                        to: Zone::Hand,
                        owner: p,
                        sacrificed: false,
                        destroyed: false,
                        milled: false,
                        drawn: false,
                        returned: false,
                        modified: false,
                    });
                }
            }
            if b.exile {
                let new = self.move_object(id, Zone::Exile, true);
                if self.objects.get(new).is_some_and(|o| o.zone == Zone::Exile) {
                    self.linked_exiles.push(crate::state::LinkedExile {
                        source: this,
                        card: new,
                        until: false,
                        to_hand: false,
                        to_graveyard: false,
                        chosen: false,
                        turn: self.turn_number,
                        on_return: None,
                        host: None,
                        shelved: None,
                        lent: false,
                    });
                }
            }
        }
        if let Some(o) = self.objects.get_mut(this) {
            o.cast.set_beheld();
        }
    }

    /// Whether a choice among `cands` is no choice: every one the same
    /// card in the same state (six Shadowborn Apostles, three Goat
    /// tokens), so which is taken can't matter and nothing is asked.
    pub(super) fn interchangeable(&self, cands: &[ObjId]) -> bool {
        let Some((first, rest)) = cands.split_first() else {
            return true;
        };
        let a = &self.objects[*first];
        let plain = |id: ObjId| {
            let o = &self.objects[id];
            o.attached_to.is_none()
                && (o.zone != Zone::Battlefield
                    || !self
                        .battlefield
                        .iter()
                        .any(|x| self.objects[*x].attached_to == Some(id)))
        };
        plain(*first)
            && rest.iter().all(|id| {
                let b = &self.objects[*id];
                plain(*id)
                    && a.def == b.def
                    && a.card == b.card
                    && a.except == b.except
                    && a.kind == b.kind
                    && a.owner == b.owner
                    && a.tapped == b.tapped
                    && a.damage == b.damage
                    && a.marks == b.marks
                    && a.counters == b.counters
                    && a.controlled_since_turn_start == b.controlled_since_turn_start
                    && (a.zone != Zone::Battlefield
                        || self.characteristics(*first) == self.characteristics(*id))
            })
    }

    /// The permanents a cost sacrifices, returns or exiles (CR 601.2h,
    /// 602.2b): `first` if one came with the action, then the paying
    /// player's choice of each of the rest among `cands`, asked one at a
    /// time as the cost is paid. Nothing is asked when every candidate is
    /// needed.
    /// "Remove a counter from this creature" as a cost: `n` counters of
    /// any kind from `from`, the paying player choosing each one's kind
    /// (the engine's old pick first: -1/-1, then kinds that don't change
    /// power or toughness, then the rest).
    fn remove_any_counters_chosen(&mut self, p: PlayerId, from: ObjId, n: u32) {
        for _ in 0..n {
            let Some(o) = self.objects.get(from) else {
                return;
            };
            let mut kinds: SmallVec<[CounterKind; 4]> = o
                .counters
                .iter()
                .filter(|(_, c)| *c > 0)
                .map(|(k, _)| *k)
                .collect();
            if kinds.is_empty() {
                return;
            }
            kinds.sort_by_key(|k| {
                (
                    *k != CounterKind::MinusOneMinusOne,
                    k.pt().is_some(),
                    *k == CounterKind::PlusOnePlusOne,
                )
            });
            let k = if kinds.len() == 1 {
                kinds[0]
            } else {
                let def = o.def;
                let labels = kinds
                    .iter()
                    .map(|k| format!("remove a {}", crate::decision::counter_label(*k)))
                    .collect();
                let options = (0..kinds.len()).map(Choice::Mode).collect();
                let i =
                    self.choose_mid_labeled(p, DecisionKind::ChooseOption { def }, options, labels);
                kinds[i.min(kinds.len() - 1)]
            };
            self.remove_counters(from, k, 1);
        }
    }

    /// Whether `spell` (being cast) has a kicker its caster could pay on
    /// top of its cost (CR 702.33b).
    /// For a spell with `CardDef::modes_if` whose condition is a cost
    /// announced with the modes ("If this spell was kicked / cast using
    /// teamwork / its additional cost was paid, choose both instead"):
    /// whether that cost can be paid now. `None` for other conditions.
    pub(super) fn mode_linked_cost(&self, spell: ObjId) -> Option<bool> {
        use crate::card::StaticCondition as C;
        let o = &self.objects[spell];
        let def = self.pool.get(o.def);
        let mi = def.modes_if?;
        Some(match self.pool.condition(mi.cond) {
            C::Kicked => self.kicker_payable(spell),
            C::Teamwork => self.teamwork_tappers(o.controller, def.teamwork).is_some(),
            C::OptionalCostPaid => def
                .optional_cost
                .as_deref()
                .is_some_and(|c| self.other_costs_payable(o.controller, c, spell)),
            _ => return None,
        })
    }

    /// The answer a kicker, teamwork, or optional-cost decision must take
    /// for a spell whose modes depend on that cost (`mode_linked_cost`):
    /// paid with the larger choice of modes; declined with one mode when
    /// "choose both instead" requires both. `None`: either answer.
    pub(super) fn linked_cost_answer(&self, spell: ObjId) -> Option<bool> {
        self.mode_linked_cost(spell)?;
        let def = self.pool.get(self.objects[spell].def);
        let must = def.modes_if.is_some_and(|m| m.must);
        if self.mode_split_of(spell).is_some() {
            Some(true)
        } else if must {
            Some(false)
        } else {
            None
        }
    }

    /// Soulbond's pairing (CR 702.95a, c): the source with a creature
    /// chosen from the unpaired creatures its controller controls, or
    /// with the creature that entered; either may be declined.
    #[cold]
    #[inline(never)]
    fn soulbond(&mut self, ctx: &EffectCtx, triggering: bool) {
        let p = ctx.controller;
        let eligible = |s: &Self, id: ObjId| {
            s.objects
                .get(id)
                .is_some_and(|o| o.zone == Zone::Battlefield && o.controller == p)
                && s.characteristics(id).is_some_and(|c| c.is_creature())
                && s.partner(id).is_none()
        };
        let Some(src) = self.source_permanent(ctx).filter(|s| eligible(self, *s)) else {
            return;
        };
        let candidates: Vec<ObjId> = if triggering {
            // "that creature", not what it is once blinked (CR 400.7).
            ctx.trigger_obj
                .filter(|t| *t != src && eligible(self, *t))
                .into_iter()
                .collect()
        } else {
            self.creatures_of(p)
                .filter(|c| *c != src && eligible(self, *c))
                .collect()
        };
        if candidates.is_empty() {
            return;
        }
        let mut options: Vec<Choice> = candidates.iter().map(|c| Choice::Sacrifice(*c)).collect();
        options.push(Choice::Decline);
        let k = self.choose_mid(p, DecisionKind::ChooseCard, options);
        if let Some(other) = candidates.get(k) {
            self.pairs.push((src, *other, p));
            self.cbump();
        }
    }

    /// Transform a double-faced permanent to its other face (CR 701.27);
    /// it stays the same object. Whether it did.
    /// The creature named as `source`'s meld pair (its `Effect::Meld`)
    /// that `you` own and control, if `you` also own and control `source`
    /// on the battlefield (CR 701.42a's "if you both own and control ...").
    pub(super) fn meld_partner(&self, source: ObjId, you: PlayerId) -> Option<ObjId> {
        let o = self.objects.get(source)?;
        if o.zone != Zone::Battlefield || o.owner != you || o.controller != you {
            return None;
        }
        // "you may pay {3}{B}{G}. If you do, exile them, then meld them
        // ..." (Vanille, Cheerful l'Cie): the meld nested in "If you do".
        let partner = self.pool.get(o.def).abilities.iter().find_map(|a| {
            a.all_effects().into_iter().find_map(|e| match e {
                Effect::Meld { partner, .. } => Some(partner.clone()),
                _ => None,
            })
        })?;
        // "a creature named Bruna, the Fading Light", "an artifact named
        // The Mightstone and Weakstone" (Urza, Lord Protector), "a land
        // named Argoth, Sanctum of Nature" (Titania, Voice of Gaea): the
        // pair's card's type.
        let ty = match self.pool.lookup(&partner).map(|r| &self.pool.get(r).types) {
            Some(t) if !t.contains(CardType::Creature) && t.contains(CardType::Artifact) => {
                CardType::Artifact
            }
            Some(t) if !t.contains(CardType::Creature) && t.contains(CardType::Land) => {
                CardType::Land
            }
            _ => CardType::Creature,
        };
        self.permanents_of(you).find(|id| {
            *id != source
                && self.objects[*id].owner == you
                && self.name_of(*id) == &*partner
                && self
                    .characteristics(*id)
                    .is_some_and(|c| c.types.contains(ty))
        })
    }

    /// CR 701.42a, 712.4a: exile `source` and its pair, then put them onto
    /// the battlefield as one permanent with `into`'s characteristics, if
    /// both are still the pair's cards in exile (CR 701.42b-c: a token, or
    /// a card a replacement moved elsewhere, isn't melded; the cards stay
    /// where they are).
    /// `attacking`: only if both are attacking, and what they become
    /// attacks too (CR 508.4), the player, planeswalker or battle its
    /// controller chooses.
    fn meld(&mut self, source: ObjId, you: PlayerId, partner: &str, into: &str, attacking: bool) {
        let Some(other) = self.meld_partner(source, you) else {
            return;
        };
        let at = self
            .combat
            .as_ref()
            .and_then(|c| c.attacker(other).and(c.attacker(source)))
            .map(|a| a.attacking);
        if attacking && at.is_none() {
            return;
        }
        let Some(into) = self.pool.lookup(into) else {
            return;
        };
        let a = self.move_object(source, Zone::Exile, true);
        let b = self.move_object(other, Zone::Exile, true);
        // CR 701.42b-c: a card that isn't one of the pair (Echoing Deeps
        // that was a copy of Hanweir Battlements) stays in exile.
        let meld_card = self.objects.get(a).is_some_and(|o| {
            self.pool.get(o.card).abilities.iter().any(|ab| {
                ab.all_effects()
                    .into_iter()
                    .any(|e| matches!(e, Effect::Meld { partner: p, .. } if **p == *partner))
            })
        });
        let pair = |st: &Self, id: ObjId, name: Option<&str>| {
            st.objects.get(id).is_some_and(|o| {
                o.zone == Zone::Exile
                    && o.kind == crate::state::ObjKind::Card
                    && name.is_none_or(|n| st.pool.get(o.card).name == n)
            })
        };
        if !meld_card || !pair(self, a, None) || !pair(self, b, Some(partner)) {
            return;
        }
        self.objects[a].def = into;
        let at = at.filter(|_| attacking && you == self.active_player);
        let at = at.map(|d| self.choose_entering_defender(you, d));
        let new = self.put_onto_battlefield_with(
            a,
            you,
            crate::engine::replace::Enter {
                tapped: attacking,
                attacking_at: at,
                ..crate::engine::replace::Enter::default()
            },
        );
        if self
            .objects
            .get(new)
            .is_some_and(|o| o.zone == Zone::Battlefield)
        {
            // The other card is part of the permanent, in no zone (as a
            // merged permanent's components are, `Zone::PhasedOut` with no
            // `phased_out` entry): not a card in exile.
            self.remove_from_zone_list(b);
            self.objects[b].zone = Zone::PhasedOut;
            self.melded.push((new, b));
        }
    }

    /// "Transform this creature", "transform an Incubator token you
    /// control": a daybound or nightbound permanent transforms only by
    /// those abilities (CR 702.145b, e), unless it has lost them.
    fn transform_by_effect(&mut self, id: ObjId) {
        let m = self.marks_in_force(id);
        if m.has(crate::card::Marks::DAYBOUND) || m.has(crate::card::Marks::NIGHTBOUND) {
            return;
        }
        self.transform_now(id);
    }

    pub(super) fn transform_now(&mut self, id: ObjId) -> bool {
        let Some(o) = self.objects.get(id) else {
            return false;
        };
        if o.zone != Zone::Battlefield {
            return false;
        }
        // CR 712.15a: not face down.
        if self.pool.is_face_down(o.def) {
            return false;
        }
        let top = self.turns_to(id);
        let under = if o.marks & crate::state::OBJ_MERGED == 0 {
            SmallVec::new()
        } else {
            self.components_turning(id)
        };
        if top.is_none() && under.is_empty() {
            return false;
        }
        // "Enchanted creature can't attack, block, or transform."
        if self
            .characteristics(id)
            .is_some_and(|c| c.has(Keyword::CantTransform))
        {
            return false;
        }
        // CR 712.9: a copy of something else turns over underneath the copy
        // effect: its own card's other face, which doesn't show.
        let shown: SmallVec<[crate::card::CardRef; 2]> = top
            .filter(|_| !self.is_copy(id))
            .into_iter()
            .chain(
                under
                    .iter()
                    .filter(|(c, _)| !self.is_copy(*c))
                    .map(|(_, f)| *f),
            )
            .collect();
        let turned_over = self.tick();
        // CR 613.7g: a new timestamp.
        self.set_effect_timestamp(id, turned_over);
        self.face_status_mut(id).turned_over = turned_over;
        self.turn_faces(id, top, &under);
        // Before the event: what watches it reads characteristics, and the
        // "can't transform" check above cached the other face's.
        self.cbump();
        // "As this creature transforms into Sephiroth, One-Winged Angel,
        // you get an emblem with ...": applied as it transforms, before
        // anything triggers on the transformation, if it has the ability
        // once it has transformed (CR 712.20): not under Turn to Frog.
        for face in shown {
            if let Some(effects) = self.pool.get(face).as_transforms.clone()
                && !self.printed_abilities_lost(id)
            {
                let mut ctx = EffectCtx::new(id, self.objects[id].controller);
                // Still this face's counts and exceptions once it has become
                // a copy (Olag, Ludevic's Hubris).
                ctx.counts = Some(face);
                self.apply_effects(&mut ctx, &effects, &[]);
            }
        }
        self.emit(Event::Transformed { obj: id });
        true
    }

    /// The face of its own card that `id`, a permanent or a component of
    /// one, has up: under a copy effect it is noted beside its definition
    /// (`FaceStatus::back_up`).
    pub(super) fn own_face(&self, id: ObjId) -> crate::card::CardRef {
        let o = &self.objects[id];
        match self.face_status(id) {
            Some(s) if s.copy => (!s.back_up)
                .then_some(o.card)
                .or_else(|| self.pool.get(o.card).faces.first().copied())
                .unwrap_or(o.card),
            _ => self.pool.unchanged_text(o.def),
        }
    }

    /// The face `id`, a permanent or a component of one, turns to as it
    /// transforms, if it can: not a token that copied only one face.
    pub(super) fn turns_to(&self, id: ObjId) -> Option<crate::card::CardRef> {
        if self.face_status(id).is_some_and(|s| s.single) {
            return None;
        }
        self.other_face(self.own_face(id), self.objects[id].card)
    }

    /// The face a permanent's component of the card `card`, now `def`,
    /// turns to as it transforms, if it can.
    fn other_face(
        &self,
        def: crate::card::CardRef,
        card: crate::card::CardRef,
    ) -> Option<crate::card::CardRef> {
        // CR 712.3: a modal double-faced card may transform too.
        // CR 701.27c: only a permanent represented by a double-faced card
        // or token transforms; a copy of one (Clone) doesn't.
        if !self.pool.is_double_faced(def) || !self.pool.is_double_faced(card) {
            return None;
        }
        // CR 701.27d: it doesn't transform into an instant or sorcery
        // face.
        let other = self.pool.get(def).faces.first().copied()?;
        let od = self.pool.get(other);
        (!od.is_instant() && !od.is_sorcery()).then_some(other)
    }

    /// A suspended card a resolving effect acts on ("Remove two time
    /// counters from target permanent or suspended card"), if `t` is one.
    fn suspended_target(&self, t: Target) -> Option<ObjId> {
        match t {
            Target::Object(id) => self
                .objects
                .get(id)
                .is_some_and(|o| self.is_suspended(o))
                .then_some(id),
            Target::Player(_) => None,
        }
    }

    /// The card `card` in exile gets `n` time counters and is suspended,
    /// with suspend or not ("If it doesn't have suspend, it gains suspend.",
    /// CR 702.62). A token (which ceases to exist) is left alone.
    pub(super) fn make_suspended(&mut self, card: ObjId, n: u32) {
        let Some(o) = self.objects.get_mut(card) else {
            return;
        };
        if o.zone != Zone::Exile || o.kind != ObjKind::Card {
            return;
        }
        o.add_counters(CounterKind::Time, n);
        if o.alt != AltCast::Suspended {
            o.alt = AltCast::Suspended;
            self.suspended_count += 1;
        }
    }

    /// Remove `n` counters of `kind` from the card `card` in exile (a
    /// suspended card): "Whenever a time counter is removed from this card
    /// while it's exiled" sees each (CR 702.62a), and the last time counter
    /// removed offers the suspend cast.
    pub(super) fn remove_exiled_counters(&mut self, card: ObjId, kind: CounterKind, n: u32) {
        let Some(o) = self.objects.get_mut(card) else {
            return;
        };
        let k = if kind == CounterKind::Any {
            CounterKind::Time
        } else {
            kind
        };
        let n = n.min(o.counters(k));
        if n == 0 {
            return;
        }
        o.remove_counters(k, n);
        if self.exile_works_cards > 0 {
            // "Whenever a time counter is removed" triggers once for each
            // (`chapter_copies`).
            self.emit(Event::CountersRemoved {
                obj: card,
                kind: k,
                n,
            });
        }
        self.suspend_last_removed(card);
        // "When the last refine counter is removed from this card" (Uvilda,
        // Dean of Perfection).
        if k == CounterKind::Refine && self.objects[card].counters(k) == 0 {
            let (owner, def) = (self.objects[card].owner, self.objects[card].def);
            let ability = self.pool.builtin(crate::card::Builtin::RefineCast);
            self.queue_builtin(owner, ability, card, def);
        }
    }

    /// "You may cast it. It costs {4} less to cast this way." (Uvilda, Dean
    /// of Perfection): `card`, in exile, as the ability resolves, for the
    /// rest of its cost. Not cast, it stays there (ruling).
    #[cold]
    pub(super) fn cast_refined(&mut self, card: ObjId, p: PlayerId) {
        let e = self.exile_casts.get_or_insert_with(Box::default);
        e.riders = true;
        let rider = crate::card::CastRider {
            less: 4,
            ..crate::card::CastRider::default()
        };
        e.effect_riders.push((p, card, rider));
        if self
            .offer_exile_cast_face(card, AltCast::None, p, &|_, _| true, card)
            .is_none()
            && let Some(e) = self.exile_casts.as_mut()
        {
            e.effect_riders.retain(|r| r.1 != card);
        }
    }

    /// CR 702.62a: once the last time counter is removed from a card
    /// suspended with its suspend ability, it may be cast without paying
    /// its mana cost; either way it's no longer suspended. (The engine
    /// offers the cast as the removal happens, rather than as a trigger.)
    fn suspend_last_removed(&mut self, card: ObjId) {
        let o = &mut self.objects[card];
        if o.zone == Zone::Exile
            && o.alt == AltCast::Suspended
            && o.counters(CounterKind::Time) == 0
        {
            o.alt = AltCast::None;
            self.suspended_count = self.suspended_count.saturating_sub(1);
            // CR 702.62a: "When the last time counter is removed from this
            // card, ..." is a triggered ability of its own: the cast
            // waits on the stack, where players may respond.
            let (owner, def) = (o.owner, o.def);
            let ability = self.pool.builtin(crate::card::Builtin::SuspendCast);
            self.queue_builtin(owner, ability, card, def);
        }
    }

    pub(super) fn offer_exile_cast_by(&mut self, card: ObjId, alt: AltCast, p: PlayerId) -> bool {
        self.offer_exile_cast_where(card, alt, p, &|_, _| true)
    }

    /// The faces a card may be cast as when an effect lets it be cast: as
    /// printed on its front, as its Adventure or Omen (CR 715.3, 720.3a),
    /// as a modal double-faced card's back that isn't a land (CR 712.11b),
    /// or, a split card, as either half (CR 709.3; never the whole card,
    /// an aftermath half only from a graveyard, CR 702.127a, and both
    /// halves fused only from a hand, CR 702.102a).
    pub(super) fn effect_cast_faces(&self, card: ObjId) -> SmallVec<[crate::card::CardRef; 3]> {
        let main = self.objects[card].def;
        let in_hand = self.objects[card].zone == Zone::Hand;
        let d = self.pool.get(main);
        let elsewhere = self.objects[card].zone != Zone::Graveyard;
        let mut out = SmallVec::new();
        if d.layout != Layout::Split || d.faces.is_empty() {
            out.push(main);
        }
        if matches!(d.layout, Layout::Adventure | Layout::Omen | Layout::Split) {
            for (i, f) in d.faces.iter().enumerate() {
                if (d.layout == Layout::Split && i >= 2 && !in_hand)
                    || (elsewhere && self.pool.get(*f).keywords.contains(Keyword::Aftermath))
                {
                    continue;
                }
                out.push(*f);
            }
        }
        if d.layout == Layout::ModalDfc
            && let Some(&back) = d.faces.first()
            && !self.pool.get(back).is_land()
        {
            out.push(back);
        }
        out
    }

    /// `effect_cast_faces` as a resolving effect lets it be cast: as a
    /// prototyped spell too (CR 702.160a, 718.3).
    pub(super) fn resolving_cast_faces(&self, card: ObjId) -> SmallVec<[crate::card::CardRef; 3]> {
        let mut faces = self.effect_cast_faces(card);
        faces.extend(self.pool.get(self.objects[card].def).prototype_face);
        faces
    }

    /// The faces `p` may cast `card` as `alt`'s way as an effect resolves.
    pub(super) fn castable_faces(
        &self,
        p: PlayerId,
        card: ObjId,
        alt: AltCast,
    ) -> SmallVec<[crate::card::CardRef; 3]> {
        let mut faces = self.resolving_cast_faces(card);
        faces.retain(|f| self.exile_castable_as(p, card, alt, *f));
        faces
    }

    /// The ways `p` may cast `card` for an alternative cost as an effect
    /// that says nothing of how it is paid for (`alt` is `None`) resolves
    /// (CR 118.9a, 601.2b): the card's own (evoke, overload, awaken ...),
    /// one a permanent gives its spells, and face down (CR 702.37c).
    /// Its type's timing doesn't matter; what forbids the cast does.
    pub(in crate::engine) fn effect_own_ways(
        &self,
        p: PlayerId,
        card: ObjId,
        alt: AltCast,
    ) -> Vec<Choice> {
        let mut ways = Vec::new();
        if alt != AltCast::None {
            return ways;
        }
        let o = &self.objects[card];
        let def = self.pool.get(o.def);
        if def.is_land() && def.faces.is_empty() || !def.other_casts && !self.pool.alt_grants {
            return ways;
        }
        let sources = self.mana_sources(p);
        let changers = self.cost_changers();
        if def.layout != Layout::Split {
            let from_hand = o.zone == Zone::Hand;
            self.own_way_options(p, card, from_hand, true, &sources, &changers, &mut ways);
            if def.morph.is_some() {
                self.face_down_option(p, card, true, &sources, &mut ways);
            }
        }
        if self.pool.alt_grants && !changers.is_empty() {
            if def.layout != Layout::Split {
                let both = |_| true;
                self.granted_alt_options(p, def, card, true, &sources, &changers, both, &mut ways);
            }
            let any = |_| true;
            self.granted_alt_faces(p, card, true, &sources, &changers, any, &mut ways);
        }
        if !ways.is_empty() && !self.cast_only_ok(p, def, card) {
            ways.clear();
        }
        ways.retain(|c| !self.choice_prohibited(p, c));
        ways
    }

    /// Every way `p` may cast `card` as an effect resolves, as a spell
    /// `fits` allows: as each of its faces `alt`'s way, then for its
    /// alternative costs (`effect_own_ways`).
    pub(super) fn effect_casts(
        &self,
        p: PlayerId,
        card: ObjId,
        alt: AltCast,
        fits: &dyn Fn(&Self, crate::card::CardRef) -> bool,
    ) -> Vec<EffectCast> {
        // Prototyped for its prototype's cost is among `effect_own_ways`.
        let faces = if alt == AltCast::None {
            self.effect_cast_faces(card)
        } else {
            self.resolving_cast_faces(card)
        };
        let mut out: Vec<EffectCast> = faces
            .into_iter()
            .filter(|f| fits(self, *f) && self.exile_castable_as(p, card, alt, *f))
            .map(|face| EffectCast { face, own: None })
            .collect();
        for own in self.effect_own_ways(p, card, alt) {
            let face = self.own_way_face(p, card, &own);
            if fits(self, face) {
                out.push(EffectCast {
                    face,
                    own: Some(own),
                });
            }
        }
        out
    }

    /// The characteristics `card` has as the spell cast by `own`, one of
    /// `effect_own_ways`.
    fn own_way_face(&self, p: PlayerId, card: ObjId, own: &Choice) -> crate::card::CardRef {
        self.way_of(p, own)
            .and_then(|w| w.face)
            .unwrap_or(self.objects[card].def)
    }

    /// Whether the pending cast of `card` as `face` can be made now, by the
    /// way chosen for it (`ExileCasts::own_ways`).
    pub(in crate::engine) fn pending_castable(
        &self,
        p: PlayerId,
        card: ObjId,
        alt: AltCast,
        face: crate::card::CardRef,
    ) -> bool {
        match self.pending_own_way(card) {
            Some(own) => self.effect_own_ways(p, card, alt).contains(own),
            None => self.exile_castable_as(p, card, alt, face),
        }
    }

    fn pending_own_way(&self, card: ObjId) -> Option<&Choice> {
        let e = self.exile_casts.as_ref()?;
        e.own_ways.iter().find(|(c, _)| *c == card).map(|(_, w)| w)
    }

    /// CR 118.8c: a player told to cast `card` "if able" needn't when its
    /// mandatory additional cost takes cards with a stated quality from
    /// their hand ("reveal a creature card from your hand"): whether `p`,
    /// asked, declines to.
    pub(super) fn declines_hidden_cost(
        &mut self,
        p: PlayerId,
        card: ObjId,
        faces: &[crate::card::CardRef],
    ) -> bool {
        let hidden = |f: &crate::card::CardRef| {
            let def = self.pool.get(*f);
            def.additional.asks_hidden_quality()
                && def
                    .additional_or
                    .as_deref()
                    .is_none_or(crate::card::Cost::asks_hidden_quality)
        };
        if !faces.iter().all(hidden) {
            return false;
        }
        let def = self.objects[card].def;
        let options = vec![Choice::Accept, Choice::Decline];
        self.choose_mid(p, DecisionKind::YouMay { def }, options) == 1
    }

    /// The face `p` casts `card` as, of `faces` (asked when there are
    /// several).
    pub(super) fn choose_cast_face(
        &mut self,
        p: PlayerId,
        card: ObjId,
        faces: &[crate::card::CardRef],
    ) -> crate::card::CardRef {
        let casts: Vec<EffectCast> = faces
            .iter()
            .map(|f| EffectCast {
                face: *f,
                own: None,
            })
            .collect();
        self.choose_effect_cast(p, card, &casts)
    }

    /// The way `p` casts `card`, of `casts` (asked when there are several):
    /// the face it is cast as. Another face than its front, or an
    /// alternative cost, is remembered for the cast
    /// (`ExileCasts::transformed`, `own_ways`).
    pub(super) fn choose_effect_cast(
        &mut self,
        p: PlayerId,
        card: ObjId,
        casts: &[EffectCast],
    ) -> crate::card::CardRef {
        let main = self.objects[card].def;
        let k = if casts.len() < 2 {
            0
        } else {
            let labels = casts
                .iter()
                .map(|c| self.effect_cast_label(card, c))
                .collect();
            self.choose_mid_labeled(
                p,
                DecisionKind::ChooseOption { def: main },
                (0..casts.len()).map(Choice::Mode).collect(),
                labels,
            )
        };
        let Some(cast) = casts.get(k.min(casts.len().saturating_sub(1))) else {
            return main;
        };
        if let Some(own) = &cast.own {
            self.exile_casts
                .get_or_insert_with(Box::default)
                .own_ways
                .push((card, own.clone()));
        } else if cast.face != main {
            self.exile_casts
                .get_or_insert_with(Box::default)
                .transformed
                .push((card, cast.face));
        }
        cast.face
    }

    fn effect_cast_label(&self, card: ObjId, cast: &EffectCast) -> String {
        if let Some(own) = &cast.own {
            return own.describe(self);
        }
        // A prototype has the same name as the card.
        let main = self.pool.get(self.objects[card].def);
        let how = if main.prototype_face == Some(cast.face) {
            " prototyped"
        } else {
            ""
        };
        format!("cast {}{how}", self.pool.get(cast.face).name)
    }

    /// Asks `p` whether to cast a card now, one of `casts`, the decision
    /// naming `shown`; it says so when only an alternative cost can be paid.
    pub(super) fn ask_effect_cast(
        &mut self,
        p: PlayerId,
        shown: ObjId,
        casts: &[EffectCast],
    ) -> bool {
        let labels = match casts {
            [c @ EffectCast { own: Some(_), .. }] => {
                vec![self.effect_cast_label(shown, c), "no".to_string()]
            }
            _ => Vec::new(),
        };
        self.choose_mid_labeled(
            p,
            DecisionKind::CastFromExile { card: shown },
            vec![Choice::Accept, Choice::Decline],
            labels,
        ) == 0
    }

    /// `offer_exile_cast_by`, as one of the faces `fits` allows (a
    /// cascade's "lesser mana value" is the spell's, CR 702.85a).
    pub(super) fn offer_exile_cast_where(
        &mut self,
        card: ObjId,
        alt: AltCast,
        p: PlayerId,
        fits: &dyn Fn(&Self, crate::card::CardRef) -> bool,
    ) -> bool {
        let shown = self.before_resolution(card);
        self.offer_exile_cast_face(card, alt, p, fits, shown)
            .is_some()
    }

    /// `offer_exile_cast_where`, the decision naming `shown`: the face it
    /// will be cast as, if it will be.
    fn offer_exile_cast_face(
        &mut self,
        card: ObjId,
        alt: AltCast,
        p: PlayerId,
        fits: &dyn Fn(&Self, crate::card::CardRef) -> bool,
        shown: ObjId,
    ) -> Option<crate::card::CardRef> {
        let casts = self.effect_casts(p, card, alt, fits);
        if casts.is_empty() || !self.ask_effect_cast(p, shown, &casts) {
            return None;
        }
        let face = self.choose_effect_cast(p, card, &casts);
        self.exile_casts
            .get_or_insert_with(Box::default)
            .pending
            .push((p, card, alt));
        Some(face)
    }

    /// The object `card` was before the resolution under way moved it: a
    /// decision is asked with the game as it was then, where the new object
    /// (CR 400.7) doesn't exist yet and has no name.
    fn before_resolution(&self, card: ObjId) -> ObjId {
        let mut id = card;
        for m in self.this_way.iter().flat_map(|log| log.moved.iter().rev()) {
            if m.new == id {
                id = m.old;
            }
        }
        id
    }

    /// `offer_exile_cast_by`, the decision naming `shown` (the encoded card
    /// a copy is made of, which exists before the resolution began).
    pub(super) fn offer_exile_cast_shown(
        &mut self,
        card: ObjId,
        alt: AltCast,
        p: PlayerId,
        shown: ObjId,
    ) -> bool {
        self.offer_exile_cast_face(card, alt, p, &|_, _| true, shown)
            .is_some()
    }

    /// `offer_exile_cast_by`, cast as `face` (transformed, CR 712.11a),
    /// the decision naming `shown`; the caller remembers the face.
    pub(super) fn offer_exile_cast_as(
        &mut self,
        card: ObjId,
        alt: AltCast,
        p: PlayerId,
        face: crate::card::CardRef,
        shown: ObjId,
    ) -> bool {
        if !self.exile_castable_as(p, card, alt, face) {
            return false;
        }
        let k = self.choose_mid(
            p,
            DecisionKind::CastFromExile { card: shown },
            vec![Choice::Accept, Choice::Decline],
        );
        if k == 0 {
            self.exile_casts
                .get_or_insert_with(Box::default)
                .pending
                .push((p, card, alt));
            true
        } else {
            false
        }
    }

    /// CR 702.60a: the player may reveal the top N cards, which stay in the
    /// library (CR 701.20b); if they do, each with the source's name may be
    /// cast without paying its mana cost, and the rest go on the bottom in
    /// the order the player chooses (CR 401.4).
    fn ripple(&mut self, ctx: &EffectCtx) {
        let p = ctx.controller;
        let def = self
            .objects
            .get(ctx.source)
            .map(|o| o.def)
            .or_else(|| self.lki.get(&ctx.source).map(|l| l.object.def));
        let Some(def) = def else {
            return;
        };
        let d = self.pool.get(def);
        // A granted ripple ("Spells you cast have ripple 4.") carries its N
        // in the trigger.
        let n = if ctx.trigger_amount > 0 {
            u8::try_from(ctx.trigger_amount).unwrap_or(u8::MAX)
        } else {
            d.ripple
        };
        if self.player(p).library.is_empty()
            || self.choose_mid(
                p,
                DecisionKind::YouMay { def },
                vec![Choice::Accept, Choice::Decline],
            ) != 0
        {
            return;
        }
        let library = &self.player(p).library;
        let revealed: Vec<ObjId> = library.iter().rev().take(usize::from(n)).copied().collect();
        for id in &revealed {
            self.reveal_in_library(*id);
        }
        let mut rest = Vec::new();
        let mut cast = Vec::new();
        for id in revealed {
            let same = self.pool.defs_share_name(self.objects[id].def, def);
            if same && self.offer_exile_cast_by(id, AltCast::Free, p) {
                cast.push(id);
            } else {
                rest.push(id);
            }
        }
        for id in cast {
            self.if_uncast(id, crate::state::IfUncast::LibraryBottom);
        }
        self.put_on_bottom_in_order(p, rest);
    }

    /// CR 702.110a: the controller may sacrifice a creature; if they do,
    /// the source's "when this exploits a creature" abilities trigger.
    fn exploit(&mut self, ctx: &EffectCtx) {
        let p = ctx.controller;
        let mut options: Vec<Choice> = self.creatures_of(p).map(Choice::Sacrifice).collect();
        if options.is_empty() {
            return;
        }
        options.push(Choice::Decline);
        let k = self.choose_mid(p, DecisionKind::Edict, options.clone());
        let Choice::Sacrifice(victim) = options[k] else {
            return;
        };
        // "If the creature with exploit isn't on the battlefield as the
        // exploit ability resolves ... its other triggered ability won't
        // trigger" (Silumgar Butcher's ruling). Sacrificing itself, it is.
        // Its abilities are those it has now, not its card's (CR 603.2,
        // 613.1f), and its controller's (CR 603.3a), who may no longer be
        // the player who sacrificed.
        let exploiter = |s: &GameState| {
            let o = s.objects.get(ctx.source)?;
            (o.zone == Zone::Battlefield).then_some(())?;
            Some((
                o.def,
                o.controller,
                s.characteristics(ctx.source)?.abilities,
            ))
        };
        let before = exploiter(self);
        // "Whenever a creature you control exploits a nontoken creature"
        // (Skull Skaab): emitted as the sacrifice happens, so a Skaab that
        // exploits itself still sees it (it looks back in time).
        self.emit(Event::Exploited {
            creature: ctx.source,
            victim,
        });
        self.exploited.push((ctx.source, victim));
        self.sacrifice(victim);
        // Having exploited itself, it is looked back at (CR 603.10a).
        let Some((def, controller, abilities)) = before.and_then(|b| exploiter(self).or(Some(b)))
        else {
            return;
        };
        let pool = std::sync::Arc::clone(&self.pool);
        for a in &abilities {
            if let AbilityDef::Triggered(t) = pool.ability(*a)
                && t.trigger == crate::card::TriggerSpec::Exploits
            {
                self.queue_builtin(controller, *a, ctx.source, def);
                // "the exploited creature's toughness" (Profaner of the
                // Dead): the sacrificed creature is the triggering object,
                // read as it last existed (CR 608.2h).
                if let Some(t) = self.pending_triggers.last_mut() {
                    t.ability.trigger_obj = Some(victim);
                }
            }
        }
    }

    /// CR 702.99a: as a spell with cipher resolves, its controller may
    /// exile it encoded on a creature they control; whether they did.
    #[cold]
    #[inline(never)]
    fn encode(&mut self, spell: ObjId, p: PlayerId) -> bool {
        let options: Vec<Choice> = self
            .creatures_of(p)
            .map(|id| Choice::Target(Target::Object(id)))
            .collect();
        if options.is_empty() {
            return false;
        }
        let def = self.objects[spell].def;
        if self.choose_mid(
            p,
            DecisionKind::YouMay { def },
            vec![Choice::Accept, Choice::Decline],
        ) != 0
        {
            return false;
        }
        let k = self.choose_mid(p, DecisionKind::ChooseCard, options.clone());
        let Choice::Target(Target::Object(creature)) = options[k] else {
            return false;
        };
        let card = self.move_object(spell, Zone::Exile, true);
        self.encoded.push((card, creature));
        // The creature now has the encoded card's trigger (CR 702.99a).
        self.cbump();
        true
    }

    /// CR 702.99a: a creature with encoded cards dealt combat damage to a
    /// player: each encoded card's trigger, controlled by the creature's
    /// controller. Lapsed encodings are dropped (702.99c). An effect that
    /// removed all its abilities took the triggers of the cards encoded
    /// before it (CR 613.7; `layers::own_keywords`), though they stay
    /// encoded: of those it still has, each is one of the latest cards'.
    #[cold]
    #[inline(never)]
    pub(super) fn cipher_triggers(&mut self, creature: ObjId) {
        self.encoded.retain(|(card, c)| {
            self.objects
                .get(*card)
                .is_some_and(|o| o.zone == Zone::Exile)
                && self
                    .objects
                    .get(*c)
                    .is_some_and(|o| matches!(o.zone, Zone::Battlefield | Zone::PhasedOut))
        });
        let cards: Vec<ObjId> = self
            .encoded
            .iter()
            .filter(|(_, c)| *c == creature)
            .map(|(card, _)| *card)
            .collect();
        if cards.is_empty() {
            return;
        }
        let controller = self.objects[creature].controller;
        let ability = self.pool.builtin(crate::card::Builtin::Cipher);
        let has = self
            .characteristics(creature)
            .map_or(0, |c| c.abilities.iter().filter(|a| **a == ability).count());
        for card in cards.iter().copied().skip(cards.len().saturating_sub(has)) {
            let def = self.objects[card].def;
            self.queue_builtin(controller, ability, card, def);
        }
    }

    /// Whether the way `spell` was cast exiles it instead of putting it
    /// into a graveyard as it leaves the stack.
    fn cast_to_be_exiled(&self, spell: ObjId) -> bool {
        self.exiled_off_stack(spell) || self.exiled_for_graveyard(spell)
    }

    /// Whether `spell` is exiled instead of being put anywhere else as it
    /// leaves the stack: no other replacement of a move to a graveyard has
    /// anything to replace.
    fn exiled_off_stack(&self, spell: ObjId) -> bool {
        // CR 702.81a: retrace casts from the graveyard without exiling.
        let o = &self.objects[spell];
        self.flashback_exiles(spell, o)
            // CR 702.127a: an aftermath half cast from a graveyard, by
            // whatever let it be.
            || (o.cast.cast_from() == Some(Zone::Graveyard)
                && self.pool.get(o.def).keywords.contains(Keyword::Aftermath))
    }

    /// Whether what let `spell` be cast says "if that spell would be put
    /// into your graveyard, exile it instead": one replacement of that
    /// move, beside any other (CR 616.1; Nexus of Fate cast for Torrential
    /// Gearhulk).
    pub(crate) fn exiled_for_graveyard(&self, spell: ObjId) -> bool {
        let Some(o) = self.objects.get(spell) else {
            return false;
        };
        o.alt == AltCast::FreeExile
            || self.exile_casts.as_ref().is_some_and(|e| {
                e.riders && e.rider_spells.iter().any(|(s, r)| *s == spell && r.exile)
            })
            // "If a spell cast this way would be put into your graveyard,
            // exile it instead." (Kess, Dissident Mage).
            || !self.grave_cast_spells.is_empty()
                && self
                    .grave_cast_spells
                    .iter()
                    .any(|(s, r)| *s == spell && r.exile)
    }

    /// What of its own may replace the move of `spell`, an instant or
    /// sorcery that resolves, to the graveyard (`OwnWay` bits): 0 for one
    /// that only the way it was cast exiles, which `leave_stack` sees to, or
    /// that only being an Adventure or Omen moves (`finish_adventure`).
    pub(crate) fn own_ways(&self, spell: ObjId) -> u8 {
        let Some(o) = self.objects.get(spell) else {
            return 0;
        };
        if o.cast.copy() || o.ability.is_some() {
            return 0;
        }
        let def = self.pool.get(o.def);
        if !(def.types.contains(CardType::Instant) || def.types.contains(CardType::Sorcery)) {
            return 0;
        }
        // CR 702.34a: flashback exiles it wherever it would go.
        // "put that card into your hand instead of into your graveyard as it
        // resolves" (Soulfire Grand Master) moves it as buyback does.
        let buyback = (o.cast.bought_back()
            || self
                .rare
                .as_ref()
                .is_some_and(|r| r.returning.contains(&spell)))
            && !o.cast.flashback();
        let counter = self.exile_on_resolve.iter().any(|(s, _)| *s == spell);
        let later = self.exile_then_on_resolve.iter().any(|e| e.spell == spell);
        let plot = o.marks & crate::state::OBJ_PLOT_ON_RESOLVE != 0;
        // CR 702.88a: cast from the hand, however it was paid for (free,
        // Omniscience; an alternative cost).
        // Its controller's hand: not an opponent's (Silent-Blade Oni), nor
        // for a player who took the spell (Commandeer).
        let rebound = (o.alt == AltCast::Hand || o.cast.cast_from() == Some(Zone::Hand))
            && o.owner == o.controller
            && (def.keywords.contains(Keyword::Rebound)
                || o.marks & crate::state::OBJ_REBOUND != 0
                // "Instant and sorcery spells you control have rebound."
                // (Cast Through Time).
                || (self.pool.stack_grants
                    && self.cost_change_sources > 0
                    && self.stack_spell_keywords(spell).contains(Keyword::Rebound)));
        let mut ways = 0;
        for (is, way) in [
            (buyback, OwnWay::Buyback),
            (counter, OwnWay::Counter),
            (later, OwnWay::Later),
            (plot, OwnWay::Plot),
            (rebound, OwnWay::Rebound),
        ] {
            if is {
                ways |= way.bit();
            }
        }
        if ways != 0 && self.cast_to_be_exiled(spell) {
            ways |= OwnWay::Cast.bit();
        }
        // CR 715.3d, 720.3d: an Adventure or Omen spell's own move is one
        // more; flashback exiles an Omen wherever it would go.
        if ways != 0
            && o.cast.adventure()
            && !(self.pool.get(o.card).layout == Layout::Omen && self.flashback_exiles(spell, o))
        {
            ways |= OwnWay::Adventure.bit();
        }
        ways
    }

    /// The resolving `spell` goes where one of `ways` or another
    /// replacement effect sends it (CR 616.1), and what that way says
    /// follows happens.
    fn finish_own_way(&mut self, spell: ObjId, ways: u8) {
        let kind = self
            .exile_on_resolve
            .iter()
            .find(|(s, _)| *s == spell)
            .map(|e| e.1);
        self.exile_on_resolve.retain(|(s, _)| *s != spell);
        let (controller, owner) = (self.objects[spell].controller, self.objects[spell].owner);
        let (new, way) = self.leave_resolved(spell, ways);
        // One effect replaces the move; the others then have nothing to
        // replace.
        let later = self
            .exile_then_on_resolve
            .iter()
            .position(|e| e.spell == spell)
            .map(|i| self.exile_then_on_resolve.swap_remove(i));
        self.exile_then_on_resolve.retain(|e| e.spell != spell);
        // An Omen, shuffled in (CR 720.3d).
        if way == Some(OwnWay::Adventure) && self.is_in(new, Zone::Library) {
            self.shuffle_library(owner);
            return;
        }
        if self.objects.get(new).is_none_or(|o| o.zone != Zone::Exile) {
            return;
        }
        match way {
            // "exile that card with a dream counter on it instead of
            // putting it into your graveyard as it resolves" (CR 608.2n).
            Some(OwnWay::Counter) => {
                if let (Some(kind), Some(o)) = (kind, self.objects.get_mut(new)) {
                    o.add_counters(kind, 1);
                }
            }
            // "exile that card instead of putting it into your graveyard
            // as it resolves. If you do, return it to your hand at the
            // beginning of the next end step." (Feather).
            Some(OwnWay::Later) => {
                let Some(e) = later else { return };
                // The link lets the delayed trigger take the card from
                // exile (`return_to_hand_effect`).
                self.link_exile(e.source, new, false);
                let ctx = EffectCtx {
                    created: Some(new),
                    trigger_obj: Some(new),
                    ..EffectCtx::new(e.source, e.controller)
                };
                self.delayed_effect(
                    &ctx,
                    e.then,
                    crate::card::Recipient::TriggeringObject,
                    false,
                    false,
                );
            }
            // "exile that spell instead of putting it into your graveyard
            // as it resolves. If you do, it becomes plotted."
            Some(OwnWay::Plot) => self.mark_plotted(new),
            Some(OwnWay::Rebound) => self.rebound(new, controller),
            Some(OwnWay::Adventure) => self.go_on_adventure(new, controller, owner),
            Some(OwnWay::Buyback | OwnWay::Cast) | None => {}
        }
    }

    /// Exile the spell `id` from the stack: the object it is in exile. A
    /// copy of a spell ceases to exist instead (CR 704.5e, 707.10a), and
    /// `id` then names nothing.
    pub(super) fn exile_from_stack(&mut self, id: ObjId) -> ObjId {
        if self.objects[id].cast.copy() {
            self.remove_from_game(id);
            return id;
        }
        self.move_object(id, Zone::Exile, true)
    }

    /// `spell` leaves the stack for its owner's graveyard, or where the way
    /// it was cast puts it instead (CR 702.34a: with flashback, exile).
    pub(super) fn leave_stack(&mut self, spell: ObjId) {
        // CR 704.5e: a copy of a spell ceases to exist off the stack. What it
        // did may have triggered an ability that asks who controlled it
        // ("that source's controller", CR 608.2h).
        if self.objects[spell].cast.copy() {
            self.remember_countered(spell);
            self.remove_from_game(spell);
            return;
        }
        let zone = if self.exiled_off_stack(spell) {
            Zone::Exile
        } else if self.exiled_for_graveyard(spell) {
            self.leave_resolved(spell, OwnWay::Cast.bit());
            return;
        } else if self.exile_casts.as_ref().is_some_and(|e| {
            e.riders && e.rider_spells.iter().any(|(s, r)| *s == spell && r.bottom)
        }) {
            // "If that spell would be put into a graveyard, put it on the
            // bottom of its owner's library instead." (CR 614.1a).
            self.move_object(spell, Zone::Library, false);
            return;
        } else {
            Zone::Graveyard
        };
        self.move_object(spell, zone, true);
    }

    /// CR 602: activated abilities of permanents `p` controls whose costs
    /// can be paid and whose targets exist. An ability with a "sacrifice a
    /// Goblin" cost is offered once per permanent that could be sacrificed.
    #[allow(clippy::too_many_lines)] // one check per cost kind
    fn activation_options(
        &self,
        p: PlayerId,
        sorcery_timing: bool,
        sources: &LazySources<'_>,
        options: &mut Vec<Choice>,
    ) {
        let grants = self.grants_exist();
        if self.activated_sources == 0 && !grants && self.emblems.is_empty() {
            return;
        }
        let pool = self.player(p).mana_pool;
        let life = self.player(p).life;
        // An emblem's own (CR 114.4: they work from the command zone;
        // Karn, Living Legacy).
        let emblems = self.emblems.iter().copied().filter(|id| {
            let o = &self.objects[*id];
            o.controller == p && self.flags_of(o).has_activated()
        });
        // CR 602.1: "Any player may activate this ability." on another
        // player's permanent.
        // One it has from another card is as much for them (CR 602.1b:
        // Necrotic Ooze with Squallmonger's).
        let gained = grants && self.pool.foreign_activated;
        let foreign: Vec<ObjId> = if self.foreign_activated_sources > 0 || gained {
            let gains = |id: ObjId| {
                gained
                    && self.characteristics(id).is_some_and(|c| {
                        c.abilities.iter().any(|a| {
                            matches!(self.pool.ability(*a),
                                AbilityDef::Activated(ab) if ab.activators.is_some())
                        })
                    })
            };
            self.battlefield
                .iter()
                .copied()
                .filter(|id| {
                    let o = &self.objects[*id];
                    o.controller != p && (self.flags_of(o).has_foreign_activated() || gains(*id))
                })
                .collect()
        } else {
            Vec::new()
        };
        for id in self.permanents_of(p).chain(foreign).chain(emblems) {
            let o = &self.objects[id];
            if !grants && !self.flags_of(o).has_activated() {
                continue;
            }
            let own = o.controller == p;
            let Some(c) = self.characteristics(id) else {
                continue;
            };
            // With abilities granted every permanent is looked at.
            if grants
                && !c
                    .abilities
                    .iter()
                    .any(|a| matches!(self.pool.ability(*a), AbilityDef::Activated(_)))
            {
                continue;
            }
            let all_sources: &Sources = sources;
            // Restricted mana that may be spent on this source's abilities
            // first (CR 106.6).
            let restricted = self.with_restricted(
                p,
                all_sources,
                Spend::Ability(Some(&c), crate::card::SpendWays::default()),
            );
            let source_sources = restricted.as_ref().unwrap_or(all_sources);
            let sick = self.summoning_sick(o, &c);
            // CR 602.5: "its activated abilities can't be activated"
            // (Arrest), or all but its mana abilities (CR 605.1a).
            let barred = c.has(Keyword::CantActivate);
            let barred_nonmana = c.has(Keyword::CantActivateNonMana);
            for (i, a) in c.abilities.iter().enumerate() {
                let AbilityDef::Activated(ab) = self.pool.ability(*a) else {
                    continue;
                };
                if barred || (barred_nonmana && !ab.is_mana_ability()) {
                    continue;
                }
                // Another instance of one offered already: the same choice
                // (`uses_spent` counts the instances).
                if c.abilities.iter().take(i).any(|x| x == a) {
                    continue;
                }
                // CR 602.1: who may activate it.
                let allowed = match ab.activators {
                    None => own,
                    Some(crate::card::Who::Opponents) => !own,
                    Some(_) => true,
                };
                if !allowed {
                    continue;
                }
                // An ability of a card in another zone isn't a permanent's.
                if ab.from_hand || (ab.from_graveyard && !ab.also_battlefield) || ab.from_exile {
                    continue;
                }
                // Its {T} can't be paid (below), unless it may cost {0}
                // instead (`activation_free`): no need to ask the rest.
                if ab.cost.tap && (o.tapped || sick) && !ab.cycling && !ab.is_equip() {
                    continue;
                }
                // Timing, the ability's restrictions, and its uses.
                if !self.activation_permitted(p, id, *a, ab, sorcery_timing) {
                    continue;
                }
                // "Reveal the creature type you chose": only its chooser.
                if ab.cost.reveal_chosen && !self.secret_choosers.contains(&(id, p)) {
                    continue;
                }
                // "X is the mana value of that card": none exiled, no X.
                if ab.cost.x_exiled_mv && self.exiled_by(id, self.lent(id, *a)).next().is_none() {
                    continue;
                }
                // "You may pay {0} rather than pay the equip cost": as for
                // cycling (`hand_ability_options`).
                if let Some(free) = self.free_activation(id, ab, p) {
                    let mut req = self.activation_mana(id, &free, p);
                    if self.target_reduces(&free) {
                        req = self.cheapest_target_mana(p, id, &free, req);
                    }
                    if self.payable(p, source_sources, &pool, &req, life, Some(id))
                        && self.free_targets_available(
                            p,
                            &free.targets,
                            free.free_targets,
                            Some(id),
                            None,
                        )
                    {
                        options.push(Choice::Activate {
                            source: id,
                            ability: *a,
                            sacrifice: None,
                            discard: None,
                        });
                    }
                    if ab.cost.sacrifice.is_none() && ab.cost.discard == 0 {
                        continue;
                    }
                }
                // CR 302.6: a creature's {T} needs it to have been controlled
                // since the turn began.
                if ab.cost.tap && (o.tapped || sick) {
                    continue;
                }
                // CR 107.6: {Q} untaps a tapped source.
                // One that can't become untapped can't pay it (CR 118.3).
                if ab.cost.untap && (!o.tapped || sick || c.has(Keyword::CantBecomeUntapped)) {
                    continue;
                }
                let mut req = self.activation_mana(id, ab, p);
                // A cost that depends on the target: the cheapest target.
                // `pool.equip_discounts` holds for the whole corpus; a
                // discount for the target applies only to an equip ability
                // or an Equipment's (`reduce_for_target`), so the others
                // skip listing the targets.
                if self.target_reduces(ab)
                    && (self.target_taxed(ab)
                        || ab.is_equip()
                        || c.has_subtype(crate::card::Subtype::EQUIPMENT)
                        || ab
                            .reduction
                            .as_ref()
                            .is_some_and(|r| r.target.is_some() || r.per_target.is_some()))
                {
                    req = self.cheapest_target_mana(p, id, ab, req);
                }
                // CR 701.67a: artifacts and creatures help pay a waterbend
                // cost.
                // Restricted mana for this kind of ability (power-up,
                // equip, a Class level, a cost with {X}): its own sources.
                let kind_sources: Option<Sources>;
                let sources = if self.restricted_mana_possible() {
                    let ways = crate::card::SpendWays::of_ability(ab)
                        .with(crate::card::SpendWays::of_requirement(&req).0);
                    kind_sources = if ways.0 == 0 {
                        None
                    } else {
                        self.with_restricted(p, all_sources, Spend::Ability(Some(&c), ways))
                    };
                    kind_sources.as_ref().unwrap_or(source_sources)
                } else {
                    source_sources
                };
                let bent: Sources;
                let sources = if ab.cost.waterbend || ab.cost.convoke {
                    bent = sources
                        .iter()
                        .copied()
                        .chain(self.cost_tap_helpers(
                            p,
                            &ab.cost,
                            u32::from(ab.cost.x_not_zero),
                            req.generic,
                            ab.cost.tap.then_some(id),
                        ))
                        .collect();
                    &bent
                } else {
                    sources
                };
                // A source tapped as a cost cannot also tap for mana, nor one
                // sacrificed as a cost be sacrificed for mana.
                let least_x = u32::from(ab.cost.x_not_zero);
                let payable = if req.total() > 0 && ab.cost.takes_beside_mana() {
                    self.ability_rest_payable(p, id, ab, least_x, (None, None), sources, &req)
                } else if ab.cost.tap {
                    let rest = without(sources, &[id]);
                    self.payable(p, &rest, &pool, &req, life, Some(id))
                } else {
                    self.payable(p, sources, &pool, &req, life, Some(id))
                };
                if !payable {
                    continue;
                }
                let rest_pays =
                    |chosen| self.ability_rest_payable(p, id, ab, least_x, chosen, sources, &req);
                if !self.free_targets_available(p, &ab.targets, ab.free_targets, Some(id), None)
                    || !self.ability_x_available(p, id, ab)
                {
                    continue;
                }
                // A modal ability needs a mode it can choose (CR 700.2).
                if let [crate::card::Effect::Modes(modes)] = ab.effects.as_slice()
                    && !modes.iter().enumerate().any(|(i, m)| {
                        !self.mode_used(id, *a, i, m) && self.mode_targets_available(p, m, Some(id))
                    })
                {
                    continue;
                }
                // Creatures that also have to tap for the mana don't crew
                // (CR 601.2h).
                if ab.cost.crew > 0
                    && (self.crew_power(p, id, CrewWay::of(ab)) < ab.cost.crew
                        || req.total() > 0
                            && self
                                .crew_picks(p, id, ab.cost.crew, CrewWay::of(ab), &[], |crew| {
                                    self.tapping_pays(p, id, ab, sources, &req, crew)
                                })
                                .is_none())
                {
                    continue;
                }
                if let Some((k, n)) = ab.cost.remove_counters
                    && ab.cost.remove_among.is_none()
                    && if ab.cost.remove_from_creature {
                        self.counter_cost_creature(p, k, n).is_none()
                    } else if ab.cost.remove_time {
                        self.time_counter_bearers(p).next().is_none()
                    } else {
                        o.counters(k) < n
                    }
                {
                    continue;
                }
                if ab.cost.energy > self.player(p).energy {
                    continue;
                }
                // "Put a -1/-1 counter on this creature" can't be paid
                // where the counter can't be put (CR 118.3).
                if let Some((k, _)) = ab.cost.put_counters
                    && self.counters_denied(id, k)
                {
                    continue;
                }
                // CR 701.68b: blighting needs a creature to put counters
                // on; CR 701.59b: collecting evidence, enough mana value.
                if !self.other_costs_payable(p, &ab.cost, id) {
                    continue;
                }
                if ab.cost.life > 0
                    && self.payable_ability_life(p, ab)
                        < i32::try_from(ab.cost.life).unwrap_or(i32::MAX)
                {
                    continue;
                }
                // CR 606.5: a −N cost needs N loyalty; a +N cost can't be
                // paid where the counters can't be put (CR 118.3;
                // Solemnity's ruling, a planeswalker that is a creature).
                if ab.is_loyalty() {
                    let mut net = ab.cost.loyalty;
                    if self.player_static_sources > 0 {
                        net += i32::from(self.loyalty_cost_add(p, id));
                    }
                    let need = u32::try_from(-net).unwrap_or(0);
                    if o.counters(CounterKind::Loyalty) < need
                        || (net > 0 && self.counters_denied(id, CounterKind::Loyalty))
                    {
                        continue;
                    }
                }
                // "Exile one or more creature cards from your graveyard"
                // (Corpseweft): X at least 1, so at least one.
                if let Some(g) = &ab.cost.exile_cards
                    && self.exile_candidates(p, g, id).len()
                        < (g.n as usize).max(usize::from(g.x && ab.cost.x_not_zero))
                {
                    continue;
                }
                // One option per way to pay the costs that need a choice
                // (most abilities have none: the one `None`, held inline).
                let sacrifices: SmallVec<[Option<ObjId>; 4]> = match &ab.cost.sacrifice {
                    // An ability naming the Aura or Equipment granting it:
                    // one per granter (CR 113.2c), carried in the choice;
                    // "Sacrifice Blazing Torch" needs it to be yours.
                    _ if self.pool.ability_names_granter(*a) => {
                        // "Sacrifice Blazing Torch" needs it to be yours (CR
                        // 701.21a); "Tap Fishing Pole" needs it untapped;
                        // "Unattach Leonin Bola" doesn't care who controls it.
                        let granter_cost = ab.cost.sacrifice == Some(SacCost::Granter);
                        let mine = (granter_cost
                            && ab.cost.chosen == crate::card::ChosenCost::Sacrifice)
                            .then_some(p);
                        let mut g = self.granters_of(id, *a, mine);
                        // Nor may one be that no cost may sacrifice
                        // (Yasharn).
                        if mine.is_some() {
                            g.retain(|g| {
                                self.may_sacrifice_for(*g, crate::card::PaidFor::CastOrActivate)
                            });
                        }
                        if granter_cost && ab.cost.chosen == crate::card::ChosenCost::Tap {
                            g.retain(|g| !self.objects[*g].tapped);
                        }
                        // One gained from another creature may have been
                        // unattached since.
                        if granter_cost && ab.cost.chosen == crate::card::ChosenCost::Unattach {
                            g.retain(|g| self.objects[*g].attached_to.is_some());
                        }
                        if g.is_empty() {
                            continue;
                        }
                        g.into_iter().map(Some).collect()
                    }
                    None | Some(SacCost::This | SacCost::Granter) => smallvec::smallvec![None],
                    // "Sacrifice X Goats", "Tap X untapped artifacts you
                    // control": X is announced after, and the engine
                    // picks them as the cost is paid (CR 602.2b).
                    // "Exile one or more ... with total mana value X": not
                    // without one.
                    Some(SacCost::Filter(f)) if ab.cost.sacrifice_any == 5 => {
                        if self.cost_mv_totals(p, f, id) == 0 {
                            continue;
                        }
                        smallvec::smallvec![None]
                    }
                    Some(SacCost::Filter(_)) if ab.cost.sacrifice_any > 0 => {
                        smallvec::smallvec![None]
                    }
                    Some(SacCost::Filter(_)) if ab.cost.taps_chosen() => {
                        SmallVec::from_vec(self.tap_cost_options(p, ab, id, sources))
                    }
                    Some(SacCost::Filter(f)) => {
                        let mut c = self.sacrifice_candidates(
                            p,
                            f,
                            id,
                            ab.cost.sacrifices_for(crate::card::PaidFor::CastOrActivate),
                        );
                        if req.total() > 0 && ab.cost.returns_tapped() {
                            c.extend(self.returns_tapped_for_mana(p, f, id));
                        }
                        // "{Q}, Untap two tapped blue creatures you
                        // control" (Crackleburr): the source, untapped by
                        // {Q}, isn't one of them.
                        if ab.cost.chosen == crate::card::ChosenCost::Untap {
                            c.retain(|cand| !(ab.cost.untap && *cand == id));
                            self.retain_untappable(&mut c);
                        }
                        // "Unattach this Equipment": only while attached
                        // (CR 118.3).
                        if ab.cost.chosen == crate::card::ChosenCost::Unattach {
                            c.retain(|cand| self.objects[*cand].attached_to.is_some());
                        }
                        if c.len() < ab.cost.chosen_count() {
                            continue;
                        }
                        // "Sacrifice three artifact tokens with different
                        // names": that many names among them.
                        if ab.cost.different_names {
                            let mut defs: SmallVec<[_; 8]> = SmallVec::new();
                            for cand in &c {
                                let def = self.objects[*cand].def;
                                if !defs.contains(&def) {
                                    defs.push(def);
                                }
                            }
                            if defs.len() < ab.cost.chosen_count() {
                                continue;
                            }
                        }
                        // CR 602.2b, 601.2g-h: a Treasure sacrificed for the
                        // cost can't also be sacrificed for its mana.
                        if ab.cost.gives_up_chosen()
                            && req.total() > 0
                            && c.iter().any(|cand| self.leaves_for_mana(*cand))
                        {
                            c.retain(|cand| rest_pays((Some(*cand), None)));
                        }
                        // "Sacrifice a creature you control with mana value
                        // X": the sacrificed permanent's mana value is X,
                        // so only one some target fits with (CR 601.2c).
                        if ab.cost.sacrifice_sets_x() {
                            c.retain(|cand| {
                                let mv = self.mana_value(&self.objects[*cand]);
                                ab.targets
                                    .iter()
                                    .all(|spec| self.x_fits_from(p, *spec, id, id, mv))
                            });
                        }
                        c.into_iter().map(Some).collect()
                    }
                };
                let discards: SmallVec<[Option<ObjId>; 4]> = if ab.cost.discard > 0 {
                    let mut c: SmallVec<[Option<ObjId>; 4]> = self
                        .discard_candidates(p, ab.cost.discard_filter.as_ref(), id)
                        .into_iter()
                        .map(Some)
                        .collect();
                    // "Discard two artifact cards" (Psychic Overload): that
                    // many to choose from (CR 602.2b, 118.3).
                    if c.len() < ab.cost.discard as usize {
                        c.clear();
                    }
                    // "Discard a card at random": no choice to offer; the
                    // card is picked as the cost is paid.
                    if ab.cost.discard_random {
                        c.truncate(1);
                    }
                    // "Discard a card with mana value X": the card's mana
                    // value is X, so only one some target fits with (CR
                    // 601.2c).
                    if ab.cost.discard_sets_x() {
                        c.retain(|cand| {
                            cand.is_some_and(|cand| {
                                let mv = self.mana_value(&self.objects[cand]);
                                ab.targets
                                    .iter()
                                    .all(|spec| self.x_fits_from(p, *spec, id, id, mv))
                            })
                        });
                    }
                    // "{X}, Discard a card with mana value X": X of the
                    // mana has to be payable too.
                    if ab.cost.discards_mana_value_x() {
                        c.retain(|cand| {
                            let about = Some((id, ab));
                            !self
                                .x_options_for(id, p, about, &ab.targets, (None, *cand))
                                .is_empty()
                        });
                    }
                    // Nor can a card exiled for its mana be discarded
                    // (Simian Spirit Guide).
                    if req.total() > 0
                        && !ab.cost.discard_random
                        && c.iter().flatten().any(|cand| self.exiled_for_mana(*cand))
                    {
                        c.retain(|cand| rest_pays((None, *cand)));
                    }
                    c
                } else {
                    smallvec::smallvec![None]
                };
                if discards.is_empty() {
                    continue;
                }
                for sacrifice in &sacrifices {
                    for discard in &discards {
                        options.push(Choice::Activate {
                            source: id,
                            ability: *a,
                            sacrifice: *sacrifice,
                            discard: *discard,
                        });
                    }
                }
            }
        }
    }

    /// The Auras and Equipment that grant `obj` ability `a`
    /// (`Recipient::Granter`), those controlled by `controller` if given:
    /// each grant is its own ability (CR 113.2c). They are attached to
    /// `obj`, or to what it has the ability from ("has all activated
    /// abilities of ...": the name still means the granter, CR 201.5a).
    /// Only for abilities that name their granter, so the battlefield scan
    /// is rare.
    #[cold]
    #[inline(never)]
    pub(super) fn granters_of(
        &self,
        obj: ObjId,
        a: crate::card::AbilityId,
        controller: Option<PlayerId>,
    ) -> SmallVec<[ObjId; 2]> {
        let mut out = SmallVec::new();
        // The objects looked at: those lending the ability join as found.
        let mut hosts: SmallVec<[ObjId; 4]> = smallvec::smallvec![obj];
        let mut next = 0;
        while let Some(&host) = hosts.get(next) {
            next += 1;
            let mut wiped: Option<crate::ids::Timestamp> = None;
            for gear in self.battlefield.iter().copied() {
                if self.objects[gear].attached_to == Some(host)
                    && self.characteristics(gear).is_some_and(|c| {
                        c.abilities.iter().any(|s| {
                            let AbilityDef::Static(st) = self.pool.ability(*s) else {
                                return false;
                            };
                            let gives = st.parts.contains(&Modification::AddAbility(a));
                            if gives && st.parts.contains(&Modification::RemoveAllAbilities) {
                                wiped = wiped.max(Some(self.objects[gear].timestamp));
                            }
                            gives
                        })
                    })
                    && !out.contains(&gear)
                {
                    out.push(gear);
                }
            }
            // One that makes the host lose all abilities takes those older
            // ones gave (Heliod's Punishment's rulings; CR 613.7).
            if let Some(t) = wiped {
                out.retain(|g| {
                    self.objects[*g].attached_to != Some(host) || self.objects[*g].timestamp >= t
                });
            }
            // Gained until end of turn (Quicksilver Elemental).
            for lent in &self.lent_granters {
                if lent.by == host
                    && lent.ability == a
                    && !out.contains(&lent.granter)
                    && self.is_in(lent.granter, Zone::Battlefield)
                {
                    out.push(lent.granter);
                }
            }
            if self.pool.lends_activated {
                for lender in self.lenders_of(host, a) {
                    if !hosts.contains(&lender) {
                        hosts.push(lender);
                    }
                }
            }
        }
        if let Some(player) = controller {
            out.retain(|g| self.objects[*g].controller == player);
        }
        out
    }

    /// Whether permanent `id` has an activated mana ability: printed
    /// (`DefFlags::MANA_ABILITY`) or granted ("Equipped creature has '{T},
    /// Sacrifice this artifact: Add three mana of any one color.'", Lotus
    /// Ring). The characteristics are read only while grants exist.
    pub(super) fn has_mana_ability_now(&self, id: ObjId) -> bool {
        let Some(o) = self.objects.get(id) else {
            return false;
        };
        self.flags_of(o).has_mana_ability()
            || (self.grants_exist()
                && self.characteristics(id).is_some_and(|c| {
                    c.abilities.iter().any(|a| {
                        matches!(self.pool.ability(*a), AbilityDef::Activated(ab)
                            if ab.is_mana_ability())
                    })
                }))
    }

    /// CR 509.1h: `p`'s unblocked attacking creatures; none until
    /// blockers are declared (before then, attackers are neither blocked
    /// nor unblocked).
    pub(super) fn unblocked_attackers(&self, p: PlayerId) -> SmallVec<[ObjId; 4]> {
        let declared = matches!(
            self.step,
            crate::turn::Step::DeclareBlockers
                | crate::turn::Step::FirstStrikeDamage
                | crate::turn::Step::CombatDamage
                | crate::turn::Step::EndOfCombat
        );
        match &self.combat {
            Some(cb) if declared => cb
                .attackers
                .iter()
                .filter(|a| !a.blocked && self.objects.get(a.id).is_some_and(|o| o.controller == p))
                .map(|a| a.id)
                .collect(),
            _ => SmallVec::new(),
        }
    }

    /// The Equipment granting the ability `obj` is about to be unattached
    /// for its cost: whether from a Ninja (`GrantedBy::from_ninja`).
    #[cold]
    #[inline(never)]
    fn note_unattached_from(&mut self, obj: ObjId) {
        let Some(i) = self.granters.iter().position(|g| g.ability == obj) else {
            return;
        };
        let host = self
            .objects
            .get(self.granters[i].granter)
            .and_then(|g| g.attached_to);
        self.granters[i].from_ninja = self.pool.subtype_lookup("Ninja").is_some_and(|n| {
            host.and_then(|h| self.characteristics(h))
                .is_some_and(|c| c.has_subtype(n))
        });
    }

    /// CR 602.2a: announce an activated ability; it goes on the stack and
    /// its targets are chosen next (`Flow::Casting`), then costs are paid
    /// (`finish_activation`).
    #[allow(clippy::too_many_lines)] // one check per way an ability can't be activated
    pub(super) fn activate(
        &mut self,
        player: PlayerId,
        source: ObjId,
        ability: AbilityId,
        sacrifice: Option<ObjId>,
        discard: Option<ObjId>,
    ) {
        self.consecutive_passes = 0;
        let def = self.objects[source].def;
        // "a loyalty ability of a planeswalker" (The Chain Veil).
        if matches!(self.pool.ability(ability), AbilityDef::Activated(a) if a.is_loyalty())
            && self.is_planeswalker(source)
        {
            self.log_event(crate::card::TurnEvent::LoyaltyActivated, player, 1);
        }
        if matches!(self.pool.ability(ability),
            AbilityDef::Activated(a) if a.keyword == Some(ActivatedKeyword::Exhaust))
        {
            self.log_event(crate::card::TurnEvent::ExhaustActivated, player, 1);
        }
        // CR 701.67c: an ability with a waterbend cost.
        if matches!(self.pool.ability(ability), AbilityDef::Activated(a) if a.cost.waterbend) {
            self.note_bend(player, crate::card::KeywordAction::Waterbend);
        }
        let pool = std::sync::Arc::clone(&self.pool);
        if let AbilityDef::Activated(a) = pool.ability(ability) {
            if a.is_loyalty() {
                self.loyalty_activated.push(source);
            } else if !self.walkers_activated.contains(&source)
                && self
                    .characteristics(source)
                    .is_some_and(|c| c.types.contains(crate::card::CardType::Planeswalker))
            {
                self.walkers_activated.push(source);
            }
            if a.per_turn > 0
                || a.keyword == Some(ActivatedKeyword::Boast)
                || a.counted
                || self.once_granted(source, ability)
            {
                self.note_borrowed_use(source, ability, false);
                self.activated_once.push((source, ability));
            }
            if a.once_ever || a.keyword.is_some_and(ActivatedKeyword::once_ever) {
                self.note_borrowed_use(source, ability, true);
                self.activated_ever.push((source, ability));
            }
        }
        let timestamp = self.tick();
        let obj = self.objects.insert(GameObject {
            def,
            card: def,
            except: None,
            cast: CastInfo::default(),
            kind: ObjKind::Ability,
            owner: player,
            controller: player,
            zone: Zone::Stack,
            tapped: false,
            damage: 0,
            deathtouch_damage: false,
            controlled_since_turn_start: false,
            marks: 0,
            chosen: Chosen::None,
            alt: crate::state::AltCast::None,
            timestamp,
            targets: SmallVec::new(),
            counters: SmallVec::new(),
            attached_to: None,
            ability: Some(StackAbility {
                ability,
                source,
                def,
                trigger_obj: None,
                trigger_player: None,
                trigger_amount: 0,
            }),
            revealed: 0,
            sized: crate::state::TokenSize::PRINTED,
        });
        self.stack.push(obj);
        self.bump();
        // "Sacrifice a creature you control with mana value X": X is the
        // chosen permanent's mana value, known before targets (CR 601.2b).
        if let AbilityDef::Activated(a) = self.pool.ability(ability)
            && a.cost.sacrifice_sets_x()
            && let Some(s) = sacrifice
        {
            let x = self.mana_value(&self.objects[s]);
            self.x_values.push((obj, x));
        }
        // "Discard a card with mana value X": likewise the discarded card's.
        if let AbilityDef::Activated(a) = self.pool.ability(ability)
            && a.cost.discard_sets_x()
            && let Some(d) = discard
        {
            let x = self.mana_value(&self.objects[d]);
            self.x_values.push((obj, x));
        }
        // "Remove all aim counters from Hankyu": the number removed.
        if let AbilityDef::Activated(a) = self.pool.ability(ability)
            && matches!(a.cost.part, Some((crate::card::CostPart::AimCounters, _)))
            && let Some(g) = sacrifice
        {
            let x = self.objects[g].counters(CounterKind::Aim);
            self.x_values.push((obj, x));
        }
        // The grant this instance of the ability came from (CR 113.2c),
        // for its "Blazing Torch" as it resolves.
        if let Some(g) = sacrifice
            && self.pool.ability_names_granter(ability)
        {
            self.granters.push(crate::state::GrantedBy {
                ability: obj,
                granter: g,
                from_ninja: false,
            });
        }
        // CR 602.2b, 601.2b: X in the activation cost is announced before
        // targets are chosen: a mana ability's too (Wizard's Rockets, a
        // storage land's X counters: CR 107.3, 605.3b).
        let has_x = matches!(
            self.pool.ability(ability),
            AbilityDef::Activated(a) if (a.cost.asks_x() && !a.is_mana_ability())
                || ((a.cost.mana.has_x() || a.cost.remove_x || a.cost.sacrifice_any > 0)
                    && a.is_mana_ability())
        );
        // CR 602.2b, 601.2b: a modal activated ability's mode is chosen
        // first.
        let modal = matches!(
            self.pool.ability(ability).effects(),
            [crate::card::Effect::Modes(_)]
        );
        self.flow = if modal {
            crate::state::Flow::ChoosingMode {
                spell: obj,
                sacrifice,
                discard,
            }
        } else if has_x {
            crate::state::Flow::ChoosingX {
                spell: obj,
                sacrifice,
                discard,
            }
        } else {
            crate::state::Flow::Casting {
                spell: obj,
                next_target: 0,
                sacrifice,
                discard,
            }
        };
    }

    /// Whether `source` is a spell paying a beam me up cost (or a card in
    /// a graveyard offered with one): `Some(true)` for one a permanent
    /// gives it (`AltCast::BeamMeUp`, Scotty), `Some(false)` for its own.
    pub(super) fn beams_up(&self, source: ObjId) -> Option<bool> {
        let o = self.objects.get(source)?;
        if o.alt == AltCast::BeamMeUp {
            return Some(true);
        }
        (self.pool.get(o.def).beam_me_up && (o.zone == Zone::Graveyard || o.cast.flashback()))
            .then_some(false)
    }

    /// Whether `p` controls a creature they could return for beam me up
    /// a permanent gives `card` (`AltCast::BeamMeUp`).
    pub(super) fn beam_candidate_exists(&self, p: PlayerId, card: ObjId) -> bool {
        let _ = card;
        self.permanents_of(p).any(|s| {
            self.characteristics(s).is_some_and(|c| c.is_creature())
                && !self.cant_be_beamed_up(s, true)
        })
    }

    /// Whether permanent `id` can't be returned to pay a beam me up cost:
    /// it "can't be beamed up" (Marooned), or (`granted`) it is the only
    /// permanent its controller has that gives cards beam me up ("Scotty
    /// can't be beamed up to cast a spell this way."): beside another, the
    /// other gave the spell its way to be cast.
    pub(super) fn cant_be_beamed_up(&self, id: ObjId, granted: bool) -> bool {
        let Some(c) = self.characteristics(id) else {
            return false;
        };
        let gives = |c: &crate::state::Characteristics| {
            c.abilities.iter().any(|a| {
                matches!(self.pool.ability(*a),
                    AbilityDef::CardGrant(g) if matches!(g.grant, crate::card::GrantedWay::BeamMeUp))
            })
        };
        c.has(crate::card::Keyword::CantBeBeamedUp)
            || granted
                && gives(&c)
                && !self
                    .permanents_of(self.objects[id].controller)
                    .any(|o| o != id && self.characteristics(o).is_some_and(|c| gives(&c)))
    }

    /// Whether X is announced for an additional cost of `spell` alone ("As
    /// an additional cost to cast this spell, pay X life.", Toxic Deluge):
    /// it is still chosen, and paid, when the mana cost isn't (CR 118.9d).
    /// So is a kicker's ("Kicker {X}", Verdeloth the Ancient). With {X} in the mana cost too, X is 0 (CR 107.3b).
    fn x_in_additional_cost(&self, spell: ObjId) -> bool {
        let o = &self.objects[spell];
        if o.kind == ObjKind::Ability || self.pool.get(o.def).mana_cost.has_x() {
            return false;
        }
        let add = self.additional_of(spell);
        add.life_x
            || add.discard_x
            || add.blight_x
            || add.sacrifice_any > 0
            || add.exile_cards.as_ref().is_some_and(|g| g.x)
            || add.sacrifice.is_some() && add.sacrifice_sets_x()
            || add.mana.has_x()
            || o.cast.kicked()
                && self
                    .pool
                    .get(o.def)
                    .kicker
                    .as_ref()
                    .is_some_and(|k| k.has_x())
    }

    /// Whether some cost change in force looks at a spell's mana value, so
    /// a greater X could make `spell`, with {X} in its cost, cheaper (CR
    /// 202.3e, 601.2f).
    fn mana_value_lowers_cost(&self, spell: ObjId) -> bool {
        self.pool.get(self.objects[spell].def).mana_cost.has_x()
            && (self
                .turn_spell_changes
                .iter()
                .any(|t| t.spells.mana_value.is_some())
                || self.cost_changers().iter().any(|src| {
                    self.own_abilities(*src).iter().any(|a| {
                        matches!(self.pool.ability(*a), AbilityDef::CostChange(cc)
                            if cc.spells.mana_value.is_some() || cc.spells.status.bound.is_some())
                    })
                }))
    }

    /// Each creature type `spell`'s last target can have, its own type not
    /// chosen yet, with how many legal targets have it (CR 205.3m).
    pub(super) fn target_types(&self, spell: ObjId) -> Vec<(crate::card::Subtype, u32)> {
        let Some(spec) = self.targets_of(spell).last().copied() else {
            return Vec::new();
        };
        let them: Vec<crate::state::Characteristics> = self
            .legal_targets(self.objects[spell].controller, spec, Some(spell))
            .into_iter()
            .filter_map(|t| match t {
                Target::Object(id) => self.characteristics(id),
                Target::Player(_) => None,
            })
            .collect();
        (0..self.pool.subtype_count())
            .filter_map(|i| u16::try_from(i).ok().map(crate::card::Subtype))
            .filter(|t| t.is_creature_type())
            .map(|t| {
                let n = them.iter().filter(|c| c.has_subtype(t)).count();
                (t, u32::try_from(n).unwrap_or(u32::MAX))
            })
            .filter(|(_, n)| *n > 0)
            .collect()
    }

    /// The values of X the caster can pay for (CR 601.2b, 601.2h), in
    /// increasing order.
    pub(super) fn x_options(&self, spell: ObjId) -> Vec<Choice> {
        if self.objects[spell].alt.x_is_zero()
            && !self.x_in_additional_cost(spell)
            && !(self.objects[spell].alt == AltCast::Granted && self.granted_emerge(spell))
        {
            return vec![Choice::X(0)];
        }
        // An activated ability's X (CR 602.2b): its cost, from the sources
        // that may pay for its source's abilities.
        let ability =
            self.objects[spell]
                .ability
                .and_then(|sa| match self.pool.ability(sa.ability) {
                    AbilityDef::Activated(a) => Some((sa.source, a)),
                    _ => None,
                });
        // What was chosen already for the rest of the cost.
        let chosen = match self.flow {
            crate::state::Flow::ChoosingX {
                spell: s,
                sacrifice,
                discard,
            } if s == spell => (sacrifice, discard),
            _ => (None, None),
        };
        let caster = self.objects[spell].controller;
        self.x_options_for(spell, caster, ability, self.targets_of(spell), chosen)
    }

    /// `x_options` of the spell `spell`, or of `caster` activating
    /// `ability` (its source and the ability), with the targets `targets`
    /// and what was `chosen` already for its cost (to sacrifice, to
    /// discard). An ability may be asked about before it is on the stack:
    /// `spell` is its source then.
    #[allow(clippy::too_many_lines)] // one cap per kind of X cost
    fn x_options_for(
        &self,
        spell: ObjId,
        caster: PlayerId,
        ability: Option<(ObjId, &crate::card::ActivatedAbility)>,
        targets: &[TargetSpec],
        chosen: (Option<ObjId>, Option<ObjId>),
    ) -> Vec<Choice> {
        const MAX_X: u32 = MAX_X_TRIED;
        let sources = match ability {
            Some((source, a)) => {
                let mut s = self.ability_sources(caster, source, a);
                // A source tapped as a cost cannot also tap for mana
                // (Treasure Vault's {X}{X}, {T}).
                if a.cost.tap {
                    s.retain(|(id, _)| *id != source);
                }
                // A waterbend cost's helpers depend on X (`pays_at`).
                if a.cost.convoke {
                    let own = a.cost.tap.then_some(source);
                    s.extend(self.cost_tap_helpers(caster, &a.cost, 0, u32::MAX, own));
                }
                s
            }
            None => self.spell_sources(spell),
        };
        // Mana for "spells with mana value 4 or greater" pays only for an X
        // that makes it so great (CR 202.3e, 601.2b): the sources for each
        // X, the last for any greater one too.
        let by_x: Vec<Sources> = match ability {
            None if !self.additional_of(spell).waterbend => {
                self.at_each_x(spell, caster, |s, _| s.spell_sources(spell))
            }
            _ => Vec::new(),
        };
        let pool = self.player(caster).mana_pool;
        // "X target creatures": X can't exceed the creatures there are to
        // target (CR 601.2c).
        let max_x = match targets.last() {
            Some(s @ TargetSpec::Many(i)) if self.pool.many(*i).min == crate::card::Num::X => {
                // "X target creatures of the creature type of your choice"
                // (Selective Snare): as many as share one.
                let n = if self.pool.get(self.objects[spell].def).type_on_cast {
                    self.target_types(spell)
                        .into_iter()
                        .map(|(_, n)| n)
                        .max()
                        .unwrap_or(0)
                } else {
                    u32::try_from(self.legal_targets(caster, *s, Some(spell)).len())
                        .unwrap_or(MAX_X)
                };
                // "deals 8 damage divided as you choose among X targets":
                // each is dealt at least 1 (CR 601.2d; Meteor Swarm).
                (0..=n)
                    .rev()
                    .find(|x| {
                        self.divided_total_of(spell, self.effects_of(spell), *x)
                            .is_none_or(|t| *x <= t)
                    })
                    .unwrap_or(0)
            }
            _ => MAX_X,
        };
        // "As an additional cost to cast this spell, discard X cards": X
        // can't exceed the other cards in hand.
        let add = self.additional_of(spell);
        let discards = ability.map_or(add, |(_, a)| &a.cost);
        let max_x = if discards.discard_x {
            let n = if ability.is_some() {
                self.discard_candidates(caster, discards.discard_filter.as_ref(), spell)
                    .len()
            } else {
                // (Without the card jump-start or retrace discards, CR
                // 601.2h.)
                self.discards_beside_rider(caster, spell, add)
            };
            max_x.min(u32::try_from(n).unwrap_or(MAX_X))
        } else {
            max_x
        };
        // "blight X. X can't be greater than the greatest toughness among
        // creatures you control." (Soul Immolation).
        let max_x = if add.blight_x && ability.is_none() {
            let t = self
                .blight_candidates(caster)
                .filter_map(|c| self.characteristics(c))
                .map(|c| c.toughness.max(0))
                .max()
                .unwrap_or(0);
            max_x.min(u32::try_from(t).unwrap_or(0))
        } else {
            max_x
        };
        // "X can't be greater than the number of players in the game."
        // (Open the Way).
        let max_x = if ability.is_none() && self.pool.get(self.objects[spell].def).x_max_players {
            max_x.min(u32::try_from(self.players_in_game().count()).unwrap_or(MAX_X))
        } else {
            max_x
        };
        // "Once during each of your turns, you may cast a permanent spell
        // with mana value 2 or less from your graveyard." (Lurrus of the
        // Dream-Den): the spell's X keeps its mana value within the bound
        // (CR 202.3e; Lurrus ruling: "{X}{W} with X as 1 but not as 2").
        let max_x = match ability {
            None => self
                .grave_cast_x_cap(spell)
                .map_or(max_x, |cap| max_x.min(cap)),
            Some(_) => max_x,
        };
        // "Each opponent can't cast noncreature spells with mana value
        // greater than the number of lands that player controls." (Lavinia,
        // Azorius Renegade): X keeps the mana value within the bound.
        let max_x = match ability {
            None if self.player_static_sources > 0 => self
                .lands_x_cap(self.objects[spell].def, caster)
                .map_or(max_x, |cap| max_x.min(cap)),
            _ => max_x,
        };
        // "As an additional cost to cast this spell, pay X life": no more
        // than the caster's life (CR 119.4).
        let life_x = match ability {
            Some((_, a)) => a.cost.life_x,
            None => add.life_x,
        };
        let max_x = if life_x {
            // Karn's Sylex: X is 0 (0 life may be paid).
            max_x.min(u32::try_from(self.payable_cost_life(caster).max(0)).unwrap_or(0))
        } else {
            max_x
        };
        // "You may cast this spell as though it had flash if X is 3 or
        // less." (Silver Scrutiny, CR 601.3e): cast when only a sorcery
        // couldn't be, X is at most that, unless flash from elsewhere
        // (Leyline of Anticipation) lets it be cast then anyway.
        let max_x = match self.pool.get(self.objects[spell].def).flash_if {
            Some(c)
                if ability.is_none()
                    && !self.sorcery_time(caster, Some(spell))
                    && !self.flash_besides_own(caster, spell) =>
            {
                match self.pool.condition(c) {
                    crate::card::StaticCondition::XIs { n, at_least: false } => max_x.min(*n),
                    _ => max_x,
                }
            }
            _ => max_x,
        };
        // "Reveal X red cards from your hand": no more than there are.
        let max_x = match ability {
            Some((source, a)) if a.cost.behold.as_ref().is_some_and(|b| b.x) => {
                let b = a.cost.behold.as_deref().expect("checked");
                let n = self.behold_candidates(caster, b, source).len();
                max_x.min(u32::try_from(n).unwrap_or(MAX_X))
            }
            _ => max_x,
        };
        // "Pay X {E}": no more than the payer's energy (CR 107.14).
        let max_x = match ability {
            Some((_, a)) if a.cost.energy_x => {
                max_x.min(self.player(caster).energy.saturating_sub(a.cost.energy))
            }
            _ => max_x,
        };
        // "−X": no more than its loyalty (CR 606.6).
        let max_x = match ability {
            Some((source, a)) if a.cost.loyalty_x => {
                let n = self
                    .objects
                    .get(source)
                    .map_or(0, |o| o.counters(CounterKind::Loyalty));
                // Carth's additional [+1] nets against the -X (CR 606.4).
                let add = if self.player_static_sources > 0 {
                    u32::from(self.loyalty_cost_add(caster, source))
                } else {
                    0
                };
                max_x.min(n + add)
            }
            _ => max_x,
        };
        // "Remove X ki counters from this creature": no more than it has;
        // "Remove all charge counters from this artifact": exactly that.
        let mut all_x = None;
        let max_x = match ability {
            Some((source, a)) if a.cost.remove_x => {
                let k = a.cost.remove_counters.map_or(CounterKind::Any, |(k, _)| k);
                let n = match &a.cost.remove_among {
                    // "Remove X +1/+1 counters from among creatures you
                    // control": their counters together.
                    Some(f) => self.counters_among_total(caster, f, k, source),
                    None => self.objects.get(source).map_or(0, |o| o.counters(k)),
                };
                if a.cost.remove_all {
                    all_x = Some(n);
                }
                max_x.min(n)
            }
            _ => max_x,
        };
        // "X is the mana value of that card" (Soul Foundry): X isn't
        // chosen; with no card exiled the ability can't be activated.
        if let Some((source, a)) = ability
            && a.cost.x_exiled_mv
        {
            match self.exiled_mv_x(source) {
                Some(mv) => all_x = Some(mv),
                None => return Vec::new(),
            }
        }
        // "sacrifice any number of creatures": no more than there are.
        let max_x = match &add.sacrifice {
            Some(SacCost::Filter(f)) if add.sacrifice_any > 0 && ability.is_none() => {
                let n = self
                    .sacrifice_candidates(
                        caster,
                        f,
                        spell,
                        add.sacrifices_for(crate::card::PaidFor::CastOrActivate),
                    )
                    .len();
                max_x.min(u32::try_from(n).unwrap_or(MAX_X))
            }
            _ => max_x,
        };
        // "Sacrifice X Goats", "Tap X untapped artifacts you control": no
        // more than there are, the source not among those tapped when its
        // own {T} is paid (a tapped source may still be sacrificed:
        // "{T}, Sacrifice one or more artifacts", Radiant Lotus).
        // "Exile one or more other artifacts you control with total mana
        // value X" (Fabrication Foundry): only a total some of them make.
        let totals = match ability {
            Some((source, a)) if a.cost.sacrifice_any == 5 => match &a.cost.sacrifice {
                Some(SacCost::Filter(f)) => Some(self.cost_mv_totals(caster, f, source)),
                _ => Some(0),
            },
            _ => None,
        };
        // "As an additional cost to cast this spell, sacrifice an artifact
        // or creature with mana value X" (Nahiri's Sacrifice): X is the
        // mana value of a permanent that may be sacrificed (CR 601.2b).
        let sac_mvs = match &add.sacrifice {
            Some(SacCost::Filter(f)) if ability.is_none() && add.sacrifice_sets_x() => Some(
                self.sacrifice_candidates(
                    caster,
                    f,
                    spell,
                    add.sacrifices_for(crate::card::PaidFor::CastOrActivate),
                )
                .iter()
                .map(|c| self.mana_value(&self.objects[*c]))
                .filter(|mv| *mv < 64)
                .fold(0u64, |m, mv| m | (1u64 << mv)),
            ),
            _ => None,
        };
        let max_x = match ability {
            Some(_) if totals.is_some() => max_x.min(63),
            Some((source, a)) if a.cost.sacrifice_any > 0 => match &a.cost.sacrifice {
                Some(SacCost::Filter(f)) => {
                    let mut c = self.sacrifice_candidates(
                        caster,
                        f,
                        source,
                        a.cost.sacrifices_for(crate::card::PaidFor::CastOrActivate),
                    );
                    if a.cost.tap && a.cost.taps_chosen() {
                        c.retain(|c| *c != source);
                    }
                    max_x.min(u32::try_from(c.len()).unwrap_or(MAX_X))
                }
                _ => max_x,
            },
            _ => max_x,
        };
        // "exile X cards from your graveyard": no more than there are (an
        // activated ability's cost, or a spell's additional cost).
        let flashback_exile = || {
            self.own_flashback_cost(spell)
                .filter(|fb| fb.exile_cards.is_some())
                .map(|fb| &fb.exile_cards)
        };
        let exile = match ability {
            Some((_, a)) => &a.cost.exile_cards,
            // "Flashback—..., Exile X blue cards from your graveyard."
            None => flashback_exile().unwrap_or(&add.exile_cards),
        };
        let max_x = match exile {
            Some(g) if g.x => {
                let n = self.exile_candidates(caster, g, spell).len();
                max_x.min(u32::try_from(n).unwrap_or(MAX_X))
            }
            _ => max_x,
        };
        // "Flashback—{3}{R}, Remove X loyalty counters from among
        // planeswalkers you control. If you cast this spell this way, X
        // can't be 0." (Light Up the Night).
        let loyalty_x = ability.is_none()
            && self
                .own_flashback_cost(spell)
                .is_some_and(|fb| matches!(fb.part, Some((crate::card::CostPart::LoyaltyX, _))));
        let max_x = if loyalty_x {
            max_x.min(self.loyalty_total(caster))
        } else {
            max_x
        };
        // "with mana value X": only an X some object fits (the targets
        // that follow must be chosen, CR 601.2c).
        let x_specs: SmallVec<[TargetSpec; 2]> = targets
            .iter()
            .copied()
            .filter(|s| self.asks_x(*s))
            .collect();
        // "Tap X untapped artifacts you control", "tap any number of
        // untapped creatures you control": X of them tapped before the mana
        // is paid, so they don't also tap for it.
        let tap_x = match ability {
            Some((_, a)) if a.cost.sacrifice_any > 0 && a.cost.taps_chosen() => {
                a.cost.sacrifice.as_ref()
            }
            None if add.sacrifice_any > 0 && add.taps_chosen() => add.sacrifice.as_ref(),
            _ => None,
        };
        // "This spell costs {3} less to cast if it targets ..." with {X}
        // (Torch Breath), "Spells you cast that target a creature cost {2}
        // less" (Killian): X is chosen before the targets (CR 601.2b-c),
        // so an X the reduction would pay for is offered while there could
        // be such a target; the targets that can't then pay for it are
        // refused (`target_payable`).
        let untargeted = ability.is_none() && self.objects[spell].targets.is_empty();
        // "This spell costs {1} less to cast for each creature tapped this
        // way": a greater X can be cheaper.
        let reduces = ability.is_none()
            && add.sacrifice_any > 0
            && self
                .pool
                .get(self.objects[spell].def)
                .self_cost
                .as_ref()
                .is_some_and(|c| c.times == crate::card::Num::X)
            // "Colorless spells you cast with mana value 7 or greater cost
            // {1} less": likewise.
            || ability.is_none() && self.mana_value_lowers_cost(spell)
            // "waterbend {X}" under Trinisphere: artifacts and creatures
            // pay for X, not for what is added to a total below three.
            || ability.is_none()
                && self.pool.cost_floors
                && add.waterbend
                && add.mana.has_x()
            // "This spell costs {3} less to cast if it targets ..." of a
            // spell with a target of mana value X (Lullmage's Domination):
            // only some X have a target that brings the reduction.
            || untargeted
                && !x_specs.is_empty()
                && (self.pool.get(self.objects[spell].def).target_cost.is_some()
                    || self.pool.target_cost_changes && self.cost_change_sources > 0);
        // CR 702.119a: a granted emerge's cost has the mana cost's {X}
        // (CR 107.3a), lowered by the creature that will be sacrificed.
        let emerge = (ability.is_none() && self.objects[spell].alt == AltCast::Granted)
            .then(|| self.printed(self.objects[spell].def));
        let pays_at = |x: u32| {
            let sources = by_x.get(x as usize).or(by_x.last()).unwrap_or(&sources);
            let req = match ability {
                Some((source, a)) => self.activation_mana_x(source, a, x, caster, &[]),
                None if untargeted => self.open_requirements(spell, x),
                None => self.spell_requirements(spell, x),
            };
            // Whether `req` can be paid from `sources` with the rest of the
            // cost, X included.
            let pays = |sources: &Sources| match ability {
                Some((source, a)) => {
                    self.ability_rest_payable(caster, source, a, x, chosen, sources, &req)
                }
                None => self.spell_rest_payable(spell, x, chosen, sources, &req),
            };
            if let Some(printed) = &emerge {
                let changers = self.cost_changers();
                let cast = self.objects[spell].cast;
                let basis = if untargeted {
                    self.open_basis(spell, x, cast.other_cost(), cast.mode())
                } else {
                    self.spell_basis(spell, x, cast.other_cost(), cast.mode())
                };
                return !self
                    .emerge_options(
                        &basis,
                        &changers,
                        &crate::card::ObjFilter::creatures(),
                        sources,
                        Spend::Spell(printed, spell, crate::card::SpendWays::default()),
                        self.spell_life_at(spell, x),
                    )
                    .is_empty();
            }
            // "waterbend {X}": X of the artifacts and creatures may help
            // (CR 701.67b); none are among the sources before X is known.
            if ability.is_none() && add.waterbend && add.mana.has_x() && x > 0 {
                let mut s = sources.clone();
                s.extend(self.waterbend_sources(caster, x, None));
                return pays(&s);
            }
            if let Some((source, a)) = ability
                && a.cost.waterbend
            {
                let own = a.cost.tap.then_some(source);
                let mut s = sources.clone();
                s.extend(self.cost_tap_helpers(caster, &a.cost, x, req.generic, own));
                return pays(&s);
            }
            if let Some(SacCost::Filter(f)) = tap_x
                && x > 0
            {
                let (src, skip) = ability.map_or((spell, false), |(s, a)| (s, a.cost.tap));
                let pays = |picks: &SmallVec<[ObjId; 4]>| {
                    if let Some((s, a)) = ability {
                        self.tap_cost_pays(caster, a, s, sources, &req, picks)
                    } else {
                        let life = self.spell_life_at(spell, x);
                        self.payable_tapping(caster, sources, &req, picks, life)
                    }
                };
                return self
                    .tap_picks_where(caster, f, src, skip, x as usize, None, sources, pays)
                    .is_some_and(|picks| picks.len() == x as usize && pays(&picks));
            }
            pays(sources)
        };
        let mut blocked = false;
        // A cost that a greater X makes cheaper ("costs {1} less for each
        // creature tapped this way") is tried for every X up to the
        // bound: no more than one per permanent beyond a plain bound.
        let bound = if reduces {
            let more = self.battlefield.len() + sources.len();
            MAX_X.min(30 + u32::try_from(more).unwrap_or(0) + pool.total())
        } else {
            MAX_X
        };
        (0..=max_x.min(bound))
            .filter(|x| {
                if blocked {
                    return false;
                }
                let ok = pays_at(*x);
                // A greater X may let more mana pay (`by_x`).
                if !ok && !reduces && *x as usize + 1 >= by_x.len() {
                    blocked = true;
                }
                ok
            })
            .filter(|x| all_x.is_none_or(|n| *x == n))
            // A ban by mana value judges the spell with its X (CR 202.3e,
            // 601.2e; Sanctum Prelate).
            .filter(|x| {
                ability.is_some()
                    || (self.player_static_sources == 0 && self.cast_bans.is_empty())
                    || !self.spell_cant_be_cast_x(self.objects[spell].def, caster, *x)
            })
            .filter(|x| x_specs.iter().all(|s| self.x_fits(caster, *s, spell, *x)))
            .filter(|x| totals.is_none_or(|t| t & (1u64 << *x) != 0))
            // "{X}, Discard a card with mana value X" (Knollspine
            // Invocation): X is the card's.
            .filter(|x| {
                ability.is_none_or(|(_, a)| {
                    !a.cost.discards_mana_value_x()
                        || chosen
                            .1
                            .is_none_or(|c| self.mana_value(&self.objects[c]) == *x)
                })
            })
            .filter(|x| sac_mvs.is_none_or(|m| *x < 64 && m & (1u64 << *x) != 0))
            // "X can't be 0."; "Sacrifice one or more artifacts" (4).
            .filter(|x| {
                *x > 0
                    || !loyalty_x
                        && !ability
                            .is_some_and(|(_, a)| a.cost.x_not_zero || a.cost.sacrifice_any == 4)
            })
            .map(Choice::X)
            .collect()
    }

    /// The damage or counters `spell` divides among its variable target
    /// group (CR 601.2d), as it is being cast; `None` if it divides
    /// nothing.
    pub(super) fn divided_total(&self, spell: ObjId) -> Option<u32> {
        self.divided_total_of(spell, self.effects_of(spell), self.x_of(spell))
    }

    /// `divided_total` with `effects` as `spell`'s and X as `x`.
    pub(super) fn divided_total_of(&self, spell: ObjId, effects: &[Effect], x: u32) -> Option<u32> {
        // "you may sacrifice an artifact. If you do, this creature deals 4
        // damage divided as you choose among any number of targets"
        // (Kuldotha Flamefiend): the division is announced with the
        // targets all the same.
        fn find(s: &GameState, ctx: &EffectCtx, effects: &[Effect]) -> Option<crate::card::Num> {
            effects.iter().find_map(|e| match e {
                Effect::YouMay(inner) | Effect::IfYouDo(inner) | Effect::IfKicked(inner) => {
                    find(s, ctx, inner)
                }
                // "If X is 6 or more, Shatterskull Smashing deals twice X
                // damage divided as you choose among them instead": both
                // divide among the same targets, and the condition is
                // known as the spell is cast (its X), so the amount
                // divided is the one that will be dealt.
                Effect::Instead {
                    cond: cond @ crate::card::EffectCond::Static(_),
                    base,
                    alt,
                } if find(s, ctx, base).is_some() => {
                    if s.effect_cond_holds(ctx, cond) {
                        find(s, ctx, alt)
                    } else {
                        find(s, ctx, base)
                    }
                }
                // Not kicked, it divides what it prints first (Pollen
                // Remedy: 3, or 6 if kicked).
                Effect::Instead {
                    cond: crate::card::EffectCond::Kicked,
                    base,
                    ..
                } if !s.was_kicked(ctx.source) => find(s, ctx, base),
                // "If this spell was kicked, it deals 10 damage divided as
                // you choose among any number of targets instead" (Fight
                // with Fire): a kicked spell's targets are the
                // replacement's (CR 601.2c).
                Effect::Instead { base, alt, .. } => {
                    find(s, ctx, alt).or_else(|| find(s, ctx, base))
                }
                Effect::DealDamageDivided { amount, .. } => Some(*amount),
                Effect::DistributeCounters { count, .. } => Some(*count),
                // "Prevent the next 4 damage that would be dealt this turn
                // to any number of targets, divided as you choose" (Remedy).
                Effect::CreateReplacement(crate::card::ReplacementAbility {
                    replaces:
                        Replaces::Damage {
                            to: Affects::Targets(_, u8::MAX),
                            ..
                        },
                    replacement: Replacement::PreventNext(n),
                    ..
                }) => Some(*n),
                _ => None,
            })
        }
        let o = &self.objects[spell];
        let ctx = EffectCtx {
            trigger_obj: o.ability.and_then(|a| a.trigger_obj),
            trigger_player: o.ability.and_then(|a| a.trigger_player),
            trigger_amount: o.ability.map_or(0, |a| a.trigger_amount),
            x,
            ..EffectCtx::new(o.ability.map_or(spell, |a| a.source), o.controller)
        };
        let amount = find(self, &ctx, effects)?;
        Some(self.eval_num(amount, &ctx))
    }

    /// The division decision for a spell or ability whose targets are
    /// chosen (CR 601.2d), or `None` once it is settled. One target takes
    /// everything without a question.
    pub(super) fn division_decision(&mut self, spell: ObjId) -> Option<crate::decision::Decision> {
        let specs = self.targets_of(spell);
        if !matches!(specs.last(), Some(TargetSpec::Many(_)))
            || self.divisions.iter().any(|(s, _)| *s == spell)
        {
            return None;
        }
        let first = specs.len() - 1;
        let total = self.divided_total(spell)?;
        let k = self.objects[spell].targets.len().saturating_sub(first);
        if k <= 1 {
            self.divisions
                .push((spell, if k == 1 { vec![total] } else { Vec::new() }));
            return None;
        }
        let options: Vec<Choice> = divisions(total, k)
            .into_iter()
            .map(Choice::Divide)
            .collect();
        Some(crate::decision::Decision {
            player: self.objects[spell].controller,
            kind: DecisionKind::Divide { spell },
            options,
            labels: Vec::new(),
        })
    }

    /// An ability object on the stack has its targets. An activated ability
    /// now pays its costs; a triggered one is done.
    pub(super) fn finish_ability_targets(
        &mut self,
        obj: ObjId,
        sacrifice: Option<ObjId>,
        discard: Option<ObjId>,
    ) {
        self.emit_targeted(obj);
        let activated = self.objects[obj]
            .ability
            .is_some_and(|sa| matches!(self.pool.ability(sa.ability), AbilityDef::Activated(_)));
        if activated {
            self.finish_activation(obj, sacrifice, discard);
        } else {
            self.flow = crate::state::Flow::Priority;
        }
    }

    /// The permanents a stack object targets become its targets (CR 115.?):
    /// "becomes the target of a spell or ability" triggers see it.
    fn emit_targeted(&mut self, obj: ObjId) {
        self.check_crime(obj);
        self.emit_targeted_objects(obj);
    }

    /// CR 700.13: targeting an opponent, anything an opponent controls,
    /// or a card in an opponent's graveyard is a crime, once per spell or
    /// ability however many such targets it has.
    fn check_crime(&mut self, obj: ObjId) {
        let who = self.objects[obj].controller;
        if self.objects[obj].targets.iter().any(|t| match t {
            Target::Player(p) => *p != who,
            Target::Object(id) => self.objects.get(*id).is_some_and(|o| {
                if o.zone == Zone::Graveyard {
                    o.owner != who
                } else {
                    o.controller != who && matches!(o.zone, Zone::Battlefield | Zone::Stack)
                }
            }),
        }) {
            self.log_event(crate::card::TurnEvent::Crime, who, 1);
            self.emit(Event::CommittedCrime { player: who });
            self.note_act(who, None, crate::card::KeywordAction::Crime);
        }
    }

    /// `CardDef::links_target`: the player the ability `obj` targets is its
    /// source's linked player, on the battlefield or as it last existed
    /// (its enters trigger may still be on the stack, or not there yet, as
    /// it leaves).
    fn link_target(&mut self, obj: ObjId) {
        let o = &self.objects[obj];
        // Only the enters trigger: another ability of the permanent's, one
        // granted to it too (Viridian Longbow), names no linked player.
        let Some(sa) = o.ability.filter(|sa| {
            self.pool.get(sa.def).links_target
                && matches!(self.pool.ability(sa.ability), AbilityDef::Triggered(t)
                if matches!(
                    t.trigger,
                    crate::card::TriggerSpec::Enters(crate::card::TriggerObj::This)
                ))
        }) else {
            return;
        };
        let Some(p) = o.targets.iter().find_map(|t| match t {
            Target::Player(p) => Some(*p),
            Target::Object(_) => None,
        }) else {
            return;
        };
        let chosen = crate::state::Chosen::Player(p);
        if let Some(s) = self.objects.get_mut(sa.source) {
            s.chosen = chosen;
        } else if let Some(l) = self.lki.get_mut(&sa.source) {
            l.object.chosen = chosen;
        }
        self.cbump();
    }

    /// The permanents a stack object targets become its targets.
    fn emit_targeted_objects(&mut self, obj: ObjId) {
        self.link_target(obj);
        // "Whenever a player or permanent becomes the target of an ability
        // you control" (Loki): players too, only while one watches.
        if self.player_target_watchers > 0 {
            let players: SmallVec<[PlayerId; 2]> = self.objects[obj]
                .targets
                .iter()
                .filter_map(|t| match t {
                    Target::Player(p) => Some(*p),
                    Target::Object(_) => None,
                })
                .collect();
            for player in players {
                self.emit(Event::PlayerTargeted { player, by: obj });
            }
        }
        // One that it targets twice ("target creature" and "target
        // creature", Common Bond) becomes its target once.
        let mut targets: SmallVec<[ObjId; 2]> = SmallVec::new();
        for t in &self.objects[obj].targets {
            if let Target::Object(id) = t
                && !t.is_none()
                && !targets.contains(id)
            {
                targets.push(*id);
            }
        }
        for target in targets {
            self.emit(Event::Targeted { target, by: obj });
            if self.pool.first_targets && !self.targeted_this_turn.contains(&target) {
                self.targeted_this_turn.push(target);
            }
            // Valiant: the first time each turn its controller targets it
            // (the trigger above saw it unrecorded).
            if self.valiant_watchers > 0
                && !self.targeted_by_controller.contains(&target)
                && self.objects.get(target).is_some_and(|t| {
                    t.zone == Zone::Battlefield && t.controller == self.objects[obj].controller
                })
            {
                self.targeted_by_controller.push(target);
            }
        }
    }

    /// `Effect::FromOutside` (CR 400.11a): cards from outside the game
    /// (the sideboard, as definitions) and, with `library`, the library,
    /// `reveal` of them with different names, chosen one at a time by the
    /// controller (none if fewer can be found: "exactly"); with `keep`
    /// fewer, the next opponent picks `keep` of them. The kept ones go to
    /// the hand; with `library` the rest are shuffled into the library.
    #[allow(clippy::too_many_lines)] // the picks, then the moves
    fn bring_from_outside(
        &mut self,
        ctx: &mut EffectCtx,
        reveal: u8,
        keep: u8,
        legendary_creature: bool,
        library: bool,
    ) {
        // A candidate: a library card (its object) or a sideboard card
        // (`ObjId::default()` and its index there).
        #[derive(Clone, Copy)]
        struct Cand {
            obj: ObjId,
            side: usize,
            def: crate::card::CardRef,
        }
        let p = ctx.controller;
        let fits =
            |d: &crate::card::CardDef| !legendary_creature || (d.is_creature() && d.is_legendary());
        // CR 723.4: none from outside the game for a controlled player.
        let outside = !self.outside_hidden(p);
        let mut cands: Vec<Cand> = self
            .player(p)
            .sideboard
            .iter()
            .enumerate()
            .filter(|(_, d)| outside && fits(self.pool.get(**d)))
            .map(|(i, d)| Cand {
                obj: ObjId::default(),
                side: i,
                def: *d,
            })
            .collect();
        if library {
            // A search of the library like any other (CR 701.23): "If an
            // opponent searched their library this turn" sees it, and Aven
            // Mindcensor's "searches the top four cards" limits it.
            self.note_search(p, p);
            let lib = &self.player(p).library;
            let skip = lib.len().saturating_sub(self.search_cap(p, p));
            for id in &lib[skip..] {
                let o = &self.objects[*id];
                if fits(self.pool.get(o.card)) {
                    cands.push(Cand {
                        obj: *id,
                        side: usize::MAX,
                        def: o.card,
                    });
                }
            }
        }
        let name = |s: &Self, c: &Cand| s.pool.get(c.def).name.clone();
        let mut names: Vec<String> = cands.iter().map(|c| name(self, c)).collect();
        names.sort();
        names.dedup();
        if names.len() < usize::from(reveal) {
            // A library searched is shuffled all the same (CR 701.23b).
            if library {
                self.shuffle_library(p);
            }
            ctx.did = false;
            return;
        }
        let mut picked: Vec<Cand> = Vec::new();
        for _ in 0..reveal {
            let open: Vec<Cand> = cands
                .iter()
                .filter(|c| !picked.iter().any(|q| name(self, q) == name(self, c)))
                .copied()
                .collect();
            let options = open
                .iter()
                .map(|c| Choice::Discard {
                    card: c.obj,
                    def: c.def,
                })
                .collect();
            let k = self.choose_mid(p, DecisionKind::ChooseCard, options);
            picked.push(open[k.min(open.len() - 1)]);
        }
        let mut kept = picked.clone();
        if keep < reveal {
            let opp = self.next_player(p);
            kept.clear();
            let mut left = picked.clone();
            for _ in 0..keep {
                let options = left
                    .iter()
                    .map(|c| Choice::Discard {
                        card: c.obj,
                        def: c.def,
                    })
                    .collect();
                let k = self.choose_mid(opp, DecisionKind::ChooseCard, options);
                kept.push(left.remove(k.min(left.len() - 1)));
            }
        }
        let rest: Vec<Cand> = picked
            .iter()
            .filter(|c| !kept.iter().any(|k| k.obj == c.obj && k.side == c.side))
            .copied()
            .collect();
        // Sideboard cards leave it, highest index first so the others
        // keep theirs.
        let mut gone: Vec<usize> = picked
            .iter()
            .filter(|c| c.side != usize::MAX && (library || kept.iter().any(|k| k.side == c.side)))
            .map(|c| c.side)
            .collect();
        gone.sort_unstable_by(|a, b| b.cmp(a));
        for i in gone {
            self.player_mut(p).sideboard.remove(i);
            // Its object, if sideboard cards are objects (The Holodeck).
            if i < self.player(p).outside.len() {
                let id = self.player_mut(p).outside.remove(i);
                self.remove_from_game(id);
            }
        }
        for c in &kept {
            let id = if c.side == usize::MAX {
                self.move_object(c.obj, Zone::Hand, false)
            } else {
                let id = self.new_object(c.def, p, Zone::Hand);
                self.player_mut(p).hand.push(id);
                id
            };
            // Among the cards revealed (CR 701.20a); "put a card you own
            // from outside the game into your hand" (Mastermind's
            // Acquisition) reveals none.
            if reveal > 1 || library {
                self.reveal_in_hand(id);
            }
        }
        if library {
            for c in &rest {
                if c.side != usize::MAX {
                    let id = self.new_object(c.def, p, Zone::Library);
                    self.player_mut(p).library.push(id);
                }
            }
            self.shuffle_library(p);
        }
    }

    /// `Effect::WishCard` (CR 400.11a): one card of the controller's
    /// sideboard matching `filter` (or, with `exile`, one of their face-up
    /// exiled cards matching it), chosen by them, put into their hand (on
    /// top of their library with `top`). Nothing when none fits.
    #[cold]
    #[inline(never)]
    fn wish_card(
        &mut self,
        ctx: &mut EffectCtx,
        filter: Option<&crate::card::ObjFilter>,
        exile: bool,
        top: bool,
    ) {
        let p = ctx.controller;
        let f = filter.map(|f| self.chosen_filter_chain(f, ctx));
        let source = ctx.source;
        let fits = |id: ObjId, c: &crate::state::Characteristics| {
            f.as_ref()
                .is_none_or(|f| f.matches(id, p, c, Some(source), Some(p)))
        };
        // A sideboard card (its index there) or an exiled card.
        let mut options: Vec<Choice> = Vec::new();
        let mut picks: Vec<(usize, ObjId)> = Vec::new();
        // CR 723.4: a controlled player chooses no card from outside the
        // game.
        let outside = !self.outside_hidden(p);
        for (i, d) in self.player(p).sideboard.iter().enumerate() {
            let c = self.printed(*d);
            if outside && fits(ObjId::default(), &c) {
                options.push(Choice::Discard {
                    card: ObjId::default(),
                    def: *d,
                });
                picks.push((i, ObjId::default()));
            }
        }
        if exile {
            for id in &self.player(p).exile {
                let o = &self.objects[*id];
                if o.owner == p
                    && !o.exiled_face_down()
                    && fits(*id, &self.zone_characteristics(*id, o))
                {
                    options.push(Choice::Discard {
                        card: *id,
                        def: o.def,
                    });
                    picks.push((usize::MAX, *id));
                }
            }
        }
        if options.is_empty() {
            ctx.did = false;
            return;
        }
        let k = if options.len() == 1 {
            0
        } else {
            self.choose_mid(p, DecisionKind::ChooseCard, options)
        };
        let (side, id) = picks[k.min(picks.len() - 1)];
        if side == usize::MAX {
            let new = self.move_object(id, Zone::Hand, false);
            if filter.is_some() {
                self.reveal_in_hand(new);
            }
            return;
        }
        let def = self.player_mut(p).sideboard.remove(side);
        // Its object, if sideboard cards are objects (The Holodeck).
        if side < self.player(p).outside.len() {
            let gone = self.player_mut(p).outside.remove(side);
            self.remove_from_game(gone);
        }
        if top {
            let id = self.new_object(def, p, Zone::Library);
            self.player_mut(p).library.push(id);
        } else {
            let id = self.new_object(def, p, Zone::Hand);
            self.player_mut(p).hand.push(id);
            // "Reveal a sorcery card ...": every player knows it (CR
            // 701.20a). "Put a card you own ..." (no filter) shows nothing.
            if filter.is_some() {
                self.reveal_in_hand(id);
            }
        }
    }

    /// The modes of a modal spell being cast that have their targets
    /// (CR 601.2b).
    #[allow(clippy::too_many_lines)] // one filter per kind of modal head
    pub(super) fn mode_options(&self, spell: ObjId) -> Vec<Choice> {
        let o = &self.objects[spell];
        let Some(modes) = self.modes_of(spell) else {
            return Vec::new();
        };
        let source = Some(o.ability.map_or(spell, |a| a.source));
        let def = self.pool.get(o.def);
        // CR 702.172a: a spree spell's modes cost more; those the caster
        // can pay for (all of them if none, so the cast can go on to fail
        // at payment rather than offer nothing).
        if (!def.spree.is_empty() || !def.tiered.is_empty()) && o.kind == ObjKind::Card {
            let with_targets: Vec<usize> = modes
                .iter()
                .enumerate()
                .filter(|(_, m)| self.mode_targets_available(o.controller, m, source))
                .map(|(i, _)| i)
                .collect();
            let other = o.cast.other_cost();
            let payable: Vec<Choice> = with_targets
                .iter()
                .filter(|i| {
                    let mode = u8::try_from(**i).unwrap_or(0);
                    let req = self.open_requirements_as(spell, other, mode);
                    // As the offer judged it (`basis_payable`): mana from
                    // activated mana abilities counts.
                    let ps = self.player(o.controller);
                    self.payable(
                        o.controller,
                        &self.spell_sources(spell),
                        &ps.mana_pool,
                        &req,
                        ps.life,
                        None,
                    )
                })
                .map(|i| Choice::Mode(*i))
                .collect();
            return if payable.is_empty() {
                with_targets.into_iter().map(Choice::Mode).collect()
            } else {
                payable
            };
        }
        modes
            .iter()
            .enumerate()
            .filter(|(i, m)| {
                // "Choose one that hasn't been chosen" (CR 700.2).
                o.ability
                    .is_none_or(|a| !self.mode_used(a.source, a.ability, *i, m))
            })
            .filter(|(_, m)| {
                // "Choose up to X —" (CR 700.2): no more modes than X is
                // as they are chosen.
                m.up_to.is_none_or(|(n, parts)| {
                    let x = match n {
                        crate::card::Num::Count(_) => self.eval_num_triggered(
                            n,
                            o.ability.map_or(spell, |a| a.source),
                            o.controller,
                            o.ability.and_then(|a| a.trigger_obj),
                        ),
                        // "When you do, choose up to that many —": the
                        // reflexive ability's amount.
                        crate::card::Num::ThatMuch => o.ability.map_or(0, |a| a.trigger_amount),
                        n => n.eval(self.x_of(spell)),
                    };
                    u32::from(parts) <= x
                })
            })
            // "Choose one. If you have no cards in hand, choose one or
            // more instead." (CR 700.2): the larger sets only while the
            // condition holds as the modes are chosen.
            .filter(|(_, m)| {
                m.when.is_none_or(|c| {
                    self.condition_now(
                        self.pool.condition(c),
                        o.controller,
                        o.ability.map_or(spell, |a| a.source),
                    )
                })
            })
            .filter(|(_, m)| self.mode_targets_available(o.controller, m, source))
            .filter(|(_, m)| {
                // "Choose one. If ..., choose both instead." (CR 700.2).
                let Some(mi) = def.modes_if.filter(|_| o.kind == ObjKind::Card) else {
                    return true;
                };
                // A condition on a cost announced with the modes (CR
                // 601.2b: kicker, teamwork, an optional additional cost):
                // the larger choice commits to paying it, so it needs the
                // cost to be payable now (`linked_cost_answer`).
                if let Some(payable) = self.mode_linked_cost(spell) {
                    return m.split.is_none() || payable;
                }
                let holds = self.condition_now(self.pool.condition(mi.cond), o.controller, spell);
                if m.split.is_some() {
                    holds
                } else {
                    !(holds && mi.must)
                }
            })
            .filter(|(i, m)| {
                // Entwined or escalated, the spell costs more (CR 702.42a,
                // 702.120a).
                // "Entwine—Sacrifice three lands." (CR 702.42a): what
                // pays it must be there.
                if def.mode_cost.is_some()
                    && o.kind == ObjKind::Card
                    && let Some(c) = self.mode_cost_for(spell, u8::try_from(*i).unwrap_or(0))
                {
                    if !self.mode_cost_payable(spell, c) {
                        return false;
                    }
                    // "Escalate—Tap an untapped creature you control.": not
                    // one the mana needs (CR 601.2h).
                    if c.taps_chosen() {
                        let req = self.open_requirements_as(
                            spell,
                            o.cast.other_cost(),
                            u8::try_from(*i).unwrap_or(0),
                        );
                        let sources = self.spell_sources(spell);
                        let life = self.spell_life(spell);
                        if !self.cost_option_payable(o.controller, c, spell, &sources, req, life) {
                            return false;
                        }
                    }
                }
                if m.split.is_none() || o.kind == ObjKind::Ability {
                    return true;
                }
                if def.escalate.is_none() && def.entwine.is_none() {
                    return true;
                }
                // What the spell costs with this mode (`cost_of`: the
                // entwine or escalate cost on top of what it costs the way
                // it is cast).
                let mode = u8::try_from(*i).unwrap_or(0);
                let req = self.open_requirements_as(spell, o.cast.other_cost(), mode);
                self.spell_payable(o.controller, spell, &req)
            })
            .map(|(i, _)| Choice::Mode(i))
            .collect()
    }

    /// CR 602.2b, 601.2g–h: pay the ability's costs. The source is tapped
    /// first so that it is not also tapped for mana; sacrifices come last,
    /// so a "sacrifice ~" source is still there to be tapped.
    #[allow(clippy::too_many_lines)] // one step per kind of cost
    pub(super) fn finish_activation(
        &mut self,
        obj: ObjId,
        sacrifice: Option<ObjId>,
        discard: Option<ObjId>,
    ) {
        let o = &self.objects[obj];
        let (controller, def) = (o.controller, o.def);
        let sa = o.ability.expect("ability object");
        let pool = std::sync::Arc::clone(&self.pool);
        let AbilityDef::Activated(ab) = pool.ability(sa.ability) else {
            unreachable!("checked by finish_ability_targets");
        };
        // Activated for {0} rather than its cost.
        let free = if sacrifice.is_none() && discard.is_none() {
            self.free_activation(sa.source, ab, controller)
        } else {
            None
        };
        let ab = free.as_ref().unwrap_or(ab);
        // CR 602.2b, 601.2b: how its Phyrexian symbols are paid is
        // announced before the costs are paid; the player chooses when
        // more than one way can be paid.
        let mut life_symbols = None;
        // Also a {B} that K'rrik lets its controller pay with life
        // (`activation_pay_life`).
        let symbols = ab.cost.mana.requirements(0).phyrexian_count() > 0
            || self.pool.life_for_mana && self.cost_change_sources > 0;
        if symbols && !ab.is_mana_ability() {
            if let Some(i) = self.phyrexian_life.iter().position(|(s, _)| *s == obj) {
                life_symbols = Some(self.phyrexian_life.swap_remove(i).1);
            } else {
                match self.phyrexian_options(obj, sacrifice).as_slice() {
                    [] => {}
                    [k] => life_symbols = Some(u8::try_from(*k).unwrap_or(u8::MAX)),
                    _ => {
                        self.flow = crate::state::Flow::ChoosingPhyrexian {
                            spell: obj,
                            sacrifice,
                            discard,
                        };
                        return;
                    }
                }
            }
        }
        if ab.cost.tap {
            self.tap(sa.source);
        }
        if ab.cost.untap {
            self.untap(sa.source);
        }
        // "Tap two untapped Beasts you control": before the mana.
        let mut sacrifice = sacrifice;
        let mut tapped_paid: SmallVec<[ObjId; 2]> = SmallVec::new();
        if let (true, Some(SacCost::Filter(f))) = (ab.cost.taps_chosen(), &ab.cost.sacrifice)
            && (ab.cost.sacrifice_any == 0 || self.x_of(obj) > 0)
        {
            let sources = self.ability_sources(controller, sa.source, ab);
            // "Tap X untapped artifacts you control": X of them.
            let n = if ab.cost.sacrifice_any > 0 {
                self.x_of(obj) as usize
            } else {
                ab.cost.chosen_count()
            };
            let req = self.activation_mana(sa.source, ab, controller);
            // The player chooses each (CR 602.2b), among picks that leave
            // the mana payable.
            let picks = self.choose_tap_picks(
                controller,
                f,
                sa.source,
                ab.cost.tap,
                n,
                sacrifice,
                &sources,
                |st, picks| st.tap_cost_pays(controller, ab, sa.source, &sources, &req, picks),
            );
            for c in picks {
                self.tap(c);
                tapped_paid.push(c);
            }
            sacrifice = None;
        }
        // Crewing likewise: a creature that taps for the mana doesn't crew.
        let (mana, sources) = if ab.cost.crew > 0 {
            (
                self.activation_mana_x(sa.source, ab, self.x_of(obj), controller, &[]),
                self.ability_sources(controller, sa.source, ab),
            )
        } else {
            (crate::mana::ManaRequirement::default(), Sources::new())
        };
        if ab.cost.crew > 0 && ab.cost.tap_power {
            // "Tap any number of untapped creatures you control other than
            // this creature with total power 10 or greater": nothing crews.
            for c in self.choose_crew(controller, sa.source, ab, &mana, &sources) {
                self.tap(c);
            }
        } else if ab.cost.crew > 0 {
            let crew = self.choose_crew(controller, sa.source, ab, &mana, &sources);
            // As they are before any of them is tapped.
            for c in &crew {
                if let Some(was) = self.characteristics(*c) {
                    self.crewed.push(crate::state::Crewing {
                        vehicle: sa.source,
                        crew: *c,
                        controller,
                        was: std::sync::Arc::new(was),
                    });
                }
            }
            for c in crew {
                self.tap(c);
                self.emit(Event::Crewed {
                    crew: c,
                    vehicle: sa.source,
                    saddle: ab.saddles(),
                });
            }
        }
        // Judged before its cost sacrifices it.
        let treasure = ab.is_mana_ability() && self.is_treasure(sa.source);
        let mut sources = self.ability_sources(controller, sa.source, ab);
        let targets = &self.objects[obj].targets;
        let mut req = self.activation_mana_x(sa.source, ab, self.x_of(obj), controller, targets);
        if self.target_reduces(ab) {
            self.reduce_for_targets(controller, sa.source, ab, targets, &mut req);
        }
        // CR 701.67a: a {T} source is tapped already, so it doesn't help.
        if ab.cost.waterbend || ab.cost.convoke {
            let x = self.x_of(obj);
            sources.extend(self.cost_tap_helpers(controller, &ab.cost, x, req.generic, None));
        }
        // "Return a tapped creature you control": an untapped one chosen
        // for it is tapped for mana first (`returns_tapped_for_mana`).
        if req.total() > 0
            && ab.cost.returns_tapped()
            && let Some(c) = sacrifice
        {
            self.tap_ahead_for_cost(controller, sa.source, ab, c, &req, &mut sources);
        }
        // What the rest of the cost takes isn't there to pay the mana
        // (`Held`): a Treasure sacrificed for Fountainport's {2}. An offer
        // that didn't foresee this (a target that raises the cost) is paid
        // as it can be.
        let mut held = Held::default();
        if req.total() > 0 && ab.cost.takes_beside_mana() {
            let ps = self.player(controller);
            let pays = |held: &Held| {
                let barred = held.barred(Some(sa.source));
                self.payable_barred(controller, &sources, &ps.mana_pool, &req, ps.life, barred)
            };
            held = self
                .ability_held(
                    controller,
                    sa.source,
                    ab,
                    self.x_of(obj),
                    (sacrifice, discard),
                    &pays,
                )
                .filter(|held| pays(held))
                .unwrap_or_default();
        }
        if self.pays_by_hand(controller) {
            held.leaving.extend(sacrifice.into_iter().chain(discard));
        }
        let barred = held.barred(Some(sa.source));
        if let Some(k) = life_symbols {
            req.life_symbols = Some(k);
            // The permanents tapped for the cost may have taken mana the
            // announcement counted on: then any way.
            let ps = self.player(controller);
            if !self.payable_barred(controller, &sources, &ps.mana_pool, &req, ps.life, barred) {
                req.life_symbols = None;
            }
        }
        if self.pay_asks != 0 {
            self.paying = Some(obj);
        }
        if let Some(want) = self.activation_spent_use(ab) {
            self.helped =
                (ab.cost.waterbend || ab.cost.convoke).then(crate::mana::ManaPool::default);
            self.pay_recorded(obj, controller, &req, &sources, want, barred);
            self.helped = None;
        } else {
            self.pay_from_barred(controller, &req, &sources, barred);
        }
        self.paying = None;
        if ab.is_equip() {
            self.log_event(crate::card::TurnEvent::Equipped, controller, 1);
        }
        self.note_artifact_ability(controller, sa.source);
        // CR 702.49a, c: return the unblocked attacker; the Ninja will
        // attack what it was attacking.
        if ab.keyword.is_some_and(ActivatedKeyword::returns_attacker)
            && let Some(s) = sacrifice
        {
            // CR 702.49a-b: and reveal the card.
            self.reveal_in_hand(sa.source);
            if let Some(at) = self.combat.as_ref().and_then(|cb| cb.attacker(s)) {
                self.ninjutsu.push((obj, at.attacking));
            }
            if self.objects.contains_key(s) {
                self.move_object(s, Zone::Hand, false);
            }
        }
        if ab.cost.bottom_this && self.objects[sa.source].zone == Zone::Battlefield {
            // "Put this creature on the bottom of its owner's library".
            self.move_object(sa.source, Zone::Library, false);
        } else if ab.cost.return_this && self.objects[sa.source].zone == Zone::Battlefield {
            // "Return this enchantment to its owner's hand" (Chthonian
            // Nightmare).
            self.move_object(sa.source, Zone::Hand, false);
        } else if ab.cost.bottom_self && self.objects[sa.source].zone == Zone::Graveyard {
            // "Put this card from your graveyard on the bottom of your
            // library" (CR 401.1: the bottom).
            self.move_object(sa.source, Zone::Library, false);
        } else if ab.cost.exile_self && self.objects[sa.source].zone == Zone::Graveyard
            || ab.cost.exile_this && self.objects[sa.source].zone == Zone::Battlefield
            || ab.cost.exile_hand && self.objects[sa.source].zone == Zone::Hand
        {
            self.move_object(sa.source, Zone::Exile, false);
        }
        let mut cycled = None;
        if ab.cost.discard_self && self.objects[sa.source].zone == Zone::Hand {
            let card_def = self.objects[sa.source].def;
            if ab.cycling {
                self.cycling_now = Some(sa.source);
            }
            self.discard_card(controller, sa.source);
            self.cycling_now = None;
            if ab.cycling {
                cycled = self.current_object(sa.source).map(|c| (c, card_def));
            }
        }
        // Carth the Lion: "cost an additional [+1]" (CR 606.4): the total
        // cost is netted before any counter moves (its ruling: [-2] with
        // Carth removes one counter and puts none on).
        let loyalty_add = if ab.is_loyalty() && self.player_static_sources > 0 {
            i32::from(self.loyalty_cost_add(controller, sa.source))
        } else {
            0
        };
        // "unless it was unattached from a Ninja" (Shuriken): judged as the
        // cost is paid (CR 602.2b), of the creature that wore it.
        if ab.cost.sacrifice == Some(SacCost::Granter)
            && ab.cost.chosen == crate::card::ChosenCost::Unattach
        {
            self.note_unattached_from(obj);
        }
        self.pay_costs_recorded(obj, |s| {
            // "the tapped creature's power" (station, CR 702.184a).
            for c in tapped_paid {
                s.note_tapped_for_cost(c);
            }
            // "Exile X artifact cards from your graveyard": as many as the
            // X announced (CR 602.2b, 601.2b).
            // "Pay X life" likewise (CR 119.4, 602.2b): the ability's X,
            // not the source's.
            if ab.cost.life_x
                || ab.cost.remove_x
                || ab.cost.sacrifice_any > 0
                || ab.cost.loyalty_x
                || loyalty_add != 0
                || ab.cost.energy_x
                || ab.cost.discard_x
                || ab.cost.behold.as_ref().is_some_and(|b| b.x)
                || ab.cost.exile_cards.as_ref().is_some_and(|g| g.x)
            {
                let mut cost = ab.cost.clone();
                if cost.discard_x {
                    cost.discard = s.x_of(obj);
                }
                if let Some(g) = &mut cost.exile_cards
                    && g.x
                {
                    g.n = s.x_of(obj);
                }
                if cost.life_x {
                    cost.life_x = false;
                    cost.life = cost.life.saturating_add(s.x_of(obj));
                }
                if cost.remove_x
                    && let Some((_, n)) = &mut cost.remove_counters
                {
                    *n = s.x_of(obj);
                }
                if cost.loyalty_x {
                    cost.loyalty = -i32::try_from(s.x_of(obj)).unwrap_or(i32::MAX);
                }
                cost.loyalty = cost.loyalty.saturating_add(loyalty_add);
                if cost.energy_x {
                    cost.energy_x = false;
                    cost.energy = cost.energy.saturating_add(s.x_of(obj));
                }
                // "Sacrifice X Goats": X of them, the engine's pick (the
                // tapped ones are tapped above).
                if cost.sacrifice_any > 0 {
                    cost.count = s.x_of(obj);
                    // (A total mana value of 0 still takes one or more.)
                    let none = cost.count == 0 && cost.sacrifice_any != 5;
                    if none || cost.taps_chosen() {
                        cost.sacrifice = None;
                    }
                }
                if let Some(b) = &mut cost.behold
                    && b.x
                {
                    b.n = s.x_of(obj);
                }
                s.pay_other_costs(controller, &cost, sa.source, sacrifice, discard);
            } else {
                s.pay_other_costs(controller, &ab.cost, sa.source, sacrifice, discard);
            }
        });
        // A cost that names the source ("Sacrifice this") lets the effect
        // find it where it went (CR 400.7j). A permanent the player chose
        // for "Sacrifice a creature" that turned out to be the source
        // doesn't: Ghost Council of Orzhova sacrificed to its own ability
        // "will wind up in the graveyard, not exiled" (ruling, 2006-02-01).
        let chose_source =
            sacrifice == Some(sa.source) && matches!(ab.cost.sacrifice, Some(SacCost::Filter(_)));
        if !ab.is_mana_ability() && !self.objects.contains_key(sa.source) && !chose_source {
            // Entries of abilities countered before resolving go here.
            let objects = &self.objects;
            self.moved_source_known.retain(|o| objects.contains_key(*o));
            self.moved_source_known.push(obj);
        }
        self.emit(Event::Activated {
            obj,
            source: sa.source,
            def,
        });
        // CR 702.29d: "when you cycle" triggers as the cycling ability is
        // activated, so they resolve before it.
        if let Some((card, def)) = cycled {
            let x = self.x_of(obj);
            self.log_event(crate::card::TurnEvent::Cycled, controller, 1);
            if self.pool.history(crate::card::CardPool::HISTORY_CYCLED) {
                self.cycled_this_game.push((controller, def));
            }
            self.emit(Event::Cycled {
                player: controller,
                card,
                def,
                x,
            });
            self.note_act(controller, Some(card), crate::card::KeywordAction::Cycle);
        }
        // CR 605.3b: a mana ability doesn't use the stack.
        if ab.is_mana_ability() {
            let had = self.player(controller).mana_pool;
            // Every player's mana: an ability may add another's.
            let unspent =
                |s: &GameState| -> u32 { s.players_in_game().map(|p| s.unspent_mana(p)).sum() };
            let before = (self.mana_trigger_sources > 0)
                .then(|| (had, self.restricted_pool.len(), unspent(self)));
            self.resolve_top();
            if treasure {
                let now = self.player(controller).mana_pool;
                let mut made: SmallVec<[(crate::mana::Mana, u32); 6]> = SmallVec::new();
                for (c, color) in Color::ALL.into_iter().enumerate() {
                    let n = now.colored[c].saturating_sub(had.colored[c]);
                    made.push((crate::mana::Mana::Colored(color), n));
                }
                let n = now.colorless.saturating_sub(had.colorless);
                made.push((crate::mana::Mana::Colorless, n));
                self.mark_treasure_mana(controller, &made);
            }
            // CR 605.4a: mana abilities it triggered by tapping its source
            // for mana resolve right after it. Only if it made mana (CR
            // 106.12a): Gaea's Cradle without a creature isn't "tapped for
            // mana".
            if let Some((_, _, all)) = before
                && (!ab.cost.tap || unspent(self) <= all)
            {
                self.emit(Event::ManaAbilityResolved {
                    source: sa.source,
                    n: unspent(self).saturating_sub(all),
                });
            } else if let Some((pool, restricted, _)) = before {
                let after = self.player(controller).mana_pool;
                let mut made = crate::mana::ManaPool::default();
                for c in 0..5 {
                    made.colored[c] = after.colored[c].saturating_sub(pool.colored[c]);
                }
                made.colorless = after.colorless.saturating_sub(pool.colorless);
                for r in self.restricted_pool.iter().skip(restricted) {
                    made.add(r.mana);
                }
                self.tapped_produced = made;
                self.fire_mana_triggers(sa.source, restricted, None);
                let n = self.tapped_total(sa.source);
                self.emit(Event::ManaAbilityResolved {
                    source: sa.source,
                    n,
                });
                self.emit(Event::TappedForMana { obj: sa.source });
            }
        }
        self.give_priority(controller);
    }

    /// Exile `card` and make it plotted (CR 702.170a, 702.170c): its owner
    /// may cast it free as a sorcery from a later turn on. The exiled card.
    pub(super) fn plot(&mut self, card: ObjId) -> ObjId {
        let new = self.move_object(card, Zone::Exile, true);
        self.mark_plotted(new);
        new
    }

    /// "Unlock a locked door of target Room you control", "... of a Room
    /// you control" (`own`), "Lock or unlock a door of target Room you
    /// control" (`lock`), CR 709.5: the controller picks the Room and the
    /// door as it resolves (CR 608.2d), each pair offered as a
    /// `Choice::Unlock` (for `lock`, the door to lock or unlock).
    fn door_effect(&mut self, ctx: &EffectCtx, what: Recipient, own: bool, lock: bool) {
        let rooms: Vec<ObjId> = if own {
            self.permanents_of(ctx.controller).collect()
        } else {
            self.recipients(ctx, what)
                .into_iter()
                .filter_map(|t| match t {
                    Target::Object(id) => self
                        .objects
                        .get(id)
                        .is_some_and(|o| o.zone == Zone::Battlefield)
                        .then_some(id),
                    Target::Player(_) => None,
                })
                .collect()
        };
        let mut options: Vec<Choice> = Vec::new();
        for id in rooms {
            let def = self.objects[id].def;
            let Some(doors) = self.pool.get(def).doors.as_deref() else {
                continue;
            };
            let unlocked = doors.unlocked(def);
            for door in 0..2u8 {
                if lock || !unlocked[usize::from(door)] {
                    options.push(Choice::Unlock { obj: id, door });
                }
            }
        }
        let k = match options.len() {
            0 => return,
            1 => 0,
            _ => {
                let def = self
                    .objects
                    .get(ctx.source)
                    .map(|o| o.def)
                    .or_else(|| self.lki.get(&ctx.source).map(|l| l.object.def))
                    .expect("a resolving spell or its last known information exists");
                self.choose_mid(
                    ctx.controller,
                    DecisionKind::ChooseOption { def },
                    options.clone(),
                )
            }
        };
        let Choice::Unlock { obj, door } = options[k] else {
            return;
        };
        let def = self.objects[obj].def;
        let unlocked = self.pool.get(def).doors.as_deref().map(|d| d.unlocked(def));
        if unlocked.is_some_and(|u| u[usize::from(door)]) {
            self.lock(obj, door);
        } else {
            self.unlock(obj, door);
        }
    }

    /// Cloak (CR 701.58a) the card `card` for `p`: it enters face down
    /// under `p`'s control as a 2/2 creature with ward {2}. The permanent.
    fn cloak_card(&mut self, card: ObjId, p: PlayerId) -> ObjId {
        self.objects[card].def = self.pool.face_down(true);
        self.put_onto_battlefield(card, p)
    }

    /// `Effect::Cloak`: "Cloak a card from your hand." (Vannifar); "Exile
    /// any number of face-up creatures you control with disguise in a
    /// face-down pile, shuffle that pile, then cloak them." (Expose the
    /// Culprit: the pile is face down, so only its size is known, and the
    /// cards that reached exile are cloaked).
    fn cloak(&mut self, ctx: &mut EffectCtx, from: crate::card::CloakFrom) {
        let p = ctx.controller;
        match from {
            crate::card::CloakFrom::Hand => {
                let options: Vec<Choice> = self
                    .player(p)
                    .hand
                    .iter()
                    .map(|id| Choice::Target(Target::Object(*id)))
                    .collect();
                if options.is_empty() {
                    return;
                }
                let Choice::Target(Target::Object(card)) =
                    options[self.choose_mid(p, DecisionKind::ChooseCard, options.clone())]
                else {
                    return;
                };
                ctx.created = Some(self.cloak_card(card, p));
            }
            crate::card::CloakFrom::Disguised => {
                let mut chosen: Vec<ObjId> = Vec::new();
                loop {
                    let mut options: Vec<Choice> = self
                        .creatures_of(p)
                        .filter(|id| {
                            let o = &self.objects[*id];
                            !chosen.contains(id)
                                && !self.pool.is_face_down(o.def)
                                // A copy has the disguise it copied (CR
                                // 707.2); one that lost its abilities has
                                // none (CR 613.1f).
                                && matches!(
                                    self.pool.get(o.def).morph.as_deref(),
                                    Some((_, crate::card::MorphKind::Disguise))
                                )
                                && !self.printed_abilities_lost(*id)
                        })
                        .map(|id| Choice::Target(Target::Object(id)))
                        .collect();
                    if options.is_empty() {
                        break;
                    }
                    options.push(Choice::Done);
                    let k = self.choose_mid(p, DecisionKind::ChooseCard, options.clone());
                    let Choice::Target(Target::Object(id)) = options[k] else {
                        break;
                    };
                    chosen.push(id);
                }
                let mut exiled: Vec<ObjId> = Vec::with_capacity(chosen.len());
                for id in chosen {
                    let new = self.move_object(id, Zone::Exile, true);
                    if self.objects.get(new).is_some_and(|o| {
                        o.zone == Zone::Exile && o.kind == crate::state::ObjKind::Card
                    }) {
                        exiled.push(new);
                    }
                }
                // The permanents' order says which card is which no more
                // than the shuffled pile does.
                rand::seq::SliceRandom::shuffle(exiled.as_mut_slice(), &mut self.rng);
                for card in exiled {
                    ctx.created = Some(self.cloak_card(card, p));
                }
            }
        }
    }

    /// A card in exile becomes plotted (CR 702.170a, c).
    fn mark_plotted(&mut self, new: ObjId) {
        self.objects[new].alt = AltCast::Plotted;
        let owner = self.objects[new].owner;
        self.player_mut(owner).adventures_in_exile += 1;
        self.exile_casts
            .get_or_insert_with(Box::default)
            .foretold_this_turn
            .push(new);
        // "When this card becomes plotted".
        let def = self.objects[new].def;
        let pool = std::sync::Arc::clone(&self.pool);
        for a in &pool.get(def).ability_ids {
            if let AbilityDef::Triggered(t) = pool.ability(*a)
                && t.trigger == crate::card::TriggerSpec::BecomesPlotted
            {
                self.queue_builtin(owner, *a, new, def);
            }
        }
    }

    /// Whether `p` may foretell on any player's turn (Cosmos Charger).
    pub(super) fn foretell_any_turn(&self, p: PlayerId) -> bool {
        self.has_player_static(p, crate::card::PlayerStaticKind::ForetellCheaperAnyTurn)
    }

    /// Start recording what the resolution of stack object `obj` does
    /// "this way" (CR 608.2c), beginning with what its costs paid; returns
    /// the record of a resolution this one interrupts (a mana ability's),
    /// for `end_this_way`.
    pub(super) fn begin_this_way(&mut self, obj: ObjId) -> Option<crate::state::ThisWayLog> {
        let mut log = crate::state::ThisWayLog {
            controller: self.objects.get(obj).map(|o| o.controller),
            resolving: Some(obj),
            ..Default::default()
        };
        if !self.paid_costs.is_empty()
            && let Some(i) = self.paid_costs.iter().position(|(o, _)| *o == obj)
        {
            log.moved = self.paid_costs.swap_remove(i).1;
            log.paid = log.moved.len();
        }
        if !self.granters.is_empty()
            && let Some(i) = self.granters.iter().position(|g| g.ability == obj)
        {
            let by = self.granters.swap_remove(i);
            log.granter = Some(by.granter);
            log.unattached_from_ninja = by.from_ninja;
        }
        // An activation that recorded its mana (`ActivationSpent`).
        if !self.spent_mana.is_empty()
            && self.objects.get(obj).is_some_and(|o| o.ability.is_some())
            && let Some(i) = self.spent_mana.iter().position(|(o, _)| *o == obj)
        {
            log.activation_spent = Some(self.spent_mana.swap_remove(i).1);
        }
        if !self.stack_batches.is_empty()
            && let Some(i) = self.stack_batches.iter().position(|(o, _)| *o == obj)
        {
            log.batch = self.stack_batches.swap_remove(i).1;
        }
        self.this_way.replace(log)
    }

    pub(super) fn end_this_way(&mut self, outer: Option<crate::state::ThisWayLog>) {
        // What was to enter as something else and didn't enter
        // (`ThisWayLog::entering_as`).
        if let Some(log) = &self.this_way
            && !log.entering_as.is_empty()
        {
            let left = &log.entering_as;
            self.effects.retain(|e| {
                !matches!(&e.affected, Affected::Objects(ids) if ids.iter().any(|id| left.contains(id)))
            });
        }
        self.this_way = outer;
    }

    /// The untap locks waiting for `active`'s untap step
    /// (`GameState::untap_locks`): what the group holds now doesn't untap.
    #[cold]
    #[inline(never)]
    pub(super) fn apply_untap_locks(&mut self, active: PlayerId) {
        let (now, later): (Vec<_>, Vec<_>) = std::mem::take(&mut self.untap_locks)
            .into_iter()
            .partition(|l| l.player == active);
        self.untap_locks = later;
        for lock in now {
            let ctx = EffectCtx {
                targets: lock.targets,
                ..EffectCtx::new(lock.source, lock.controller)
            };
            let mut held: SmallVec<[Target; 2]> = SmallVec::new();
            self.group_into(&ctx, lock.group, &mut held);
            for t in held {
                if let Target::Object(id) = t
                    && let Some(o) = self.objects.get_mut(id)
                    && o.controller == active
                {
                    o.marks |= crate::state::OBJ_SKIP_UNTAP;
                }
            }
        }
    }

    /// The cost whose permanent or card `spell`'s caster chooses as it is
    /// cast (CR 601.2h, 118.9): an alternative cost's, granted or its own,
    /// where it is cast for one, else its additional cost's.
    pub(super) fn chosen_cost_of(&self, spell: ObjId) -> Cost {
        let o = &self.objects[spell];
        if o.alt == AltCast::Granted
            && let Some(c) = self
                .granted_alt_rest(spell)
                .filter(|c| matches!(c.sacrifice, Some(SacCost::Filter(_))))
        {
            return c;
        }
        match &self.pool.get(o.def).alt_cost {
            Some(alt) if o.alt == AltCast::AltCost => alt.whole_cost(),
            _ => self.additional_of(spell).clone(),
        }
    }

    /// CR 601.2f–i: pay and finish casting; caster gets priority. First
    /// the Phyrexian symbols paid with life are announced (CR 601.2b).
    #[allow(clippy::too_many_lines)] // one block per kind of cost
    pub(super) fn finish_cast(
        &mut self,
        spell: ObjId,
        sacrifice: Option<ObjId>,
        discard: Option<ObjId>,
    ) {
        // CR 601.2a, 601.2h: the card went to the stack before any cost is
        // paid: of a card cast from a graveyard and those exiled from it for
        // its cost, cards leave the graveyard twice (Quintorius, Field
        // Historian's ruling).
        self.own_event();
        let mut req = self.cast_requirements(spell, sacrifice);
        // CR 601.2f, 733.1: the total cost is fixed only now, with the
        // card on the stack, and may be more than the cast was offered
        // for (Molten Monstrosity's discount by the greatest power, with
        // an Empyrial Plate counting the hand it has just left). A cost
        // that can't be paid makes the cast illegal: it is reversed,
        // nothing paid.
        // A permanent chosen to be sacrificed, returned or exiled for a
        // cost can't also be sacrificed for mana (a Treasure returned for
        // Disappearing Act): it pays one or the other. Nor can those the
        // caster has yet to choose with it, where nothing else is left,
        // nor the life another part takes (`spell_held`).
        let held = {
            let sources = self.spell_sources(spell);
            let pays = |held: &Held| self.cast_pays(spell, &req, &sources, held.barred(None));
            let mut held = self.spell_held(spell, self.x_of(spell), (sacrifice, discard), &pays);
            if !pays(&held) {
                self.undo_cast(spell, false);
                return;
            }
            // Mana abilities that give up another permanent, which only a
            // player paying by hand uses, leave the chosen ones too.
            if self.pays_by_hand(self.objects[spell].controller) {
                held.leaving.extend(sacrifice.into_iter().chain(discard));
            }
            held
        };
        let barred = held.barred(None);
        // CR 601.2b: how the Phyrexian symbols are paid is announced
        // before the total cost is paid.
        if req.phyrexian_count() > 0 {
            match self.phyrexian_announced(spell, sacrifice) {
                // Nothing payable (a cost that changed since the offer):
                // payment as before.
                Some(u8::MAX) => {}
                Some(k) => {
                    req.life_symbols = Some(k);
                    // The mana part is known now (Trinisphere).
                    if req.floor > 0 {
                        req.at_least(u32::from(req.floor));
                    }
                }
                None => {
                    self.flow = crate::state::Flow::ChoosingPhyrexian {
                        spell,
                        sacrifice,
                        discard,
                    };
                    return;
                }
            }
        }
        // CR 601.2g-h: the caster chooses the mana that pays. Mana that
        // makes the spell uncounterable (Cavern of Souls) is spent unless
        // the caster declines it, asked when other mana could pay.
        if self.restricted_mana_sources > 0
            && !self.uncounterable_answers.iter().any(|(s, _)| *s == spell)
            && let Some(source) = self.uncounterable_choice(spell, &req, barred)
        {
            self.flow = crate::state::Flow::ChoosingUncounterable {
                spell,
                source,
                sacrifice,
                discard,
            };
            return;
        }
        // CR 601.2c: abilities that trigger as something becomes the target
        // trigger as the targets are chosen, before costs are paid: one
        // sacrificed for this spell's cost still triggers. (Only here is
        // the cast sure not to be taken back.)
        self.emit_targeted_objects(spell);
        let obj = &self.objects[spell];
        let (caster, def_ref) = (obj.controller, obj.def);
        let x = self.x_of(spell);
        let own_flashback = self.own_flashback_cost(spell).is_some();
        let targets: Vec<Target> = obj.targets.iter().copied().collect();
        let pool = std::sync::Arc::clone(&self.pool);
        let def = pool.get(def_ref);
        // CR 702.66a: the caster chooses which cards delve exiles, and how
        // many; each pays for {1}.
        if req.generic > 0
            && !self.player(caster).graveyard.is_empty()
            && self
                .spell_keywords(caster, def, spell)
                .0
                .contains(Keyword::Delve)
        {
            req.generic -= self.choose_delve(spell, caster, &req, barred);
        }
        // "Tap three untapped white creatures you control": tapped before
        // the mana is paid, so they don't also tap for it (CR 601.2h).
        let mut sacrifice = sacrifice;
        let mut tapped_paid: SmallVec<[ObjId; 4]> = SmallVec::new();
        // "{W} and tap four untapped creatures you control with flying
        // rather than pay this spell's mana cost" (Sephara) likewise.
        let alt_taps = def
            .alt_cost
            .as_deref()
            .filter(|a| self.objects[spell].alt == AltCast::AltCost && a.cost.taps_chosen())
            .map(crate::card::AltCost::whole_cost);
        let tapping = alt_taps
            .as_ref()
            .unwrap_or_else(|| self.additional_of(spell));
        if let (true, Some(SacCost::Filter(f))) = (tapping.taps_chosen(), &tapping.sacrifice) {
            // "tap any number of untapped creatures you control": X of
            // them (CR 601.2b), none for 0.
            let n = if tapping.sacrifice_any > 0 {
                x as usize
            } else {
                tapping.chosen_count()
            };
            let sources = self.spell_sources(spell);
            let f = f.clone();
            if n > 0 {
                // The caster chooses each (CR 601.2h), among picks that
                // leave the mana payable.
                let picks = self.choose_tap_picks(
                    caster,
                    &f,
                    spell,
                    false,
                    n,
                    sacrifice,
                    &sources,
                    |st, picks| st.payable_tapping(caster, &sources, &req, picks, held.life),
                );
                for c in picks {
                    self.tap(c);
                    tapped_paid.push(c);
                }
            }
            sacrifice = None;
        }
        // CR 702.180b: the creature chosen for harmonize is tapped as the
        // total cost is paid, before the mana.
        if let Some(i) = self.harmonized.iter().position(|(s, ..)| *s == spell) {
            let (_, c, _) = self.harmonized.swap_remove(i);
            if self
                .objects
                .get(c)
                .is_some_and(|o| o.zone == Zone::Battlefield && !o.tapped)
            {
                self.tap(c);
            }
        }
        let mut sources = self.spell_sources(spell);
        if self.cast_web_slinging(spell)
            && let Some(c) = sacrifice
        {
            self.tap_returned_for_mana(caster, c, &req, &mut sources);
        }
        if !self.uncounterable_answers.is_empty()
            && let Some(i) = self
                .uncounterable_answers
                .iter()
                .position(|(s, _)| *s == spell)
            && !self.uncounterable_answers.swap_remove(i).1
        {
            sources.retain(|(id, made)| !self.uncounterable_entry(*id, *made));
        }
        if req.life_symbols.is_some() {
            // The permanents tapped for an additional cost may have taken
            // mana the announcement counted on: then any way.
            let ps = self.player(caster);
            if !self.payable_barred(caster, &sources, &ps.mana_pool, &req, ps.life, barred) {
                req.life_symbols = None;
            }
            // CR 702.150a: compleated counts the Phyrexian symbols among
            // them. A {B} K'rrik lets its caster pay with life isn't one;
            // which of two symbols of a color the mana pays for makes no
            // other difference, so it is taken to pay the Phyrexian one.
            let other = if def.compleated { req.not_phyrexian } else { 0 };
            self.phyrexian_life.retain_mut(|(s, k)| {
                if *s != spell {
                    return true;
                }
                *k = k.saturating_sub(other);
                *k > 0
            });
        }
        // CR 702.51c: a spell that reads what convoked it remembers the
        // creatures tapped for it.
        if def.reads_convoked {
            let convoke = crate::card::KeywordSet::of([Keyword::Convoke]);
            self.convoking = Some(Box::new(crate::state::Convoking {
                by: self
                    .helper_sources(caster, convoke, 0)
                    .into_iter()
                    .map(|(id, m)| (id, payment::generic_mana(m)))
                    .collect(),
                tapped: SmallVec::new(),
            }));
        }
        // CR 106.6: "Spend only mana produced by creatures to cast this
        // spell": only their mana, the pool set aside meanwhile.
        let only_from = def
            .spend_from
            .as_ref()
            .filter(|(_, this_way)| !*this_way || self.objects[spell].alt == AltCast::AltCost)
            .map(|(f, _)| f.clone());
        let (sources, set_aside) = match only_from {
            Some(f) => (
                self.sources_only_from(caster, &f, &sources),
                Some({
                    let ps = self.player_mut(caster);
                    (
                        std::mem::take(&mut ps.mana_pool),
                        std::mem::take(&mut ps.treasure_mana),
                    )
                }),
            ),
            None => (sources, None),
        };
        // Creatures tapped for convoke, artifacts for improvise or waterbend
        // are no mana spent (CR 702.51a, 702.126a, 701.67a).
        self.helped = (Keyword::helps_pay(self.spell_keywords(caster, def, spell).0)
            || Self::bend_cap(def, self.objects[spell].cast, x, self.objects[spell].alt) > 0)
            .then(crate::mana::ManaPool::default);
        // What was spent is always recorded: whatever may ask about it (an
        // emblem, a permanent that enters or a spell cast in response, what
        // a copy effect makes of this one) needn't be there yet.
        let want = if self.spent_watchers > 0 {
            self.watched_spent_use(caster, spell, def.spent)
        } else {
            def.spent
        };
        if self.pay_asks != 0 {
            self.paying = Some(spell);
        }
        self.pay_recorded(spell, caster, &req, &sources, want, barred);
        self.paying = None;
        // Expend (CR 700.14): the mana spent to cast spells this turn: the
        // cost's mana symbols, less those paid with life (CR 107.4f) or by
        // what helped pay.
        let not_mana = self.helped.take().map_or(0, |h| h.total())
            + req
                .life_symbols
                .map_or(0, |k| u32::from(k).min(req.phyrexian_count()));
        let spent = req.total().saturating_sub(not_mana);
        let i = caster.index().min(3);
        let before = self.mana_spent_this_turn[i];
        self.mana_spent_before_cast[i] = before;
        self.mana_spent_this_turn[i] =
            before.saturating_add(u16::try_from(spent).unwrap_or(u16::MAX));
        if let Some((kept, treasure)) = set_aside {
            let ps = self.player_mut(caster);
            for (pool, kept) in [(&mut ps.mana_pool, kept), (&mut ps.treasure_mana, treasure)] {
                for (i, n) in kept.colored.iter().enumerate() {
                    pool.colored[i] += n;
                }
                pool.colorless += kept.colorless;
            }
        }
        if let Some(c) = self.convoking.take() {
            self.convoked.retain(|(s, _)| *s != spell);
            self.convoked.push((spell, c.tapped));
        }
        if !self.delve_exiled.is_empty() {
            self.link_delved(spell);
        }
        if !self.spent_riders.is_empty() {
            self.fire_mana_riders(spell);
        }
        if self.spent_uncounterable {
            self.spent_uncounterable = false;
            self.uncounterable_spells.push(spell);
        }
        let mut discard = discard;
        if let (Some(fb), true) = (&def.flashback, own_flashback) {
            // A permanent chosen for the flashback cost (`additional_of`);
            // one to tap was tapped above. Likewise the card discarded for
            // jump-start or retrace (CR 702.133a, 702.81a).
            let pick = if fb.sacrifice.is_some() {
                sacrifice.take()
            } else {
                None
            };
            let card = if fb.discard > 0 || fb.discard_x {
                discard.take()
            } else {
                None
            };
            // "Flashback—{1}{U}, Exile X blue cards from your graveyard."
            // (Flash of Insight): as many as the X announced (CR 601.2b).
            if fb.exile_cards.as_ref().is_some_and(|g| g.x) || fb.discard_x {
                let mut fb = fb.clone();
                if let Some(g) = &mut fb.exile_cards {
                    g.n = x;
                }
                // "Flashback—{R}{R}, Discard X cards." (Conflagrate): as
                // many as the X announced (CR 601.2b).
                if fb.discard_x {
                    fb.discard = x;
                }
                self.pay_other_costs(caster, &fb, spell, pick, card);
            } else {
                self.pay_other_costs(caster, fb, spell, pick, card);
            }
        }
        // The card discarded for granted jump-start or retrace.
        // The creature returned for granted beam me up.
        if let Some(c) = grants::granted_way_additional(self.objects[spell].alt) {
            let card = discard.take();
            let pick = if c.sacrifice.is_some() {
                sacrifice.take()
            } else {
                None
            };
            self.pay_other_costs(caster, c, spell, pick, card);
            // Beside beam me up's creature, the spell's own cost (CR
            // 118.9d). (Beside a discard it is chosen first, the discard a
            // rider: `retraced_beside`.)
            if self.objects[spell].alt == AltCast::BeamMeUp {
                let own = self.own_additional_of(spell).clone();
                self.choose_own_picks(spell, &own, &mut sacrifice, &mut discard);
            }
        }
        // "by paying 3 life", "by foraging" in addition to its other costs
        // (the permission it was cast from a graveyard by, CR 601.3).
        if !self.grave_cast_spells.is_empty()
            && let Some(c) = self
                .grave_cast_spells
                .iter()
                .find(|(s, _)| *s == spell)
                .filter(|(_, r)| r.costs())
                .map(|(_, r)| r.cost())
        {
            // Retrace's or jump-start's card, beside one another cost takes
            // (evoke's, still in hand): the caster's choice (CR 601.2h).
            let card = if c.discard > 0 {
                let mut cands = self.discard_candidates(caster, c.discard_filter.as_ref(), spell);
                cands.retain(|id| discard != Some(*id));
                self.choose_cost_picks(caster, cands, 1, None, false)
                    .first()
                    .copied()
            } else {
                None
            };
            // "by sacrificing a creature" (Maestros Ascendancy): another
            // than the spell's own cost takes, still to be paid.
            let pick = if let Some(crate::card::SacCost::Filter(f)) = &c.sacrifice {
                let paid_for = c.sacrifices_for(crate::card::PaidFor::CastOrActivate);
                let mut cands = self.sacrifice_candidates_own(caster, f, spell, paid_for);
                cands.retain(|id| sacrifice != Some(*id));
                self.choose_cost_picks(caster, cands, 1, None, true)
                    .first()
                    .copied()
            } else {
                None
            };
            self.pay_other_costs(caster, &c, spell, pick, card);
        }
        // "by removing three counters from among creatures you control in
        // addition to paying their other costs" (Dawnhand Dissident).
        if !self.exile_cast_costs.is_empty()
            && let Some(i) = self.exile_cast_costs.iter().position(|(s, _)| *s == spell)
        {
            let (_, n) = self.exile_cast_costs.swap_remove(i);
            let c = crate::card::Cost {
                remove_counters: Some((CounterKind::Any, u32::from(n))),
                remove_among: Some(Box::new(
                    crate::card::ObjFilter::creatures().who(crate::card::Who::You),
                )),
                ..crate::card::Cost::default()
            };
            self.pay_other_costs(caster, &c, spell, None, None);
        }
        // CR 702.190a: sneak returns the chosen unblocked attacker; the
        // permanent will attack what it was attacking.
        if self.objects[spell].alt == AltCast::Sneak
            && let Some(c) = sacrifice.take()
        {
            self.ninjutsu.retain(|(s, _)| *s != spell);
            if let Some(at) = self.combat.as_ref().and_then(|cb| cb.attacker(c)) {
                self.ninjutsu.push((spell, at.attacking));
            }
            if self.objects.contains_key(c) {
                self.move_object(c, Zone::Hand, false);
            }
            // The spell's own additional cost beside it (CR 118.9d).
            let own = self.additional_of(spell).clone();
            self.choose_own_picks(spell, &own, &mut sacrifice, &mut discard);
        }
        // CR 118.9: a granted alternative cost's other parts ("collect
        // evidence 10").
        if self.objects[spell].alt == AltCast::Granted
            && let Some(c) = self.granted_alt_rest(spell)
        {
            // Web-slinging's tapped creature, chosen as it was cast.
            let pick = if c.sacrifice.is_some() {
                sacrifice.take()
            } else {
                None
            };
            if c.web_slinging() {
                // "the mana value of the returned creature" (Scarlet
                // Spider).
                self.pay_costs_recorded(spell, |s| {
                    s.pay_other_costs(caster, &c, spell, pick, None);
                });
            } else {
                self.pay_other_costs(caster, &c, spell, pick, None);
            }
            // The spell's own additional cost beside it (CR 118.9d): what
            // the cast chose paid the granted cost.
            if c.sacrifice.is_some() {
                let own = self.additional_of(spell).clone();
                self.choose_own_picks(spell, &own, &mut sacrifice, &mut discard);
            }
        }
        // "Bestow—{R}, Collect evidence 6." (Detective's Phoenix; CR
        // 701.59a): the cards exiled as the cost is paid.
        if self.objects[spell].alt == AltCast::Bestow && def.bestow_evidence > 0 {
            self.collect_evidence(caster, u32::from(def.bestow_evidence), spell);
        }
        // CR 702.48a: the permanent chosen for its offering.
        if let Some(c) = &def.offering
            && self.offered.contains(&spell)
        {
            let pick = sacrifice.take();
            self.pay_other_costs(caster, c, spell, pick, None);
        }
        // CR 702.33a: a kicker cost other than mana, its permanent chosen
        // after targets (`additional_of`).
        if let (Some(k), true) = (&def.kicker_cost, self.objects[spell].cast.kicked()) {
            let pick = if k.sacrifice.is_some() {
                sacrifice.take()
            } else {
                None
            };
            let card = if k.discard > 0 { discard.take() } else { None };
            self.pay_other_costs(caster, k, spell, pick, card);
        }
        // CR 702.42a, 702.120a: an entwine or escalate cost that isn't
        // mana, its permanent or card chosen after targets
        // (`additional_of`); creatures to tap were tapped above.
        if def.mode_cost.is_some()
            && let Some(c) = self
                .mode_cost_for(spell, self.objects[spell].cast.mode())
                .filter(|c| !c.taps_chosen())
                .cloned()
        {
            let pick = if c.sacrifice.is_some() {
                sacrifice.take()
            } else {
                None
            };
            let card = if c.discard > 0 { discard.take() } else { None };
            self.pay_other_costs(caster, &c, spell, pick, card);
        }
        // "Buyback—Discard two cards." (CR 702.27a): the caster's choice of
        // each.
        if def.buyback_discard > 0 && self.objects[spell].cast.bought_back() {
            let c = crate::card::Cost {
                discard: u32::from(def.buyback_discard),
                ..crate::card::Cost::default()
            };
            let cands = self.discard_candidates(caster, None, spell);
            let first = if cands.len() <= usize::from(def.buyback_discard)
                || self.interchangeable(&cands)
            {
                cands.first().copied()
            } else {
                let options: Vec<Choice> = cands
                    .iter()
                    .map(|c| Choice::Discard {
                        card: *c,
                        def: self.objects[*c].def,
                    })
                    .collect();
                let k = self.choose_mid(caster, DecisionKind::ChooseCard, options);
                cands.get(k).copied()
            };
            if first.is_some() {
                self.pay_other_costs(caster, &c, spell, None, first);
            }
        }
        // "Replicate—Pay {E}{E}{E}." (CR 702.56a, 107.14): the energy, once
        // for each time it was paid.
        if def.replicate_energy > 0 {
            let n = self.objects[spell].cast.replicated() * u32::from(def.replicate_energy);
            let e = &mut self.player_mut(caster).energy;
            *e = e.saturating_sub(n);
        }
        // CR 702.47a: splice costs other than mana ("Sacrifice two
        // Mountains", "Return a blue creature you control to its owner's
        // hand"), the engine choosing what pays them, sparing the spell's
        // targets where it can.
        if !self.splices.is_empty() {
            self.pay_splice_costs(spell, caster);
        }
        // CR 702.138a, 601.2f: the other cards escape asks for, settled while
        // what gives it is still there (it may be sacrificed for the spell).
        // Escape a grant gives (Underworld Breach): its other cards.
        let alt = self.objects[spell].alt;
        let given =
            alt == AltCast::GrantedEscape || (alt == AltCast::Escape && def.escape.is_none());
        let escape = if given && self.card_grants_live() {
            self.granted_escape(spell).map(|n| (n, 0))
        } else if alt == AltCast::Escape {
            def.escape.as_deref().map(|e| (e.1, e.2))
        } else {
            None
        };
        // CR 118.9: the alternative cost's permanents, the chosen one and
        // (for "sacrifice two Mountains") the engine's pick of the rest.
        let alt = def
            .alt_cost
            .as_deref()
            .filter(|_| self.objects[spell].alt == AltCast::AltCost);
        // The card chosen to discard (or exile, "exile a blue card from
        // your hand") pays the alternative cost when it asks for one.
        let alt_discard = alt.filter(|a| a.cost.discard > 0).and(discard);
        let add_discard = if alt_discard.is_some() { None } else { discard };
        // CR 702.188a: web-slinging returns the chosen tapped creature.
        let web = self.objects[spell].alt == AltCast::WebSlinging;
        if web
            && let Some(c) = sacrifice
            && self.objects.contains_key(c)
        {
            // "the mana value of the returned creature" as the spell
            // resolves (Scarlet Spider, Ben Reilly).
            self.pay_costs_recorded(spell, |s| {
                s.move_object(c, Zone::Hand, false);
            });
        }
        let add_sacrifice = if alt.is_some() || web {
            None
        } else {
            sacrifice
        };
        // CR 702.188a: cast for web-slinging a permanent gives it, it was
        // cast using web-slinging all the same (Scarlet Spider's "if he was
        // cast using web-slinging"), whatever becomes of the giver.
        if self.objects[spell].alt == AltCast::Granted && self.cast_web_slinging(spell) {
            self.objects[spell].alt = AltCast::WebSlinging;
        }
        let other = self.objects[spell].cast.other_cost();
        // CR 118.9, 119.4: "pay life equal to its mana value rather than pay
        // its mana cost" (X is 0).
        let mut life_cost = if self.objects[spell].alt == AltCast::PayLife {
            self.mana_value(&self.objects[spell])
        } else if self.objects[spell].alt == AltCast::Warp {
            // "Warp—{B}, Pay 2 life." (CR 119.4).
            u32::from(self.pool.get(self.objects[spell].def).warp_life)
        } else {
            0
        };
        // "by paying an amount of {E} equal to its mana value rather than
        // paying its mana cost" (CR 118.9, 107.14; X is 0).
        let energy_cost = if self.objects[spell].alt == AltCast::PayEnergy {
            self.mana_value(&self.objects[spell])
        } else {
            0
        };
        // "cost an additional 3 life to cast" for its targets.
        if self.pool.targeted_life {
            life_cost += self.targets_life(spell, None);
        }
        // "you may exile any number of white cards from your hand": the
        // cards chosen as it was cast (CR 601.2b), still in the hand.
        let hand_exiled: SmallVec<[ObjId; 4]> = if self.hand_exile_picks.is_empty() {
            SmallVec::new()
        } else {
            let picked = self
                .hand_exile_picks
                .iter()
                .filter(|(s, _)| *s == spell)
                .map(|(_, c)| *c)
                .collect();
            self.hand_exile_picks.retain(|(s, _)| *s != spell);
            picked
        };
        self.pay_costs_recorded(spell, |s| {
            for c in hand_exiled {
                if s.player(caster).hand.contains(&c) {
                    s.move_object(c, Zone::Exile, true);
                }
            }
            // "the number of creatures tapped this way".
            for c in tapped_paid {
                s.note_tapped_for_cost(c);
            }
            if life_cost > 0 {
                s.pay_life(caster, i32::try_from(life_cost).unwrap_or(i32::MAX));
            }
            if energy_cost > 0 {
                s.spend_energy(caster, energy_cost);
            }
            let chosen = match &def.additional_or {
                Some(c) if other => c,
                _ => &def.additional,
            };
            let x_cost = chosen.discard_x
                || chosen.blight_x
                || chosen.sacrifice_any > 0
                || chosen.exile_cards.as_ref().is_some_and(|g| g.x);
            if x_cost {
                // "Discard X cards", "exile X cards from your graveyard": as
                // many as the X announced (CR 601.2b).
                let mut add = chosen.clone();
                if add.discard_x {
                    add.discard = x;
                }
                // "blight X": X -1/-1 counters (CR 701.68a).
                if add.blight_x {
                    add.blight = x;
                }
                // "sacrifice any number of creatures": X of them.
                if add.sacrifice_any > 0 {
                    add.count = x;
                    if x == 0 {
                        add.sacrifice = None;
                    }
                }
                if let Some(g) = &mut add.exile_cards
                    && g.x
                {
                    g.n = x;
                }
                s.pay_other_costs(caster, &add, spell, add_sacrifice, add_discard);
            } else {
                s.pay_other_costs(caster, chosen, spell, add_sacrifice, add_discard);
            }
            if let Some(alt) = alt {
                let mut chosen: Vec<ObjId> = sacrifice.into_iter().collect();
                // "sacrifice three black creatures": the caster's choice
                // of each.
                // Those to tap were tapped before the mana was paid.
                if let Some(SacCost::Filter(f)) = &alt.cost.sacrifice
                    && !alt.cost.taps_chosen()
                {
                    let cands = s.sacrifice_candidates(
                        caster,
                        f,
                        spell,
                        alt.cost
                            .sacrifices_for(crate::card::PaidFor::CastOrActivate),
                    );
                    chosen = s
                        .choose_cost_picks(
                            caster,
                            cands,
                            alt.count as usize,
                            chosen.first().copied(),
                            alt.cost.chosen == crate::card::ChosenCost::Sacrifice,
                        )
                        .into_vec();
                }
                let mut one = alt.cost.clone();
                one.mana = crate::mana::ManaCost::default();
                if one.taps_chosen() {
                    one.sacrifice = None;
                }
                if chosen.is_empty() {
                    // "You may pay 4 life rather than pay this spell's
                    // mana cost": nothing chosen.
                    s.pay_other_costs(caster, &one, spell, None, alt_discard);
                }
                // "pay 6 life and sacrifice three black creatures" (Demon
                // of Death's Gate): the life once, a permanent each time.
                let mut more = one.clone();
                more.life = 0;
                for (i, c) in chosen.into_iter().enumerate() {
                    let part = if i == 0 { &one } else { &more };
                    s.pay_other_costs(caster, part, spell, Some(c), alt_discard.filter(|_| i == 0));
                }
                // "have each other player gain 6 life".
                if alt.others_gain > 0 {
                    let others: Vec<PlayerId> =
                        s.players_in_game().filter(|q| *q != caster).collect();
                    for q in others {
                        s.gain_life(q, alt.others_gain);
                    }
                }
            }
        });
        // CR 702.138a: exile the other cards escape asks for, each the
        // caster's choice (unanswered, the oldest).
        // After what an additional cost sacrifices or discards, which may
        // be among them (Underworld Breach's ruling).
        if let Some((n, types)) = escape {
            if types > 0 {
                self.pay_escape_types(caster, spell, types);
            } else {
                let cands = self.graveyard_no_tokens(caster);
                let gone = self.choose_cost_picks(caster, cands, n as usize, None, false);
                for id in gone {
                    self.move_object(id, Zone::Exile, true);
                }
            }
        }
        // "If you revealed a Dragon card or controlled a Dragon as you
        // cast this spell": a reveal-from-hand cost counts as paid when the
        // caster controls a matching permanent. A copy of the spell has only
        // what was revealed (CR 707.10; Draconic Roar's ruling).
        if let Some(b) = def.additional.behold.as_deref()
            && b.hand
            && !self.objects[spell].cast.beheld()
            && self.permanents_of(caster).any(|s| {
                s != spell
                    && self.characteristics(s).is_some_and(|c| {
                        b.filter.matches(
                            s,
                            self.objects[s].controller,
                            &c,
                            Some(spell),
                            Some(caster),
                        )
                    })
            })
        {
            self.objects[spell].cast.set_beheld_controlled();
        }
        // CR 702.166a: bargain's sacrifice (and buyback's, "Buyback—
        // Sacrifice a land.", kept in the same list).
        while !self.bargains.is_empty()
            && let Some(i) = self.bargains.iter().position(|(s, _)| *s == spell)
        {
            let (_, s) = self.bargains.remove(i);
            if self
                .objects
                .get(s)
                .is_some_and(|o| o.zone == Zone::Battlefield)
            {
                self.sacrifice(s);
            }
        }
        // CR 702.153b: casualty's, for each instance paid.
        let mut casualties = 0usize;
        while !self.casualties.is_empty()
            && let Some(i) = self.casualties.iter().position(|(s, _)| *s == spell)
        {
            let (_, s) = self.casualties.remove(i);
            if self
                .objects
                .get(s)
                .is_some_and(|o| o.zone == Zone::Battlefield)
            {
                self.sacrifice(s);
                casualties += 1;
            }
        }
        // Teamwork taps creatures with the costs.
        if self.objects[spell].cast.teamwork() {
            let n = def.teamwork;
            let tappers = if self.pays_by_hand(caster) {
                self.teamwork_by_hand(caster, n)
            } else {
                self.teamwork_tappers(caster, n)
            };
            if let Some(cs) = tappers {
                for c in cs {
                    if !self.objects[c].tapped {
                        self.tap(c);
                        self.emit(Event::TappedForTeamwork { obj: c });
                    }
                }
            } else {
                self.objects[spell].cast.set_teamwork(false);
            }
        }
        // The optional additional cost ("you may collect evidence 6", "you
        // may blight 1"), paid with the others.
        if self.objects[spell].cast.optional_paid()
            && let Some(c) = def.optional_cost.as_deref()
        {
            if self.other_costs_payable(caster, c, spell) {
                let c = c.clone();
                self.pay_other_costs(caster, &c, spell, None, None);
            } else {
                self.objects[spell].cast.set_optional_paid(false);
            }
        }
        // CR 702.78a: conspire taps two creatures with the costs.
        // Each pair chosen (CR 702.78b), while both can still be tapped.
        let mut conspired = 0usize;
        if self.objects[spell].cast.conspired() {
            let chosen: Vec<ObjId> = self
                .conspire_taps
                .iter()
                .filter(|(s, _)| *s == spell)
                .map(|(_, c)| *c)
                .collect();
            self.conspire_taps.retain(|(s, _)| *s != spell);
            for pair in chosen.as_chunks::<2>().0 {
                if pair.iter().all(|c| {
                    self.objects
                        .get(*c)
                        .is_some_and(|o| o.zone == Zone::Battlefield && !o.tapped)
                }) {
                    for c in pair {
                        self.tap(*c);
                    }
                    conspired += 1;
                }
            }
            self.objects[spell].cast.set_conspired(conspired > 0);
        }
        // "The next spell you cast this turn costs {1} less": used up by
        // this spell, its total cost paid (CR 601.2f-h).
        self.next_spell_less[caster.index().min(3)] = 0;
        if self.rare.is_some() {
            self.note_returning(caster, spell);
        }
        // "The next noncreature spell you cast this turn has affinity for
        // artifacts": used up by this spell, if it matches; keywords it
        // gave stay with the spell (`spell_gains`).
        // "The next instant or sorcery spell you cast this turn has storm."
        // (Storm, Force of Nature): each an instance (CR 702.40b).
        let mut next_storms = 0;
        if self.turn_spell_changes.iter().any(|t| t.next) {
            let def = self.pool.get(self.objects[spell].def);
            let mut kept = Vec::new();
            next_storms = self
                .turn_spell_changes
                .iter()
                .filter(|tc| {
                    tc.next
                        && tc.grant.as_ref().is_some_and(|g| g.storm)
                        && self.turn_change_applies(tc, caster, def, spell, self.x_of(spell))
                })
                .count();
            for tc in std::mem::take(&mut self.turn_spell_changes) {
                if tc.next && self.turn_change_applies(&tc, caster, def, spell, self.x_of(spell)) {
                    if let Some(g) = &tc.grant {
                        if !g.keywords.is_empty() {
                            self.spell_gains.push((spell, g.keywords));
                        }
                        if g.uncounterable {
                            self.uncounterable_spells.push(spell);
                        }
                        if g.counters > 0 {
                            self.spell_counters.push((spell, g.counters, false));
                        }
                    }
                } else {
                    kept.push(tc);
                }
            }
            self.turn_spell_changes = kept;
        }
        // "The next red or green creature spell you cast this turn can be
        // cast without paying its mana cost": used up by the next such
        // spell, however it was cast.
        if !self.next_spell_free.is_empty()
            && let Some(chars) = self.characteristics(spell)
        {
            let mv = self.mana_value(&self.objects[spell]);
            self.next_spell_free.retain(|(who, f, turn)| {
                *turn
                    || !(*who == caster
                        && f.mana_value
                            .is_none_or(|(cmp, n)| cmp.holds(mv, u32::from(n)))
                        && f.matches(spell, caster, &chars, None, Some(caster)))
            });
        }
        // "The next spell you cast this turn can't be countered."
        let bit = 1u8 << caster.index().min(7);
        if self.next_uncounterable & bit != 0 {
            self.next_uncounterable &= !bit;
            self.uncounterable_spells.push(spell);
        }
        let kicked = self.objects[spell].cast.kicked() && {
            let d = self.pool.get(self.objects[spell].def);
            d.kicker.is_some() || d.kicker_cost.is_some() || d.multikicker.is_some()
        };
        self.cast_this_turn.push(crate::state::CastRecord {
            caster,
            def: def_ref,
            spell,
            kicked,
        });
        if self.pool.history(crate::card::CardPool::HISTORY_CAST_NAMES) {
            self.cast_this_game.push((caster, def_ref));
        }
        // "If this spell is the first spell you've cast this game" (First
        // Contact).
        if self.player(caster).first_spell.is_none() {
            self.player_mut(caster).first_spell = Some(spell);
        }
        // The spell as it was cast (CR 601.2i): what "spells cast this
        // turn" judge, where it differs from the card's printed values.
        if let Some(chars) = self.characteristics(spell) {
            self.note_cast_as(spell, chars);
        }
        self.log_event(crate::card::TurnEvent::Cast, caster, 1);
        // CR 701.67c: a waterbend cost in the spell's total cost was paid.
        {
            let o = &self.objects[spell];
            let d = self.pool.get(o.def);
            if o.alt == AltCast::Waterbend
                || d.additional.waterbend
                || (o.cast.optional_paid()
                    && d.optional_cost.as_deref().is_some_and(|c| c.waterbend))
            {
                self.note_bend(caster, crate::card::KeywordAction::Waterbend);
            }
        }
        if self.objects[spell].cast.cast_from() == Some(Zone::Hand)
            && self.objects[spell].owner == caster
        {
            self.log_event(crate::card::TurnEvent::CastFromHand, caster, 1);
        } else {
            self.log_event(crate::card::TurnEvent::PlayedNotFromHand, caster, 1);
            if self.objects[spell].cast.cast_from() == Some(Zone::Exile) {
                self.log_event(crate::card::TurnEvent::PlayedFromExile, caster, 1);
            }
        }
        // Void: "a spell was warped this turn" (CR 702.185).
        if self.objects[spell].alt == crate::state::AltCast::Warp {
            self.log_event(crate::card::TurnEvent::Warped, caster, 1);
        }
        // "As long as you've cast an instant or sorcery spell this turn":
        // the cast is recorded after the card left its zone, so a
        // hand-watching static is refreshed now.
        if self.turn_static_sources > 0
            && self
                .battlefield
                .iter()
                .any(|b| self.pool.get(self.objects[*b].def).hand_static)
        {
            self.cbump();
        }
        // CR 401.5, 601.2i: the spell is cast; a new top card may be seen.
        self.top_hidden = None;
        self.emit(Event::Cast {
            player: caster,
            spell,
            def: def_ref,
            targets,
        });
        // CR 702.60a: ripple triggers as the spell is cast; CR 702.60b:
        // each instance (its own, and each given one: "Spells you cast
        // have ripple 4.") triggers separately.
        if def.ripple > 0 {
            let ability = self.pool.builtin(crate::card::Builtin::Ripple);
            self.queue_builtin(caster, ability, spell, def_ref);
        }
        if self.cost_change_sources > 0 {
            let mut granted: SmallVec<[u8; 2]> = SmallVec::new();
            self.for_spell_grants(caster, def, spell, |g| {
                if g.ripple > 0 {
                    granted.push(g.ripple);
                }
            });
            if !granted.is_empty() {
                let ability = self.pool.builtin(crate::card::Builtin::Ripple);
                for n in granted {
                    self.queue_builtin(caster, ability, spell, def_ref);
                    if let Some(t) = self.pending_triggers.last_mut() {
                        t.ability.trigger_amount = u32::from(n);
                    }
                }
            }
        }
        // CR 702.85a: cascade triggers as the spell is cast (its own, or
        // given: "Instant and sorcery spells you cast have cascade").
        let (mut keywords, storms) = self.spell_keywords(caster, def, spell);
        // "If this spell was kicked, it has split second.", "This spell
        // has cascade as long as ...": judged as it became cast; kept for
        // as long as it is on the stack (`spell_gains`).
        if let Some((kw, cond)) = def.keywords_if {
            let c = self.pool.condition(cond).clone();
            if self.condition_for(&c, caster, spell, None) {
                keywords = keywords.union(kw);
                self.spell_gains.push((spell, kw));
            }
        }
        // "The next creature spell you cast this turn has cascade"
        // (Sloppity Bilepiper), used up above.
        let gained = |k: Keyword| {
            self.spell_gains
                .iter()
                .any(|(s, kw)| *s == spell && kw.contains(k))
        };
        if keywords.contains(Keyword::Cascade) || gained(Keyword::Cascade) {
            let ability = self.pool.builtin(crate::card::Builtin::Cascade);
            for _ in 0..self.cascades(caster, def, spell) {
                self.queue_builtin(caster, ability, spell, def_ref);
            }
        }
        // CR 702.78a, 702.153a: "When you do, copy it" / "copy this
        // spell": one trigger for each conspire and each casualty paid. CR
        // 702.40a: storm is one trigger that copies it once for each spell
        // cast before it this turn; CR 702.56a: replicate, once for each
        // time its cost was paid; CR 702.69a: gravestorm, counted only as it
        // resolves (`GRAVESTORM`), so it triggers with none yet too. The copies of one trigger are made
        // together (`Effect::CopySpell` reads the trigger's amount).
        // "If you sacrifice Wort to pay that cost, that spell won't have
        // conspire at the moment it becomes cast, so conspire won't
        // trigger, even if you tapped two creatures." (Wort's ruling).
        let conspired = if conspired > 0 {
            conspired.min(usize::from(self.spell_conspire(spell)))
        } else {
            0
        };
        let single = conspired + casualties;
        let ability = self.pool.builtin(crate::card::Builtin::Conspire);
        for _ in 0..single {
            self.queue_builtin(caster, ability, spell, def_ref);
        }
        let mut several: SmallVec<[u32; 2]> = SmallVec::new();
        self.replicate_triggers(spell, &mut several);
        for _ in 0..storms + next_storms {
            several.push(match self.cast_this_turn.len() {
                0 | 1 => resolution::NO_COPIES,
                n => u32::try_from(n - 1).unwrap_or(1),
            });
        }
        // "When you do, copy this spell for each creature sacrificed this
        // way." (Plumb the Forbidden): X is the number its additional
        // cost sacrificed; with none, there is no trigger.
        if def.copy_per_sacrificed {
            several.push(self.x_of(spell));
        }
        if def.gravestorm {
            several.push(resolution::GRAVESTORM);
        }
        for n in several {
            if n == 0 {
                continue;
            }
            self.queue_builtin(caster, ability, spell, def_ref);
            if let Some(t) = self.pending_triggers.last_mut() {
                t.ability.trigger_amount = n;
            }
        }
        self.check_crime(spell);
        self.give_priority(caster);
    }

    // ----- resolution -------------------------------------------------------------

    /// CR 701.29a: `p` fateseals `n`: an opponent's library (chosen with
    /// more than one) is scried by `p`. Not a scry (no "whenever you
    /// scry").
    #[cold]
    #[inline(never)]
    fn fateseal(&mut self, p: PlayerId, n: u32, def: crate::card::CardRef) {
        let opponents: Vec<PlayerId> = self.players_in_game().filter(|q| *q != p).collect();
        let Some(&first) = opponents.first() else {
            return;
        };
        let q = if opponents.len() == 1 {
            first
        } else {
            let options: Vec<Choice> = opponents
                .iter()
                .map(|q| Choice::Target(Target::Player(*q)))
                .collect();
            let k = self.choose_mid(p, DecisionKind::ChooseOption { def }, options);
            opponents.get(k).copied().unwrap_or(first)
        };
        let lib = &self.player(q).library;
        let n = (n as usize).min(lib.len());
        if n == 0 {
            return;
        }
        let top: Vec<ObjId> = lib[lib.len() - n..].iter().rev().copied().collect();
        for id in &top {
            self.objects[*id].revealed |= 1 << p.index().min(7);
        }
        let down = self.scry_down(p, &top, false);
        for id in &down {
            let lib = &mut self.player_mut(q).library;
            lib.retain(|x| x != id);
            lib.insert(0, *id);
        }
        self.scry_order_top(p, q, &top, &down);
        self.bump();
    }

    /// Which of `top` (the top card first) a scry or surveil by `p` puts
    /// down (CR 701.22a, 701.25a), in the order they go. Up to
    /// `SCRY_SUBSETS_MAX` cards, one decision lists every subset, and a
    /// scry's two or more going to the bottom are then ordered
    /// (`scry_order`); more, a decision a card (that card, or none for the
    /// rest staying on top), so the options grow with the cards and not
    /// with their subsets.
    fn scry_down(&mut self, p: PlayerId, top: &[ObjId], graveyard: bool) -> Vec<ObjId> {
        let count = u32::try_from(top.len()).unwrap_or(u32::MAX);
        let kind = if graveyard {
            DecisionKind::Surveil { count }
        } else {
            DecisionKind::Scry { count }
        };
        let wrap = |ids: Vec<ObjId>| {
            if graveyard {
                Choice::SurveilGraveyard(ids)
            } else {
                Choice::ScryBottom(ids)
            }
        };
        if count <= crate::decision::SCRY_SUBSETS_MAX {
            let options: Vec<Choice> = (0..(1u32 << count))
                .map(|mask| {
                    wrap(
                        top.iter()
                            .enumerate()
                            .filter(|(i, _)| mask & (1 << i) != 0)
                            .map(|(_, id)| *id)
                            .collect(),
                    )
                })
                .collect();
            let k = self.choose_mid(p, kind, options.clone());
            let down = match options.into_iter().nth(k) {
                Some(Choice::ScryBottom(ids) | Choice::SurveilGraveyard(ids)) => ids,
                _ => Vec::new(),
            };
            // Cards put into a graveyard have no order to choose.
            return if graveyard {
                down
            } else {
                self.scry_order(p, down, true)
            };
        }
        let mut left = top.to_vec();
        let mut down = Vec::new();
        while !left.is_empty() {
            let mut options = Vec::with_capacity(left.len() + 1);
            options.push(wrap(Vec::new()));
            options.extend(left.iter().map(|id| wrap(vec![*id])));
            let k = self.choose_mid(p, kind, options);
            if k == 0 || k > left.len() {
                break;
            }
            down.push(left.remove(k - 1));
        }
        down
    }

    /// `cards` (nearest the top first), which a scry, surveil or fateseal
    /// of up to `SCRY_SUBSETS_MAX` cards by `p` puts on the bottom
    /// (`bottom`) or back on top "in any order" (CR 701.22a, 701.25a,
    /// 701.29a), in the order `p` chooses: one decision listing every
    /// order, the current one first (so unscripted they keep it). One card
    /// has no order to choose and asks nothing.
    fn scry_order(&mut self, p: PlayerId, cards: Vec<ObjId>, bottom: bool) -> Vec<ObjId> {
        // Every order of the indices, in lexicographic order: the
        // identity first (at most 4! = 24).
        fn orders(rest: &mut Vec<usize>, prefix: &mut Vec<usize>, out: &mut Vec<Vec<usize>>) {
            if rest.is_empty() {
                out.push(prefix.clone());
                return;
            }
            for i in 0..rest.len() {
                let x = rest.remove(i);
                prefix.push(x);
                orders(rest, prefix, out);
                prefix.pop();
                rest.insert(i, x);
            }
        }
        if cards.len() < 2 {
            return cards;
        }
        let mut all = Vec::new();
        orders(&mut (0..cards.len()).collect(), &mut Vec::new(), &mut all);
        let options: Vec<Choice> = all
            .iter()
            .map(|q| Choice::Order(q.iter().map(|i| cards[*i]).collect()))
            .collect();
        let k = self.choose_mid(p, DecisionKind::ScryOrder { bottom }, options.clone());
        match options.into_iter().nth(k) {
            Some(Choice::Order(ids)) => ids,
            _ => cards,
        }
    }

    /// The cards of `top` a scry, surveil or fateseal left on top of
    /// `owner`'s library, put back "in any order" (CR 701.22a, 701.25a,
    /// 701.29a). Of up to `SCRY_SUBSETS_MAX` cards looked at, one
    /// decision (`scry_order`); of more, `p` picks each from the top down.
    /// Unscripted, they keep their order.
    fn scry_order_top(&mut self, p: PlayerId, owner: PlayerId, top: &[ObjId], down: &[ObjId]) {
        // Which of them went where, and in what order, only `p` knows: a
        // player who had seen some of them no longer knows where they are.
        let hidden =
            |s: &Self, id: &ObjId| s.objects.get(*id).is_some_and(|o| o.zone == Zone::Library);
        if top.iter().filter(|id| hidden(self, id)).count() >= 2 {
            for id in top {
                if hidden(self, id) {
                    self.objects[*id].revealed &= 1 << p.index().min(7);
                }
            }
        }
        let mut left: Vec<ObjId> = top
            .iter()
            .copied()
            .filter(|id| !down.contains(id))
            .collect();
        if left.len() < 2 {
            return;
        }
        let m = left.len();
        let order = if top.len() <= crate::decision::SCRY_SUBSETS_MAX as usize {
            self.scry_order(p, left, false)
        } else {
            let mut order = Vec::with_capacity(m);
            while left.len() > 1 {
                let options: Vec<Choice> = left
                    .iter()
                    .map(|id| Choice::Target(Target::Object(*id)))
                    .collect();
                let k = self.choose_mid(p, DecisionKind::ChooseCard, options);
                order.push(left.remove(k.min(left.len() - 1)));
            }
            order.extend(left);
            order
        };
        // The kept cards are the library's top `m` (its end), in some order.
        let lib = &mut self.player_mut(owner).library;
        let len = lib.len();
        debug_assert!(lib[len - m..].iter().all(|id| order.contains(id)));
        for (i, id) in order.into_iter().enumerate() {
            lib[len - 1 - i] = id;
        }
    }

    /// CR 608.3f, 707.10f: a copy of a permanent spell becomes a token as it
    /// enters (not "created").
    fn copy_becomes_token(&mut self, spell: ObjId) {
        let o = &mut self.objects[spell];
        if o.cast.copy() {
            o.kind = ObjKind::Token;
        }
    }

    /// CR 608: resolve the top object of the stack.
    #[allow(clippy::too_many_lines)]
    pub(super) fn resolve_top(&mut self) {
        let Some(spell) = self.stack.last().copied() else {
            return;
        };
        self.count_resolution();
        let obj = self.objects[spell].clone();
        if obj.kind == ObjKind::Ability {
            let outer = self.watch_chosen;
            if !self.temp_copies.is_empty() {
                self.watch_chosen = self.choice_before_copy(spell);
            }
            self.resolve_ability(spell);
            self.watch_chosen = outer;
            return;
        }
        let pool = std::sync::Arc::clone(&self.pool);
        let def = pool.get(obj.def);
        // CR 702.140b-c: a mutating creature spell merges with its target,
        // or with an illegal one resolves as a creature spell.
        if def.mutating && self.resolve_mutating(spell) {
            return;
        }
        if let Some(spec) = def.enchant() {
            // CR 303.4f, 608.2b: an Aura spell whose target is illegal is
            // countered; otherwise it enters attached to the target.
            let target = obj.targets.first().copied();
            let legal = target
                .is_some_and(|t| self.is_legal_target_for(obj.controller, spec, t, Some(spell)));
            if !legal
                && self.pool.get(obj.card).bestow_face == Some(self.pool.unchanged_text(obj.def))
            {
                // CR 702.103e (608.3b): a bestowed Aura spell with an
                // illegal target stops being bestowed and resolves as the
                // enchantment creature spell it is.
                self.objects[spell].def = obj.card;
                self.copy_becomes_token(spell);
                self.cbump();
                self.emit(Event::Resolve {
                    spell,
                    def: obj.card,
                });
                self.choose_copy_on_resolving(spell);
                let new = self.put_onto_battlefield(spell, obj.controller);
                if !self.spell_grants.is_empty() {
                    self.apply_spell_grants(spell, new);
                }
                return;
            }
            if !legal {
                self.emit(Event::Fizzle {
                    spell,
                    def: obj.def,
                });
                self.leave_stack(spell);
                return;
            }
            self.emit(Event::Resolve {
                spell,
                def: obj.def,
            });
            // CR 303.4i: a legal target it can't be attached to ("This land
            // can't be enchanted by other Auras.", Consecrate Land): the
            // Aura is put into the graveyard instead of entering.
            if let Some(Target::Object(t)) = target
                && self.protected_attachment(spell, t)
            {
                self.leave_stack(spell);
                return;
            }
            self.copy_becomes_token(spell);
            let new = self.put_onto_battlefield(spell, obj.controller);
            if !self.spell_grants.is_empty() {
                self.apply_spell_grants(spell, new);
            }
            if matches!(target, Some(Target::Object(_))) {
                self.enchant_as_entered(new, target);
            }
            self.cbump();
            return;
        }
        let parts: Option<(&[TargetSpec], &[Effect])> =
            (def.spell_ability().is_some() || def.modes().is_some()).then(|| {
                (
                    crate::state::targets_in(&pool, &obj),
                    crate::state::effects_in(&pool, &obj),
                )
            });
        // CR 702.47a: the spliced cards' effects (and targets) follow the
        // spell's own.
        let spliced = if self.splices.is_empty() {
            None
        } else {
            self.splices.iter().find(|s| s.spell == spell).cloned()
        };
        // CR 702.96a: an overloaded spell's "target" reads "each".
        let overloaded = (obj.alt == AltCast::Overload)
            .then(|| pool.get(obj.card))
            .filter(|c| c.overload_face == Some(self.pool.unchanged_text(obj.def)))
            .and_then(|c| c.cast_targets().first().copied());
        if let Some((specs, effects)) = parts {
            let specs = spliced.as_ref().map_or(specs, |s| s.targets.as_slice());
            // CR 608.2b: targets that are no longer legal are ignored; if all
            // are illegal the spell does not resolve.
            let legal = self.targets_legal(
                obj.controller,
                specs,
                &obj.targets,
                Some(spell),
                None,
                None,
                0,
                &|i| self.target_part(spell, i),
            );
            // A spell whose optional targets were all declined has none.
            if all_illegal(&legal, &obj.targets) {
                self.emit(Event::Fizzle {
                    spell,
                    def: obj.def,
                });
                self.leave_stack(spell);
                return;
            }
            self.emit(Event::Resolve {
                spell,
                def: obj.def,
            });
            let mut ctx = EffectCtx {
                targets: obj.targets.to_vec(),
                division: self.division_of(spell),
                legal,
                x: self.x_of(spell),
                ..EffectCtx::new(spell, obj.controller)
            };
            // The spell's own effects see its own targets ("those creatures"
            // of a variable group run to the end of the list).
            let all = spliced.is_some().then(|| ctx.clone());
            if let Some(sp) = &spliced {
                ctx.targets.truncate(sp.own);
                ctx.legal.truncate(sp.own);
            }
            let split = self.mode_splits_of(spell);
            let outer = self.begin_this_way(spell);
            // "The damage can't be prevented" covers the spell's damage
            // dealt before the sentence too (CR 615.12).
            // "If X is 5 or more, ... the damage can't be prevented"
            // (Banefire): the condition as the spell resolves.
            let unpreventable_if = def.uncounterable_if.is_some_and(|(i, u)| {
                u && {
                    let c = pool.condition(i).clone();
                    self.condition_for(&c, obj.controller, spell, None)
                }
            });
            if (unpreventable_if || effects.contains(&Effect::DamageUnpreventable))
                && let Some(log) = &mut self.this_way
            {
                log.unpreventable = true;
            }
            if effects.contains(&Effect::ExcessToController)
                && let Some(log) = &mut self.this_way
            {
                log.excess_to_controller = true;
            }
            // "If the creature you control has trample, excess damage is
            // dealt to that creature's controller instead." (Ram Through):
            // a sentence after the damage that modifies it (CR 608.2c),
            // judged before the damage is dealt.
            for e in effects {
                if let Effect::IfTarget {
                    n,
                    filter,
                    then,
                    negated,
                    last_known,
                } = e
                    && then.as_slice() == [Effect::ExcessToController]
                    && self.nth_target_matches(&ctx, *n, filter, *last_known) != *negated
                    && let Some(log) = &mut self.this_way
                {
                    log.excess_to_controller = true;
                }
            }
            // CR 702.131a: ascend on an instant or sorcery, first.
            if def.marks.has(crate::card::Marks::ASCEND) {
                self.ascend(obj.controller);
            }
            // CR 702.174j: a promised gift, before the spell's other
            // effects.
            if let Some(gift) = &def.gift
                && obj.cast.kicked()
            {
                self.apply_effects(&mut ctx, gift, &[]);
            }
            match overloaded {
                Some(spec) => self.apply_overloaded(&mut ctx, spec, effects),
                None => self.apply_effects(&mut ctx, effects, &split),
            }
            if let (Some(sp), Some(all)) = (&spliced, &all) {
                self.apply_spliced(all, sp);
            }
            self.order_pending_casts();
            self.end_this_way(outer);
            // CR 702.50a: epic's two spell abilities, last. A copy of the
            // spell has them too (CR 707.10); the copies epic makes don't.
            if def.keywords.contains(Keyword::Epic) {
                if let Some(i) = self.epic_made.iter().position(|s| *s == spell) {
                    self.epic_made.swap_remove(i);
                } else {
                    self.epic(spell);
                }
            }
        } else {
            self.emit(Event::Resolve {
                spell,
                def: obj.def,
            });
        }
        if let Some(o) = self.objects.get(spell)
            && o.zone == Zone::Stack
        {
            if def.is_permanent_card() {
                // What the spell's costs moved, for its own enters-with
                // replacement ("where X is the mana value of the returned
                // creature", Scarlet Spider, Ben Reilly; CR 608.3, 614.12):
                // only a spell whose costs moved something.
                let paid_outer = self
                    .paid_costs
                    .iter()
                    .any(|(o, _)| *o == spell)
                    .then(|| self.begin_this_way(spell));
                self.copy_becomes_token(spell);
                self.choose_copy_on_resolving(spell);
                // "... and is a Vampire in addition to its other types"
                // (The Tomb of Aclazotz).
                let added_type = if self.grave_cast_spells.is_empty() {
                    None
                } else {
                    self.grave_cast_spells
                        .iter()
                        .find(|(s, _)| *s == spell)
                        .and_then(|(_, r)| r.subtype)
                };
                let mut counters = self.cast_way_counters(spell);
                // "You may cast this card from your graveyard if .... If
                // you do, this creature enters with a +1/+1 counter on it."
                // (Undead Sprinter): cast by its own permission, which
                // casts it as with flashback but for no alternative cost
                // of a granted one (CR 614.1c), not by another effect's
                // (Muldrotha, the Gravetide).
                if counters.is_none()
                    && obj.cast.flashback()
                    && obj.alt == AltCast::None
                    && !obj.cast.copy()
                    && obj.cast.cast_from() == Some(Zone::Graveyard)
                    && let Some(g) = &def.graveyard_cast
                {
                    counters = g.counter;
                }
                // "If you cast a creature spell this way, that creature
                // enters with an additional +1/+1 counter on it." (Mikey &
                // Don, from the top of the library).
                if counters.is_none()
                    && !self.top_counter_spells.is_empty()
                    && let Some(i) = self.top_counter_spells.iter().position(|s| *s == spell)
                {
                    self.top_counter_spells.swap_remove(i);
                    counters = Some((CounterKind::PlusOnePlusOne, 1));
                }
                // "that creature enters with an additional +1/+1 counter on
                // it" (`Effect::SpellEntersWith`).
                let extra = if self.spell_counters.is_empty() {
                    0
                } else {
                    let n = self
                        .spell_counters
                        .iter()
                        .filter(|(s, ..)| *s == spell)
                        .map(|(_, n, _)| *n)
                        .sum::<u32>();
                    self.spell_counters.retain(|(s, ..)| *s != spell);
                    n
                };
                // A gained bloodthirst (CR 702.54a): if an opponent was
                // dealt damage this turn as it enters.
                let extra = if self.spell_bloodthirst.is_empty() {
                    extra
                } else {
                    let n = self
                        .spell_bloodthirst
                        .iter()
                        .filter(|(s, _)| *s == spell)
                        .map(|(_, n)| *n)
                        .sum::<u32>();
                    self.spell_bloodthirst.retain(|(s, _)| *s != spell);
                    let damaged = n > 0 && {
                        let c = crate::card::StaticCondition::happened(
                            crate::card::TurnEvent::Damaged,
                            crate::card::TurnWho::Opponent,
                        );
                        self.condition_now(&c, obj.controller, spell)
                    };
                    if damaged { extra + n } else { extra }
                };
                // "If you do, it enters tapped." (Kaldring, the Rimestaff).
                let tapped = self.exile_casts.as_ref().is_some_and(|e| {
                    e.riders && e.rider_spells.iter().any(|(s, r)| *s == spell && r.tapped)
                });
                // Every way it was cast has its say in how it enters (CR
                // 608.3a, 614.1c): the counters of the permission, those of
                // impending, sneak's "tapped and attacking".
                let mut enter = super::replace::Enter {
                    tapped,
                    counters,
                    ..Default::default()
                };
                // "If you cast a spell this way, that creature enters with
                // a finality counter on it." (CR 122.1h).
                if counters.is_none()
                    && self
                        .exile_casts
                        .as_ref()
                        .is_some_and(|e| e.finality.contains(&spell))
                {
                    enter = enter.add_counters(CounterKind::Finality, 1);
                }
                if obj.alt == AltCast::Impending
                    && let Some(i) = def.impending.as_deref()
                {
                    // CR 702.176a: "it enters with N time counters".
                    enter = enter.add_counters(CounterKind::Time, i.0);
                }
                if obj.alt == AltCast::Sneak {
                    enter.tapped = true;
                    enter.attacking_at = self.sneaking_at(spell);
                }
                let new = self.put_onto_battlefield_with(
                    spell,
                    obj.controller,
                    enter.add_counters(CounterKind::PlusOnePlusOne, extra),
                );
                if let Some(t) = added_type
                    && self
                        .objects
                        .get(new)
                        .is_some_and(|o| o.zone == Zone::Battlefield)
                {
                    let timestamp = self.tick();
                    self.effects.push(ContinuousEffect {
                        source: Some(new),
                        controller: obj.controller,
                        timestamp,
                        duration: Duration::Permanent,
                        affected: Affected::Objects(smallvec::smallvec![new]),
                        parts: smallvec::smallvec![Modification::AddSubtype(t)],
                    });
                    self.cbump();
                }
                if let Some(outer) = paid_outer {
                    self.end_this_way(outer);
                }
                if !self.spell_grants.is_empty()
                    && let Some(new) = self.current_object(spell)
                {
                    self.apply_spell_grants(spell, new);
                }
            } else if !self.hold_resolution(spell) {
                self.finish_spell(spell);
            }
        }
    }

    /// The last part of an instant or sorcery's resolution (CR 608.2n): it
    /// leaves the stack for its owner's graveyard, or where a rule or its
    /// own text puts it instead.
    fn finish_spell(&mut self, spell: ObjId) {
        let pool = std::sync::Arc::clone(&self.pool);
        let (def, cast, controller) = {
            let o = &self.objects[spell];
            (pool.get(o.def), o.cast, o.controller)
        };
        if def.keywords.contains(Keyword::Paradigm) && !cast.adventure() {
            // "Exile this spell" is part of its resolution, before what
            // rebound or another effect would replace (its being put into
            // a graveyard as the last part, CR 608.2n), and a copy's
            // controller has paradigm too (CR 702.192a, 707.10).
            self.exile_on_resolve.retain(|(s, _)| *s != spell);
            self.exile_then_on_resolve.retain(|e| e.spell != spell);
            self.paradigm(spell);
        } else if cast.copy() {
            // CR 707.10a: a copy ceases to exist off the stack (no
            // buyback to hand, no adventure in exile).
            self.leave_stack(spell);
        } else if let ways = self.own_ways(spell)
            && ways != 0
        {
            self.finish_own_way(spell, ways);
        } else if cast.adventure() {
            self.finish_adventure(spell);
        } else if !(def.keywords.contains(Keyword::Cipher) && self.encode(spell, controller)) {
            self.leave_stack(spell);
            // CR 702.55a: haunt on an instant or sorcery triggers as it
            // is put into a graveyard during its resolution.
            if let Some(ability) = def.haunt_spell
                && let Some(card) = self.current_object(spell)
                && self.objects[card].zone == Zone::Graveyard
            {
                let timestamp = self.tick();
                self.pending_triggers.push(crate::state::PendingTrigger {
                    trigger_other: None,
                    controller,
                    ability: StackAbility {
                        ability,
                        source: card,
                        def: self.objects[card].def,
                        trigger_obj: None,
                        trigger_player: None,
                        trigger_amount: 0,
                    },
                    timestamp,
                });
            }
        }
    }

    /// CR 608.2g, 608.2n: with spells still to be cast as part of its
    /// resolution, `id` stays on the stack until they have been
    /// (`finish_held_resolution`): "While you're casting your free spell,
    /// the Expertise spell is still on the stack. ... It can target the
    /// Expertise spell" (Baral's Expertise's ruling). Whether it does.
    pub(super) fn hold_resolution(&mut self, id: ObjId) -> bool {
        let Some(e) = self.exile_casts.as_mut() else {
            return false;
        };
        let exile = std::mem::take(&mut e.then_exile);
        if e.pending.is_empty() || e.unfinished.is_some() {
            return false;
        }
        e.unfinished = Some((id, exile));
        true
    }

    /// Ends the resolution `hold_resolution` left open, if there is one:
    /// the spell or ability leaves the stack.
    pub(super) fn finish_held_resolution(&mut self) -> bool {
        let Some(e) = self.exile_casts.as_mut() else {
            return false;
        };
        let Some((id, exile)) = e.unfinished.take() else {
            return false;
        };
        let copies = std::mem::take(&mut e.then_copy);
        if copies > 0
            && let Some(controller) = self.objects.get(id).map(|o| o.controller)
            && let Some(at) = self.stack.iter().position(|s| *s == id)
        {
            // What it cast is all that is above it (CR 608.2g): the
            // triggers wait for a player to receive priority.
            let cast: Vec<ObjId> = self.stack[at + 1..].to_vec();
            for s in cast {
                for _ in 0..copies {
                    self.copy_spell_object(s, controller, true, None);
                }
            }
        }
        let Some(e) = self.exile_casts.as_mut() else {
            return false;
        };
        if let Some((aura, host, controller)) = e.then_move_aura.take() {
            if self.stack.last() == Some(&id) {
                // The copy wasn't cast after all (CR 733.1), and ceases to
                // exist (CR 704.5e).
                let left: Vec<ObjId> = self
                    .player(controller)
                    .graveyard
                    .iter()
                    .copied()
                    .filter(|c| self.objects[*c].cast.copy())
                    .collect();
                for c in left {
                    self.remove_from_game(c);
                }
            } else {
                self.move_volute(aura, host, controller);
            }
        }
        let Some(e) = self.exile_casts.as_mut() else {
            return false;
        };
        if let Some((source, controller, effects)) = e.then_return.take() {
            let outer = self.begin_this_way(id);
            let mut ctx = EffectCtx::new(source, controller);
            self.apply_effects(&mut ctx, &effects, &[]);
            self.end_this_way(outer);
        }
        let Some(o) = self.objects.get(id).filter(|o| o.zone == Zone::Stack) else {
            return true;
        };
        if o.kind == ObjKind::Ability || exile && o.cast.copy() {
            self.remove_from_game(id);
        } else if exile {
            self.move_object(id, Zone::Exile, true);
        } else {
            self.finish_spell(id);
        }
        true
    }

    /// CR 608.2g: a player who is to cast several cards as an effect
    /// resolves casts them in the order they choose ("You can cast the
    /// copies in either order", Spelltwine's ruling): the next one is asked
    /// for while two or more different ones are left. One that can't be
    /// cast yet (its target would be a spell cast before it) isn't offered
    /// until it can.
    pub(super) fn order_pending_casts(&mut self) {
        let Some(e) = self.exile_casts.as_mut() else {
            return;
        };
        let ordered = std::mem::take(&mut e.ordered);
        let shown = std::mem::take(&mut e.shown);
        if ordered || e.unfinished.is_some() || e.pending.len() < 2 {
            return;
        }
        let p = e.pending[0].0;
        if e.pending.iter().any(|q| q.0 != p) {
            return;
        }
        let Some(e) = &self.exile_casts else {
            return;
        };
        // The last pending is cast first.
        let mut left: Vec<(ObjId, AltCast, crate::card::CardRef)> = e
            .pending
            .iter()
            .rev()
            .map(|(_, card, alt)| {
                let face = match self.pending_own_way(*card) {
                    Some(own) => self.own_way_face(p, *card, own),
                    None => e
                        .transformed
                        .iter()
                        .find(|(c, _)| c == card)
                        .map_or(self.objects[*card].def, |(_, f)| *f),
                };
                (*card, *alt, face)
            })
            .collect();
        let mut order: Vec<(ObjId, AltCast, crate::card::CardRef)> = Vec::new();
        while left.len() > 1 {
            let same = |x: &(ObjId, AltCast, crate::card::CardRef)| {
                x.1 == left[0].1
                    && x.2 == left[0].2
                    && self.pending_own_way(x.0).is_none()
                    && self.pending_own_way(left[0].0).is_none()
                    && self.objects[x.0].def == self.objects[left[0].0].def
            };
            if left.iter().all(same) {
                break;
            }
            let before: Vec<(ObjId, crate::card::CardRef)> =
                order.iter().map(|(c, _, f)| (*c, *f)).collect();
            let then = self.as_if_cast(p, &before);
            let mut next: Vec<usize> = (0..left.len())
                .filter(|i| {
                    let (card, alt, face) = left[*i];
                    then.pending_castable(p, card, alt, face)
                })
                .collect();
            if next.is_empty() {
                next = (0..left.len()).collect();
            }
            let k = if next.len() == 1 {
                0
            } else {
                let options = next
                    .iter()
                    .map(|i| {
                        let card = left[*i].0;
                        Choice::Discard {
                            card: shown
                                .iter()
                                .find(|(c, _)| *c == card)
                                .map_or_else(|| self.before_resolution(card), |(_, s)| *s),
                            def: self.objects[card].def,
                        }
                    })
                    .collect();
                self.choose_mid(p, DecisionKind::ChooseCard, options)
            };
            order.push(left.remove(next[k.min(next.len() - 1)]));
        }
        order.append(&mut left);
        if let Some(e) = self.exile_casts.as_mut() {
            e.pending = order
                .into_iter()
                .rev()
                .map(|(card, alt, _)| (p, card, alt))
                .collect();
        }
    }

    /// The counters a permanent spell enters with by the way it was cast:
    /// a finality counter, or its own "+1/+1 counter", from the permission
    /// it was cast from a graveyard by (`GameState::grave_cast_spells`, CR
    /// 122.1h, 614.1c). Free
    /// unless such a spell is being cast.
    #[inline]
    fn cast_way_counters(&mut self, spell: ObjId) -> Option<(CounterKind, u32)> {
        if self.grave_cast_spells.is_empty() {
            return None;
        }
        let i = self
            .grave_cast_spells
            .iter()
            .position(|(s, _)| *s == spell)?;
        let (_, r) = self.grave_cast_spells.remove(i);
        if r.counter.is_some() {
            return r.counter;
        }
        r.finality.then_some((CounterKind::Finality, 1))
    }

    /// CR 702.190b: a permanent spell whose sneak cost was paid enters
    /// tapped and attacking what the returned creature was attacking.
    #[cold]
    #[inline(never)]
    fn sneaking_at(&mut self, spell: ObjId) -> Option<Target> {
        let i = self.ninjutsu.iter().position(|(s, _)| *s == spell)?;
        Some(self.ninjutsu.remove(i).1)
    }

    /// CR 702.96a: an overloaded spell's effects, once for each object
    /// or player its target spec describes (no targeting, so hexproof and
    /// protection don't matter, CR 702.96b), as though that were the
    /// target: players in turn order, then permanents in timestamp order.
    /// A "for each ... this way" sentence is about all of them, so it
    /// happens once, after the last (CR 608.2c; Winds of Abandon).
    #[cold]
    #[inline(never)]
    fn apply_overloaded(&mut self, ctx: &mut EffectCtx, spec: TargetSpec, effects: &[Effect]) {
        let spec = self.pool.base_spec(spec);
        let mut each: Vec<Target> = self
            .players_in_turn_order()
            .map(Target::Player)
            .filter(|t| self.spec_matches(ctx.controller, spec, *t, Some(ctx.source), None, false))
            .collect();
        each.extend(
            self.battlefield
                .iter()
                .map(|id| Target::Object(*id))
                .filter(|t| {
                    self.spec_matches(ctx.controller, spec, *t, Some(ctx.source), None, false)
                }),
        );
        // "Counter each spell you don't control" (Counterflux): spells on
        // the stack, the top first; not the resolving spell itself.
        each.extend(
            self.stack
                .iter()
                .rev()
                .filter(|id| **id != ctx.source)
                .map(|id| Target::Object(*id))
                .filter(|t| {
                    self.spec_matches(ctx.controller, spec, *t, Some(ctx.source), None, false)
                }),
        );
        let once = effects
            .iter()
            .position(|e| {
                matches!(
                    e,
                    Effect::ForEachMovedController { .. } | Effect::SearchForEachMoved { .. }
                )
            })
            .unwrap_or(effects.len());
        let (effects, after) = effects.split_at(once);
        // "Destroy each creature": they leave at the same time (CR 603.10a,
        // 608.2h).
        let together = self.begin_together(each.len());
        for t in each {
            ctx.targets = vec![t];
            ctx.legal = vec![true];
            ctx.created = None;
            ctx.did = true;
            // "each creature that had a +1/+1 counter put on it this way"
            // (Fangs of Kalonia): the object this pass acts on.
            if let Some(log) = self.this_way.as_mut() {
                log.countered_objs.clear();
            }
            self.apply_effects(ctx, effects, &[]);
        }
        self.end_together(together);
        if !after.is_empty() {
            ctx.targets = Vec::new();
            ctx.legal = Vec::new();
            self.apply_effects(ctx, after, &[]);
        }
    }

    /// `Effect::CastCopy` (CR 707.12): a copy of each recipient card is
    /// made in exile, and its controller may cast it as the resolution
    /// finishes (free, or for its mana cost if they can pay it); a copy not
    /// cast ceases to exist. "If you do" sees whether one will be.
    #[cold]
    #[inline(never)]
    fn cast_copy(
        &mut self,
        ctx: &mut EffectCtx,
        what: Recipient,
        free: bool,
        among: crate::card::CopyAmong,
        times: crate::card::Num,
    ) {
        let cards = self.recipients(ctx, what);
        self.cast_copies_of(ctx, &cards, what, (free, 0), among, times);
    }

    /// `p` pays `more` generic mana to cast `copy`, free otherwise.
    fn copy_costs_more(&mut self, p: PlayerId, copy: ObjId, more: u8) {
        let e = self.exile_casts.get_or_insert_with(Box::default);
        e.riders = true;
        let rider = crate::card::CastRider {
            more,
            ..crate::card::CastRider::default()
        };
        e.effect_riders.push((p, copy, rider));
    }

    /// Create a copy of the card `def` (CR 707.12), in no zone of its
    /// owner's and so made in exile, which `p` may cast, paying its costs,
    /// or it ceases to exist. No object the game had stands for it, so the
    /// question names it in its labels.
    #[cold]
    pub(super) fn cast_created_copy(&mut self, def: crate::card::CardRef, p: PlayerId) {
        let copy = self.new_object(def, p, Zone::Exile);
        self.objects[copy].cast = self.objects[copy].cast.copied();
        self.player_mut(p).exile.push(copy);
        let casts = self.effect_casts(p, copy, AltCast::None, &|_, _| true);
        let cast = !casts.is_empty()
            && self.choose_mid_labeled(
                p,
                DecisionKind::ChooseOption { def },
                vec![Choice::Mode(0), Choice::Mode(1)],
                vec![
                    format!("cast the copy of {}", self.pool.get(def).name),
                    "don't cast it".to_string(),
                ],
            ) == 0;
        if !cast {
            self.remove_from_game(copy);
            return;
        }
        self.choose_effect_cast(p, copy, &casts);
        self.exile_casts
            .get_or_insert_with(Box::default)
            .pending
            .push((p, copy, AltCast::None));
    }

    /// Create a copy of a card, `def`, in `p`'s hand, which they may cast
    /// for {2} less, or it ceases to exist (CR 707.12, 704.5e). The
    /// decision names `shown`.
    #[cold]
    pub(super) fn cast_hand_copy_for_less(
        &mut self,
        shown: ObjId,
        def: crate::card::CardRef,
        p: PlayerId,
    ) {
        let copy = self.new_object(def, p, Zone::Hand);
        self.objects[copy].cast = self.objects[copy].cast.copied();
        self.player_mut(p).hand.push(copy);
        let e = self.exile_casts.get_or_insert_with(Box::default);
        e.shown.push((copy, shown));
        e.riders = true;
        let rider = crate::card::CastRider {
            less: 2,
            ..crate::card::CastRider::default()
        };
        e.effect_riders.push((p, copy, rider));
        if self
            .offer_exile_cast_face(copy, AltCast::None, p, &|_, _| true, shown)
            .is_none()
        {
            self.remove_from_game(copy);
        }
    }

    /// Spellweaver Volute: copy the card `aura` enchants, in the graveyard,
    /// and `p` may cast the copy without paying its mana cost; if they do,
    /// the rest waits until it has been cast (`move_volute`).
    #[cold]
    pub(super) fn cast_enchanted_copy(&mut self, aura: ObjId, p: PlayerId) {
        // As it last existed on the battlefield, if it has left (CR 608.2h).
        // One that left because its card had gone enchants nothing (ruling).
        let host = match self.objects.get(aura) {
            Some(o) if o.zone == Zone::Battlefield => o.attached_to,
            _ => self
                .lki
                .get(&aura)
                .and_then(|l| l.object.attached_to)
                .filter(|h| !self.unattached_from.contains(&(aura, *h))),
        };
        // The card may itself have left its graveyard since.
        let Some((host, def)) = host.and_then(|h| {
            self.objects
                .get(h)
                .or_else(|| self.lki.get(&h).map(|l| &l.object))
                .map(|o| (h, o.def))
        }) else {
            return;
        };
        let copy = self.new_object(def, p, Zone::Graveyard);
        self.objects[copy].cast = self.objects[copy].cast.copied();
        self.player_mut(p).graveyard.push(copy);
        self.exile_casts
            .get_or_insert_with(Box::default)
            .shown
            .push((copy, host));
        if self.offer_exile_cast_shown(copy, AltCast::Free, p, host) {
            if let Some(e) = self.exile_casts.as_mut() {
                e.then_move_aura = Some((aura, host, p));
            }
        } else {
            self.remove_from_game(copy);
        }
    }

    /// Spellweaver Volute's copy has been cast: exile `host`, the card
    /// `aura` enchanted, and attach the Aura to another its controller
    /// chooses. With none it is left attached to nothing, for the
    /// state-based actions (CR 704.5m).
    #[cold]
    fn move_volute(&mut self, aura: ObjId, host: ObjId, p: PlayerId) {
        if self
            .objects
            .get(host)
            .is_some_and(|o| o.zone == Zone::Graveyard)
        {
            self.move_object(host, Zone::Exile, true);
        }
        let Some(o) = self
            .objects
            .get(aura)
            .filter(|o| o.zone == Zone::Battlefield)
        else {
            return;
        };
        let Some(spec) = self.pool.get(o.def).enchant() else {
            return;
        };
        let options: Vec<Choice> = self
            .aura_hosts(aura, spec, o.controller)
            .into_iter()
            .filter(|t| *t != Target::Object(host))
            .map(Choice::Target)
            .collect();
        if options.is_empty() {
            return;
        }
        let k = self.choose_mid(p, DecisionKind::ChooseCard, options.clone());
        if let Some(Choice::Target(Target::Object(to))) = options.get(k) {
            self.attach(aura, *to);
        }
    }

    /// `cast_copy` of `cards`, which `what` names; `more` is generic mana
    /// paid for each copy cast free ("by paying {1} rather than paying its
    /// mana cost", CR 118.9).
    pub(super) fn cast_copies_of(
        &mut self,
        ctx: &mut EffectCtx,
        cards: &[Target],
        what: Recipient,
        (free, more): (bool, u8),
        among: crate::card::CopyAmong,
        times: crate::card::Num,
    ) {
        use crate::card::CopyAmong;
        let p = ctx.controller;
        // "Copy that card X times": X as the effect happens.
        let times = if times == crate::card::Num::N(1) {
            1
        } else {
            self.eval_num(times, ctx)
        };
        let alt = if free { AltCast::Free } else { AltCast::None };
        let mut any = false;
        // "Cast the copies if able": all of them made, then cast.
        let mut must: Vec<ObjId> = Vec::new();
        // "up to three of the copies": how many more may be cast; "with
        // total mana value 6 or less": how much mana value is left.
        let (mut left, mut mv_left) = match among {
            CopyAmong::Each | CopyAmong::Must => (u32::MAX, u32::MAX),
            CopyAmong::UpTo(n) => (u32::from(n), u32::MAX),
            CopyAmong::TotalMv(n) => (u32::MAX, u32::from(n)),
        };
        for t in cards.iter().copied() {
            if left == 0 {
                break;
            }
            let Target::Object(card) = t else {
                continue;
            };
            let Some(o) = self.objects.get(card) else {
                continue;
            };
            if matches!(o.zone, Zone::Battlefield | Zone::Stack) || o.kind != ObjKind::Card {
                continue;
            }
            // CR 202.3: its mana value, X 0 (CR 107.3) when cast free.
            let mv = self.mana_value(o);
            let def = o.def;
            let face_mv = move |st: &Self, f: crate::card::CardRef| {
                if f == def {
                    mv
                } else {
                    st.pool.get(f).mana_cost.mana_value()
                }
            };
            // The decision names the card as it was before this resolution
            // moved it ("exile target card ... and copy it"), an object
            // that exists while the decision is asked.
            let shown = match what {
                Recipient::Target(i) => match ctx.targets.get(i) {
                    Some(Target::Object(id)) => *id,
                    _ => card,
                },
                // "Exile ... Copy them.": the card as it was before this
                // resolution exiled it; one its costs exiled (Baron Helmut
                // Zemo's) was already in exile.
                _ => self
                    .this_way
                    .as_ref()
                    .and_then(|l| {
                        l.moved
                            .iter()
                            .enumerate()
                            .find(|(i, m)| m.new == card && *i >= l.paid)
                            .map(|(_, m)| m.old)
                    })
                    .unwrap_or(card),
            };
            // CR 707.12: each copy is made, then may be cast, in turn.
            for _ in 0..times {
                // Of several faces, the one cast counts (CR 709.3a, 712.11c).
                if left == 0 || mv > mv_left && self.pool.get(def).faces.is_empty() {
                    break;
                }
                let copy = self.new_object(def, p, Zone::Exile);
                self.objects[copy].cast = self.objects[copy].cast.copied();
                self.player_mut(p).exile.push(copy);
                self.exile_casts
                    .get_or_insert_with(Box::default)
                    .shown
                    .push((copy, shown));
                if more > 0 {
                    self.copy_costs_more(p, copy, more);
                }
                if among == CopyAmong::Must {
                    must.push(copy);
                    continue;
                }
                let within = |st: &Self, f: crate::card::CardRef| face_mv(st, f) <= mv_left;
                let cast = self.offer_exile_cast_face(copy, alt, p, &within, shown);
                if let Some(face) = cast {
                    any = true;
                    left -= 1;
                    mv_left = mv_left.saturating_sub(face_mv(self, face));
                } else {
                    self.remove_from_game(copy);
                }
            }
        }
        if !must.is_empty() {
            any = self.cast_copies_if_able(p, must, alt);
        }
        ctx.did = any;
    }

    /// "Cast the copies if able" (Spelltwine), with no choice to decline:
    /// each that can be cast, one that needs another on the stack to target
    /// (Counterspell) after it. The rest cease to exist (CR 707.12).
    /// Whether any will be cast.
    fn cast_copies_if_able(&mut self, p: PlayerId, mut copies: Vec<ObjId>, alt: AltCast) -> bool {
        let mut cast: Vec<(ObjId, crate::card::CardRef)> = Vec::new();
        while !copies.is_empty() {
            let then = (!cast.is_empty()).then(|| self.as_if_cast(p, &cast));
            let st = then.as_ref().unwrap_or(self);
            let Some((i, faces)) = copies.iter().enumerate().find_map(|(i, c)| {
                let faces = st.castable_faces(p, *c, alt);
                (!faces.is_empty()).then_some((i, faces))
            }) else {
                break;
            };
            let copy = copies.remove(i);
            if self.declines_hidden_cost(p, copy, &faces) {
                self.remove_from_game(copy);
                continue;
            }
            let face = self.choose_cast_face(p, copy, &faces);
            cast.push((copy, face));
        }
        for copy in copies {
            self.remove_from_game(copy);
        }
        // The last pending is cast first.
        let e = self.exile_casts.get_or_insert_with(Box::default);
        for (copy, _) in cast.iter().rev() {
            e.pending.push((p, *copy, alt));
        }
        !cast.is_empty()
    }

    /// `Effect::CopySpells`: `times` copies of each recipient spell. "Copy
    /// it" and "copy that spell" (the source or the triggering spell) copy
    /// it as it last existed on the stack if it has left (CR 707.10); a
    /// target spell must still be a legal target (CR 608.2b).
    #[cold]
    #[inline(never)]
    fn copy_spells(
        &mut self,
        ctx: &mut EffectCtx,
        what: Recipient,
        times: crate::card::Num,
        new_targets: bool,
        except: bool,
        gains: bool,
    ) {
        let spells: SmallVec<[ObjId; 2]> = match what {
            Recipient::Source => smallvec::smallvec![ctx.source],
            // A delayed trigger's "copy it" too: the spell as it last
            // existed on the stack if it was countered first (CR 608.2h;
            // Jeong Jeong's ruling).
            Recipient::TriggeringObject | Recipient::SameObject => {
                ctx.trigger_obj.into_iter().collect()
            }
            // "You may copy the spell countered this way" (Psychic
            // Rebuttal): not one the resolution failed to counter.
            other => self
                .recipients(ctx, other)
                .into_iter()
                .filter_map(|t| match t {
                    Target::Object(id) => Some(id),
                    Target::Player(_) => None,
                })
                .filter(|id| {
                    self.this_way
                        .as_ref()
                        .is_none_or(|log| !log.uncountered.contains(id))
                })
                .collect(),
        };
        // "When you cast this spell, copy it X times" (Photon Blast
        // Barrage): X is the spell's. Any other X is this ability's own
        // (Gogo, Master of Mimicry; CR 107.3a, 107.3k).
        let own_x = matches!(
            what,
            Recipient::Source | Recipient::TriggeringObject | Recipient::SameObject
        );
        let x = except.then(|| self.resolving_def(ctx));
        // "The copy gains haste": not part of what it copies (CR 707.2).
        let (x, gained) = if gains { (None, x) } else { (x, None) };
        // "If you do, those spells gain wither." (Spinerock Tyrant): the
        // spells copied and their copies (`Recipient::ThoseSpells`).
        let mut those: Vec<ObjId> = spells.to_vec();
        for spell in spells {
            let n = if own_x && times == crate::card::Num::X {
                self.x_chosen(spell).unwrap_or(ctx.x)
            } else {
                self.eval_num(times, ctx)
            };
            for _ in 0..n {
                let Some(copy) = self.copy_spell_object(spell, ctx.controller, new_targets, x)
                else {
                    ctx.did = false;
                    break;
                };
                if let Some(d) = gained {
                    self.copy_gains(ctx, copy, d);
                }
                those.push(copy);
            }
        }
        if let Some(log) = &mut self.this_way {
            log.group = those;
        }
    }

    /// "If the copy is a permanent spell, it gains haste and ...": what
    /// `from`'s `copy_except` lists, for the token the copy `copy` becomes,
    /// for as long as it is on the battlefield (`apply_spell_grants`). A
    /// copy of an instant or sorcery becomes nothing.
    fn copy_gains(&mut self, ctx: &EffectCtx, copy: ObjId, from: crate::card::CardRef) {
        let def = self.pool.get(from);
        let keywords = def
            .copy_except
            .as_ref()
            .map_or(KeywordSet::NONE, |x| x.keywords);
        let abilities: SmallVec<[crate::card::AbilityId; 2]> =
            def.except_ability_ids.iter().copied().collect();
        let mut grant = |keywords, ability| {
            self.spell_grants
                .push((copy, keywords, ctx.source, ctx.controller, true, ability));
        };
        if !keywords.is_empty() {
            grant(keywords, None);
        }
        for a in abilities {
            grant(KeywordSet::NONE, Some(a));
        }
    }

    /// `Effect::CopyForEachTarget`: a copy of the triggering spell for each
    /// object of `among` its single target could become (CR 707.10, 115.7).
    #[cold]
    #[inline(never)]
    fn copy_for_each_target(&mut self, ctx: &mut EffectCtx, among: Recipient, one: bool) {
        let Some(spell) = ctx.trigger_obj else {
            return;
        };
        let legal = self.other_targets_of(spell);
        let mut each: Vec<Target> = self
            .recipients(ctx, among)
            .into_iter()
            .filter(|t| matches!(t, Target::Object(_)) && legal.contains(t))
            .collect();
        // Beamsplitter Mage: one of them, the controller's choice.
        if one && each.len() > 1 {
            let index = self
                .objects
                .get(spell)
                .or_else(|| self.lki.get(&spell).map(|l| &l.object))
                .and_then(|o| o.targets.iter().position(|t| !t.is_none()))
                .unwrap_or(0);
            let options: Vec<Choice> = each.iter().copied().map(Choice::Target).collect();
            let k = self.choose_mid(
                ctx.controller,
                DecisionKind::CopyTarget { spell, index },
                options,
            );
            let chosen = each.get(k).copied();
            each = chosen.into_iter().collect();
        }
        self.copy_onto_each(ctx, spell, each);
    }

    /// A copy of `spell` for each of `each`, targeting it.
    pub(super) fn copy_onto_each(
        &mut self,
        ctx: &mut EffectCtx,
        spell: ObjId,
        mut each: Vec<Target>,
    ) {
        while !each.is_empty() {
            // The copier puts the copies on the stack in the order they
            // choose (CR 707.10, 405.3): the next copy's target asked
            // while two or more remain, battlefield order the default.
            let k = if each.len() > 1 {
                let options: Vec<Choice> = each.iter().copied().map(Choice::Target).collect();
                self.choose_mid(ctx.controller, DecisionKind::ChooseCard, options)
            } else {
                0
            };
            let t = each.remove(k);
            // "This spell can't be copied." (CR 101.2).
            if self
                .copy_spell_object_with(spell, ctx.controller, false, None, Some(t))
                .is_none()
            {
                ctx.did = false;
                break;
            }
        }
    }

    /// What `spell`, a spell or ability on the stack with a single target
    /// (or as it last existed there), could target instead.
    pub(super) fn other_targets_of(&self, spell: ObjId) -> Vec<Target> {
        let Some(o) = self
            .objects
            .get(spell)
            .filter(|o| o.zone == Zone::Stack)
            .or_else(|| self.lki.get(&spell).map(|l| &l.object))
        else {
            return Vec::new();
        };
        let specs = crate::state::new_target_specs(&self.pool, o);
        let Some(current) = o.targets.iter().copied().find(|t| !t.is_none()) else {
            return Vec::new();
        };
        // An ability's targets are judged from its source.
        let source = o.ability.map_or(spell, |sa| sa.source);
        // CR 707.10d: each of a copy's targets is the one creature, which
        // must be legal for each instance of the word "target", one that
        // was declined ("up to one") too; seen from the original spell's
        // controller (Ink-Treader Nephilim's ruling).
        let caster = o.controller;
        let mut legal: Option<Vec<Target>> = None;
        for n in 0..o.targets.len() {
            let Some(spec) = crate::card::spec_for(&specs, n) else {
                return Vec::new();
            };
            let here = self.legal_targets(caster, spec, Some(source));
            match &mut legal {
                Some(l) => l.retain(|t| here.contains(t)),
                None => legal = Some(here.into_iter().collect()),
            }
        }
        let mut legal = legal.unwrap_or_default();
        legal.retain(|t| *t != current);
        legal
    }

    /// CR 707.10, 707.10b: a copy of the ability object `orig` on the
    /// stack, with its source, mode, X, and targets, controlled by
    /// `controller` (who may choose new targets with `new_targets`). A
    /// copy of an activated ability isn't activated.
    #[cold]
    #[inline(never)]
    fn copy_ability_object(
        &mut self,
        of: ObjId,
        controller: PlayerId,
        new_targets: bool,
        retarget: Option<Target>,
    ) -> ObjId {
        let orig = self.objects[of].clone();
        self.copy_ability_from(orig, of, controller, new_targets, retarget)
    }

    /// What the creature returned for the ninjutsu ability or sneaked spell
    /// `of` was attacking, for its copy (CR 707.10).
    fn copy_ninjutsu(&mut self, of: ObjId, copy: ObjId) {
        if let Some(&(_, at)) = self.ninjutsu.iter().find(|(s, _)| *s == of) {
            self.ninjutsu.push((copy, at));
        }
    }

    /// `copy_ability_object` of `orig`, the ability `of` as it is or as it
    /// last existed on the stack.
    fn copy_ability_from(
        &mut self,
        orig: crate::state::GameObject,
        of: ObjId,
        controller: PlayerId,
        new_targets: bool,
        retarget: Option<Target>,
    ) -> ObjId {
        let timestamp = self.tick();
        let copy = self.objects.insert(crate::state::GameObject {
            controller,
            owner: controller,
            timestamp,
            ..orig
        });
        self.stack.push(copy);
        self.retarget_copy(copy, retarget);
        // As it last existed on the stack, if it has left (CR 608.2h).
        if let Some(x) = self
            .x_chosen(of)
            .or_else(|| self.lki.get(&of).map(|l| l.x).filter(|x| *x > 0))
        {
            self.x_values.push((copy, x));
        }
        if let Some(&(_, other)) = self.trigger_others.iter().find(|(s, _)| *s == of) {
            self.trigger_others.push((copy, other));
        }
        if self.moved_source_known.contains(&of) {
            self.moved_source_known.push(copy);
        }
        self.copy_ninjutsu(of, copy);
        self.copy_division_and_costs(of, copy);
        self.cbump();
        if new_targets {
            self.pick_new_targets(copy, controller, false);
        }
        self.emit_targeted_objects(copy);
        copy
    }

    /// CR 707.10: `copy`, a copy of the spell or ability `of`, has its
    /// division (of damage or counters, CR 601.2d), and what its costs
    /// sacrificed or moved ("the sacrificed permanent", Fatal Grudge;
    /// Fling's "the sacrificed creature's power").
    fn copy_division_and_costs(&mut self, of: ObjId, copy: ObjId) {
        if let Some(d) = self
            .divisions
            .iter()
            .find(|(s, _)| *s == of)
            .map(|d| &d.1)
            .or_else(|| self.lki.get(&of).and_then(|l| l.division.as_ref()))
        {
            let d = d.clone();
            self.divisions.push((copy, d));
        }
        // The granter it names (`Recipient::Granter`).
        if let Some(&by) = self.granters.iter().find(|g| g.ability == of) {
            self.granters.push(crate::state::GrantedBy {
                ability: copy,
                ..by
            });
        }
        if !self.paid_costs.is_empty()
            && let Some((_, moved)) = self.paid_costs.iter().find(|(o, _)| *o == of)
        {
            let moved = moved.clone();
            self.paid_costs.push((copy, moved));
        }
        // "each creature that convoked it" (Venerated Loxodon).
        if let Some((_, by)) = self.convoked.iter().find(|(s, _)| *s == of) {
            let by = by.clone();
            self.convoked.push((copy, by));
        }
        // "exiled with it" of the cards delve exiled (Murktide Regent).
        if !self.linked_exiles.is_empty() {
            let delved: Vec<crate::state::LinkedExile> = self
                .linked_exiles
                .iter()
                .filter(|l| l.source == of && !l.until)
                .map(|l| crate::state::LinkedExile { source: copy, ..*l })
                .collect();
            self.linked_exiles.extend(delved);
        }
    }

    /// Each target of `copy` becomes `to`.
    fn retarget_copy(&mut self, copy: ObjId, to: Option<Target>) {
        if let (Some(to), Some(o)) = (to, self.objects.get_mut(copy)) {
            for t in &mut o.targets {
                if !t.is_none() {
                    *t = to;
                }
            }
        }
    }

    /// CR 707.10: a copy of the spell `of` on the stack (as it last
    /// existed there if it has left), controlled by `controller`, with the
    /// spell's choices: mode, X, targets, division, how it was cast
    /// (overloaded). With `new_targets`, its controller may change each
    /// target to another legal one (CR 707.10c). `except` is a definition
    /// whose copy exceptions apply to the copy (CR 707.9b).
    #[cold]
    #[inline(never)]
    pub(super) fn copy_spell_object(
        &mut self,
        of: ObjId,
        controller: PlayerId,
        new_targets: bool,
        except: Option<crate::card::CardRef>,
    ) -> Option<ObjId> {
        self.copy_spell_object_with(of, controller, new_targets, except, None)
    }

    /// `copy_spell_object`; with `retarget`, the copy's `n`th target is that
    /// object instead (set before it becomes targeted).
    #[allow(clippy::too_many_lines)]
    fn copy_spell_object_with(
        &mut self,
        of: ObjId,
        controller: PlayerId,
        new_targets: bool,
        except: Option<crate::card::CardRef>,
        retarget: Option<Target>,
    ) -> Option<ObjId> {
        let orig = match self.objects.get(of) {
            // CR 707.10: an activated or triggered ability on the stack is
            // copied the same way ("Copy target triggered ability you
            // control"); the copy has the same source (CR 707.10b).
            Some(o) if o.zone == Zone::Stack && o.kind == ObjKind::Ability => {
                // "This ability can't be copied" (Gogo, Master of Mimicry).
                if o.ability.is_some_and(|sa| {
                    matches!(self.pool.ability(sa.ability),
                        crate::card::AbilityDef::Activated(ab) if ab.cost.uncopyable)
                }) {
                    return None;
                }
                return Some(self.copy_ability_object(of, controller, new_targets, retarget));
            }
            Some(o) if o.zone == Zone::Stack && o.kind == ObjKind::Card => o.clone(),
            Some(_) => return None,
            None => match self.lki.get(&of) {
                Some(l) if l.object.zone == Zone::Stack && l.object.kind == ObjKind::Card => {
                    l.object.clone()
                }
                // A countered ability (`counter_spell`): copied as it last
                // existed on the stack.
                Some(l) if l.object.zone == Zone::Stack && l.object.kind == ObjKind::Ability => {
                    let orig = l.object.clone();
                    if orig.ability.is_some_and(|sa| {
                        matches!(self.pool.ability(sa.ability),
                            crate::card::AbilityDef::Activated(ab) if ab.cost.uncopyable)
                    }) {
                        return None;
                    }
                    return Some(self.copy_ability_from(
                        orig,
                        of,
                        controller,
                        new_targets,
                        retarget,
                    ));
                }
                _ => return None,
            },
        };
        // "This spell can't be copied." (CR 101.2).
        if self.pool.get(orig.def).uncopyable {
            return None;
        }
        let copy = self.new_object(orig.def, controller, Zone::Stack);
        let except = self.except_over(except, orig.except);
        self.stack.push(copy);
        {
            let o = &mut self.objects[copy];
            o.card = orig.card;
            o.except = except;
            o.controller = controller;
            o.cast = orig.cast.copied();
            // "the gift was also promised to the same opponent for the
            // copy" (Into the Flood Maw).
            o.chosen = orig.chosen;
            // CR 707.10: the copy keeps the choices made as the spell was
            // cast, an alternative cost among them (overload; blitz and
            // prowl, cast for the card's alternative cost; dash; "if this
            // spell's mayhem cost was paid"). Not the ones cards ask about
            // as a way of casting, which a copy wasn't: "escaped" (CR
            // 702.138b), "foretold" (CR 702.143c), "was cast using
            // web-slinging".
            o.alt = if matches!(
                orig.alt,
                AltCast::Overload
                    | AltCast::AltCost
                    | AltCast::Dash
                    | AltCast::Mayhem
                    | AltCast::Sneak
                    | AltCast::Madness
                    | AltCast::Warp
                    | AltCast::Impending
            ) {
                orig.alt
            } else {
                AltCast::None
            };
            o.targets.clone_from(&orig.targets);
        }
        self.retarget_copy(copy, retarget);
        // CR 702.50a, 707.2: a copy of the copy epic made has no epic either.
        if self.epic_made.contains(&of) {
            self.epic_made.push(copy);
        }
        // CR 702.190b: what the creature returned for the sneak cost was
        // attacking, for the copy too.
        if orig.alt == AltCast::Sneak {
            self.copy_ninjutsu(of, copy);
        }
        // As it last existed on the stack, if it has left (CR 608.2h).
        if let Some(x) = self
            .x_chosen(of)
            .or_else(|| self.lki.get(&of).map(|l| l.x).filter(|x| *x > 0))
        {
            self.x_values.push((copy, x));
        }
        // "If this spell was kicked, it has split second.": so is the copy
        // (CR 707.10).
        if let Some((kw, cond)) = self.pool.get(orig.def).keywords_if {
            let c = self.pool.condition(cond).clone();
            if self.condition_for(&c, controller, copy, None) {
                self.spell_gains.push((copy, kw));
            }
        }
        self.copy_division_and_costs(of, copy);
        // CR 707.10: the additional cost was paid for the copy too, so what
        // paying it gives the creature goes for the copy (Chorus of the
        // Conclave).
        if let Some(&(_, n, _)) = self
            .spell_counters
            .iter()
            .find(|(s, _, paid)| *s == of && *paid)
        {
            self.spell_counters.push((copy, n, true));
        }
        // CR 702.47c: text spliced onto the spell is copied with it.
        if let Some(sp) = self
            .splices
            .iter()
            .find(|s| s.spell == of)
            .or_else(|| self.lki.get(&of).and_then(|l| l.spliced.as_deref()))
        {
            let sp = crate::state::Spliced {
                spell: copy,
                ..sp.clone()
            };
            self.splices.push(sp);
        }
        self.cbump();
        if new_targets {
            self.pick_new_targets(copy, controller, false);
        }
        let def = self.objects[copy].def;
        self.emit(Event::SpellCopied {
            player: controller,
            spell: copy,
            def,
        });
        self.emit_targeted_objects(copy);
        Some(copy)
    }

    /// The parts of `spell`'s splice costs other than mana (CR 702.47a).
    #[cold]
    #[inline(never)]
    fn pay_splice_costs(&mut self, spell: ObjId, caster: PlayerId) {
        let Some(sp) = self.splices.iter().find(|s| s.spell == spell) else {
            return;
        };
        let pool = std::sync::Arc::clone(&self.pool);
        let costs: Vec<&Cost> = sp
            .cards
            .iter()
            .filter_map(|(_, d)| pool.get(*d).splice.as_deref())
            .collect();
        for cost in costs {
            let pick = match &cost.sacrifice {
                Some(SacCost::Filter(f)) => {
                    let mut cands = self.sacrifice_candidates(
                        caster,
                        f,
                        spell,
                        cost.sacrifices_for(crate::card::PaidFor::CastOrActivate),
                    );
                    let targets = &self.objects[spell].targets;
                    cands.sort_by_key(|c| targets.contains(&Target::Object(*c)));
                    cands.first().copied()
                }
                _ => None,
            };
            self.pay_other_costs(caster, cost, spell, pick, None);
        }
    }

    /// CR 702.47a: a spliced card's effects, as part of the resolving
    /// spell, each card with its own slice of the spell's targets, after
    /// the spell's own.
    fn apply_spliced(&mut self, ctx: &EffectCtx, sp: &crate::state::Spliced) {
        let mut start = sp.own;
        let pool = std::sync::Arc::clone(&self.pool);
        for (_, d) in &sp.cards {
            let def = pool.get(*d);
            let n = def.cast_targets().len();
            let end = (start + n).min(ctx.targets.len());
            let from = start.min(end);
            let mut part = EffectCtx {
                targets: ctx.targets[from..end].to_vec(),
                legal: ctx.legal.get(from..end).unwrap_or(&[]).to_vec(),
                // A spliced card's counts are its own.
                counts: Some(*d),
                ..EffectCtx::new(ctx.source, ctx.controller)
            };
            start += n;
            let effects = def.spell_ability().map_or(&[][..], |(_, e)| e);
            self.apply_effects(&mut part, effects, &[]);
        }
    }

    /// CR 702.88a: `new`, a rebound spell cast from hand, was exiled as it
    /// resolved; at its controller's next upkeep it may be cast free.
    fn rebound(&mut self, new: ObjId, controller: PlayerId) {
        let Some(o) = self.objects.get_mut(new) else {
            return;
        };
        o.alt = AltCast::Rebounding;
        let def = o.def;
        let ability = self.pool.builtin(crate::card::Builtin::Rebound);
        self.delayed_triggers.push(crate::state::DelayedTrigger {
            controller,
            ability: crate::state::StackAbility {
                ability,
                source: new,
                def,
                trigger_obj: None,
                trigger_player: None,
                trigger_amount: 0,
            },
            this_turn: false,
            forever: false,
            watch_source: false,
            turn: self.turn_number,
            until: crate::state::DelayedUntil::ThisTurn,
            chosen: crate::state::Chosen::None,
        });
    }

    /// CR 702.50a: as an epic spell resolves, its controller can't cast
    /// spells for the rest of the game, and a delayed trigger copies the
    /// spell at the beginning of each of their upkeeps.
    #[cold]
    #[inline(never)]
    fn epic(&mut self, spell: ObjId) {
        let o = &self.objects[spell];
        let record = crate::state::EpicSpell {
            key: spell,
            controller: o.controller,
            def: o.def,
            card: o.card,
            x: self.x_chosen(spell),
            targets: o.targets.clone(),
        };
        let (controller, def) = (o.controller, o.def);
        self.epics.push(record);
        let ability = self.pool.builtin(crate::card::Builtin::Epic);
        self.delayed_triggers.push(crate::state::DelayedTrigger {
            controller,
            ability: crate::state::StackAbility {
                ability,
                source: spell,
                def,
                trigger_obj: None,
                trigger_player: None,
                trigger_amount: 0,
            },
            this_turn: false,
            forever: true,
            turn: self.turn_number,
            until: crate::state::DelayedUntil::ThisTurn,
            chosen: crate::state::Chosen::None,
            watch_source: false,
        });
    }

    /// CR 702.50a, 707.10: epic's copy of the spell keyed `key`, on the
    /// stack under its controller, with the spell's X and targets; its
    /// controller may choose new targets for it (CR 707.10c). The copy
    /// has no epic (it is a copy: `epic` skips copies).
    #[cold]
    #[inline(never)]
    fn epic_copy(&mut self, key: ObjId) {
        let Some(e) = self.epics.iter().find(|e| e.key == key).cloned() else {
            return;
        };
        let copy = self.new_object(e.def, e.controller, Zone::Stack);
        self.stack.push(copy);
        {
            let o = &mut self.objects[copy];
            o.card = e.card;
            o.controller = e.controller;
            o.cast = o.cast.copied();
            o.alt = AltCast::None;
            o.targets.clone_from(&e.targets);
        }
        if let Some(x) = e.x {
            self.x_values.push((copy, x));
        }
        let objects = &self.objects;
        self.epic_made
            .retain(|s| objects.get(*s).is_some_and(|o| o.zone == Zone::Stack));
        self.epic_made.push(copy);
        self.cbump();
        self.pick_new_targets(copy, e.controller, false);
        let def = self.objects[copy].def;
        self.emit(Event::SpellCopied {
            player: e.controller,
            spell: copy,
            def,
        });
        self.emit_targeted_objects(copy);
    }

    /// CR 702.192a: a resolved paradigm spell is exiled; the first time a
    /// spell its controller controls with its name resolves, a delayed
    /// trigger copies it at the beginning of each of their precombat main
    /// phases for the rest of the game.
    fn paradigm(&mut self, spell: ObjId) {
        let controller = self.objects[spell].controller;
        let card = self.objects[spell].card;
        let name = self.pool.get(card).name.clone();
        let first = !self
            .paradigms
            .iter()
            .any(|(p, c, _)| *p == controller && self.pool.get(*c).name == name);
        // CR 707.10a: a copy of the spell ceases to exist in exile.
        let new = self.exile_from_stack(spell);
        if !first {
            return;
        }
        self.paradigms.push((controller, card, new));
        let ability = self.pool.builtin(crate::card::Builtin::Paradigm);
        self.delayed_triggers.push(crate::state::DelayedTrigger {
            controller,
            ability: crate::state::StackAbility {
                ability,
                source: new,
                def: card,
                trigger_obj: None,
                trigger_player: None,
                trigger_amount: 0,
            },
            this_turn: false,
            forever: true,
            watch_source: false,
            turn: self.turn_number,
            until: crate::state::DelayedUntil::ThisTurn,
            chosen: crate::state::Chosen::None,
        });
    }

    /// A resolved adventure goes on an adventure in exile (CR 715.4); a
    /// resolved omen is shuffled into its owner's library.
    fn finish_adventure(&mut self, spell: ObjId) {
        let o = &self.objects[spell];
        let owner = o.owner;
        if self.pool.get(o.card).layout == Layout::Omen {
            // CR 702.34a: exiled instead of put anywhere else.
            if self.flashback_exiles(spell, o) {
                self.leave_stack(spell);
                return;
            }
            self.move_object(spell, Zone::Library, true);
            self.shuffle_library(owner);
            return;
        }
        let controller = o.controller;
        let new = self.move_object(spell, Zone::Exile, true);
        self.go_on_adventure(new, controller, owner);
    }

    /// CR 715.3d: `new`, exiled as the Adventure spell `controller`
    /// controlled resolved, may be played by that player from exile.
    fn go_on_adventure(&mut self, new: ObjId, controller: PlayerId, owner: PlayerId) {
        if controller != owner {
            // CR 715.3d: the spell's controller exiles it and is the
            // player who may play it, though not as an Adventure, for as
            // long as it stays exiled; its owner may not.
            if self.objects[new].zone == Zone::Exile {
                let e = self.exile_casts.get_or_insert_with(Box::default);
                e.playable.push(crate::state::PlayableExile {
                    one_of: None,
                    two: false,
                    card: new,
                    player: controller,
                    until: crate::card::PlayUntil::Forever,
                    cond: None,
                    own_ends: 0,
                    cast_only: false,
                    free: false,
                    source: new,
                    adventure: false,
                    faces: 1,
                    rider: crate::card::CastRider::default(),
                });
            }
            return;
        }
        self.objects[new].cast.set_adventure(true);
        self.player_mut(owner).adventures_in_exile += 1;
    }

    /// The color `source` chose as it entered (CR 607.2a), if it is still
    /// that object.
    pub(super) fn chosen_color_of(&self, ctx: &EffectCtx) -> Option<Color> {
        // Chosen for another ability (CR 607.5a).
        if ctx.lent.is_some() {
            return None;
        }
        self.objects.get(ctx.source).and_then(|o| o.chosen.color())
    }

    /// `chosen_color_of` for `ability` of `source`.
    pub(super) fn chosen_color_for(&self, source: ObjId, ability: AbilityId) -> Option<Color> {
        let color = self.objects.get(source)?.chosen.color()?;
        self.lent(source, ability).is_none().then_some(color)
    }

    /// The player chooses a color, creature type, or basic land type (as
    /// a permanent enters, CR 614.12, or as an effect resolves, CR 608.2d).
    #[allow(clippy::too_many_lines)] // one choice kind after another
    pub(super) fn choose_kind(
        &mut self,
        p: PlayerId,
        kind: ChoiceKind,
        def: crate::card::CardRef,
    ) -> Chosen {
        let (decision, options): (DecisionKind, Vec<Choice>) = match kind {
            // "Choose Khans or Dragons": `choose "1"` or `"2"` in a
            // scenario.
            // "As this creature enters, flip a coin." (Molten Sentry).
            ChoiceKind::Coin => {
                let first = self.first_flips_won(p);
                if first {
                    self.uncalled_flip_won(p);
                }
                let heads = first || self.flip_one_coin(p);
                return Chosen::Option(u8::from(!heads));
            }
            // "note your life total" (Sigarda's Splendor): no decision.
            ChoiceKind::NotedLife => {
                let life = self
                    .player(p)
                    .life
                    .clamp(i32::from(i16::MIN), i32::from(i16::MAX));
                return Chosen::NotedLife(i16::try_from(life).unwrap_or(0).to_le_bytes());
            }
            // "choose 2, 3, or 4 at random" (Haktos the Unscarred).
            ChoiceKind::RandomNumber { min, max } => {
                return Chosen::Number(rand::Rng::random_range(&mut self.rng, min..=max.max(min)));
            }
            // "choose an opponent at random" (Ruhan of the Fomori).
            ChoiceKind::RandomOpponent => {
                let players: Vec<PlayerId> = self.players_in_game().filter(|q| *q != p).collect();
                if players.is_empty() {
                    return Chosen::None;
                }
                let k = rand::Rng::random_range(&mut self.rng, 0..players.len());
                return Chosen::Player(players[k]);
            }
            ChoiceKind::Named(n) => (
                DecisionKind::ChooseOption { def },
                (0..usize::from(n)).map(Choice::Mode).collect(),
            ),
            // "Choose odd or even.": `choose "1"` (odd) or `"2"` (even).
            // "Choose a number between 0 and 10.": `choose "7"`.
            ChoiceKind::Number { min, max } => {
                // "Choose a number." (`max` 255, any number): the numbers
                // up to 20 are offered, past any card's mana value but
                // Gleemax's (CR 202.3), and up to the chooser's life or
                // the number of permanents if more (Choice of Damnations:
                // "lose that much life", "all but that many permanents");
                // a larger number does what the largest of those does.
                let max = if max == u8::MAX {
                    let life = u8::try_from(self.player(p).life.max(0)).unwrap_or(u8::MAX);
                    let perms = u8::try_from(self.battlefield.len()).unwrap_or(u8::MAX);
                    20.max(life).max(perms)
                } else {
                    max
                };
                let options: Vec<Choice> = (min..=max).map(|n| Choice::X(u32::from(n))).collect();
                let k = self.choose_mid(p, DecisionKind::ChooseOption { def }, options);
                return Chosen::Number(min.saturating_add(u8::try_from(k).unwrap_or(0)).min(max));
            }
            // A permanent, chosen once the permanent has entered
            // (`GameState::chosen_links`).
            ChoiceKind::OtherCreatureYouControl
            | ChoiceKind::CreatureToCopy
            | ChoiceKind::NonlandPermanent
            | ChoiceKind::CreatureYouControlAttach => {
                return Chosen::None;
            }
            // "choose a player", "choose an opponent" (`choose "player B"`
            // in a scenario): with two players, an opponent is forced.
            ChoiceKind::Player { opponent } => {
                let players: Vec<PlayerId> = self
                    .players_in_game()
                    .filter(|q| !opponent || *q != p)
                    .collect();
                let Some(&first) = players.first() else {
                    return Chosen::None;
                };
                if players.len() == 1 {
                    return Chosen::Player(first);
                }
                let options: Vec<Choice> = players
                    .iter()
                    .map(|q| Choice::Target(Target::Player(*q)))
                    .collect();
                let k = self.choose_mid(p, DecisionKind::ChooseOption { def }, options);
                return Chosen::Player(players.get(k).copied().unwrap_or(first));
            }
            // "choose an opponent and a card name other than a basic land
            // card name" (Booby Trap): one after the other.
            ChoiceKind::CardNameOf(crate::card::NameKind::OpponentAndNotBasicLand) => {
                let who = self.choose_kind(p, ChoiceKind::Player { opponent: true }, def);
                let name = ChoiceKind::CardNameOf(crate::card::NameKind::NotBasicLand);
                let name = self.choose_kind(p, name, def);
                return match (who.player(), name.card_ref()) {
                    (Some(who), Some(name)) => Chosen::card_for(who, name),
                    _ => name,
                };
            }
            // "choose two colors": a color, then another (`choose white`,
            // `choose blue` in scenarios).
            ChoiceKind::TwoColors => {
                let first = self.choose_kind(p, ChoiceKind::Color { except: None }, def);
                let Chosen::Color(a) = first else {
                    return Chosen::None;
                };
                let Chosen::Color(b) =
                    self.choose_kind(p, ChoiceKind::Color { except: Some(a) }, def)
                else {
                    return Chosen::None;
                };
                return Chosen::Colors(crate::mana::ColorSet::of([a, b]));
            }
            ChoiceKind::Parity => {
                let options = vec![Choice::Mode(0), Choice::Mode(1)];
                let labels = vec!["odd".to_string(), "even".to_string()];
                let k =
                    self.choose_mid_labeled(p, DecisionKind::ChooseOption { def }, options, labels);
                return Chosen::Parity(k == 0);
            }
            ChoiceKind::LandOrNonland => {
                let options = vec![Choice::Mode(0), Choice::Mode(1)];
                let labels = vec!["land".to_string(), "nonland".to_string()];
                let k =
                    self.choose_mid_labeled(p, DecisionKind::ChooseOption { def }, options, labels);
                return Chosen::LandOrNonland(k == 0);
            }
            // "look at an opponent's hand, then choose a card type other
            // than creature": `choose "N"`, the card types in CR 205.2a's
            // order, the excepted one left out.
            ChoiceKind::CardType { except, look, only } => {
                use crate::card::CardType as T;
                if look {
                    self.look_at_opponents_hand(p);
                }
                let types: Vec<T> = [
                    T::Artifact,
                    T::Battle,
                    T::Creature,
                    T::Enchantment,
                    T::Instant,
                    T::Kindred,
                    T::Land,
                    T::Planeswalker,
                    T::Sorcery,
                ]
                .into_iter()
                .filter(|t| Some(*t) != except && (only.is_empty() || only.contains(*t)))
                .collect();
                let options: Vec<Choice> = (0..types.len()).map(Choice::Mode).collect();
                let labels = types
                    .iter()
                    .map(|t| crate::decision::words(&format!("{t:?}")))
                    .collect();
                let k =
                    self.choose_mid_labeled(p, DecisionKind::ChooseOption { def }, options, labels);
                return Chosen::CardType(types[k.min(types.len() - 1)]);
            }
            ChoiceKind::Colors | ChoiceKind::ColorWord => (
                DecisionKind::ChooseColor,
                Color::ALL.into_iter().map(Choice::Color).collect(),
            ),
            ChoiceKind::Color { except } => (
                DecisionKind::ChooseColor,
                Color::ALL
                    .into_iter()
                    .filter(|c| Some(*c) != except)
                    .map(Choice::Color)
                    .collect(),
            ),
            ChoiceKind::CreatureType { except } => (
                DecisionKind::ChooseType,
                (0..self.pool.subtype_count())
                    .filter_map(|i| u16::try_from(i).ok().map(Subtype))
                    .filter(|s| s.is_creature_type() && Some(*s) != except)
                    .map(Choice::Subtype)
                    .collect(),
            ),
            ChoiceKind::PlaneswalkerType => (
                DecisionKind::ChooseType,
                (0..self.pool.subtype_count())
                    .filter_map(|i| u16::try_from(i).ok().map(Subtype))
                    .filter(|s| s.is_planeswalker_type())
                    .map(Choice::Subtype)
                    .collect(),
            ),
            // "choose a card name": the names of the cards in the game, in
            // name order (`choose "Lightning Bolt"` in a scenario).
            ChoiceKind::CardName { .. } | ChoiceKind::CardNameOf(_) => {
                use crate::card::{CardType, NameKind, Supertype, SupertypeSet, TypeSet};
                // "Look at an opponent's hand": seen by the chooser only
                // (CR 701.20a reveals to every player; looking doesn't).
                if let ChoiceKind::CardName { look: true, .. } = kind {
                    self.look_at_opponents_hand(p);
                }
                // "each opponent reveals their hand. You choose the name of
                // a nonland card revealed this way." (CR 701.20a).
                let revealed =
                    kind == ChoiceKind::CardNameOf(crate::card::NameKind::OpponentsRevealedNonland);
                if revealed {
                    let opps: SmallVec<[PlayerId; 4]> =
                        self.players_in_game().filter(|q| *q != p).collect();
                    for q in opps {
                        self.reveal_hand(q);
                    }
                }
                // Which names may be chosen: "nonland", "creature", "other
                // than a basic land card name".
                let allowed = |types: TypeSet, supertypes: SupertypeSet| {
                    let is = |t| types.contains(t);
                    let basic = supertypes.contains(Supertype::Basic);
                    match kind {
                        ChoiceKind::CardName { nonland, .. } => !(nonland && is(CardType::Land)),
                        ChoiceKind::CardNameOf(only) => match only {
                            NameKind::Creature => is(CardType::Creature),
                            NameKind::Land => is(CardType::Land),
                            NameKind::NotBasicLand | NameKind::OpponentAndNotBasicLand => {
                                !(is(CardType::Land) && basic)
                            }
                            NameKind::Artifact => is(CardType::Artifact),
                            NameKind::NonartifactNonland => {
                                !is(CardType::Artifact) && !is(CardType::Land)
                            }
                            NameKind::NoncreatureNonland => {
                                !is(CardType::Creature) && !is(CardType::Land)
                            }
                            NameKind::NonbasicLand => is(CardType::Land) && !basic,
                            NameKind::OpponentsRevealedNonland => !is(CardType::Land),
                        },
                        _ => true,
                    }
                };
                let options = if revealed {
                    let mut seen: Vec<(&str, ObjId, crate::card::CardRef)> = Vec::new();
                    for (id, o) in &self.objects {
                        if o.kind != ObjKind::Card || o.zone != Zone::Hand || o.owner == p {
                            continue;
                        }
                        // The names of a card's other faces too: a back
                        // face, a split half, an Adventure, an Omen, a
                        // prepare spell (CR 201.4, 712.19, 722.5).
                        let card = std::iter::once(o.card)
                            .chain(self.pool.get(o.card).faces.iter().copied());
                        for f in card {
                            let d = self.pool.get(f);
                            if !d.name.is_empty()
                                && allowed(d.types, d.supertypes)
                                && !seen.iter().any(|(n, _, _)| *n == d.name)
                            {
                                seen.push((d.name.as_str(), id, f));
                            }
                        }
                    }
                    seen.sort_by(|a, b| a.0.cmp(b.0));
                    seen.into_iter()
                        .map(|(_, card, def)| Choice::Discard { card, def })
                        .collect()
                } else {
                    // CR 201.4: any card name may be chosen, not only those
                    // of cards in the game: every card in the pool, each
                    // face's name too, once. The names the chooser knows
                    // come first (`Decision::listed` shows only these):
                    // the other players' cards they can see, then their
                    // own cards. A card in a zone hidden from them changes
                    // nothing here.
                    let mut names: std::collections::HashSet<&str> =
                        std::collections::HashSet::new();
                    let mut known: Vec<(bool, &str, crate::card::CardRef)> = Vec::new();
                    let mut know = |own: bool, r: crate::card::CardRef| {
                        let faces =
                            std::iter::once(r).chain(self.pool.get(r).faces.iter().copied());
                        for f in faces {
                            let d = self.pool.get(f);
                            if !d.token
                                && !d.emblem
                                && d.has_one_name()
                                && !self.pool.is_nameless(f)
                                && allowed(d.types, d.supertypes)
                                && names.insert(d.name.as_str())
                            {
                                known.push((own, d.name.as_str(), f));
                            }
                        }
                    };
                    // Public zones only, and a hand just looked at: what a
                    // later part of this resolution reveals mustn't
                    // reorder the options when the choice is replayed.
                    let looked = matches!(kind, ChoiceKind::CardName { look: true, .. });
                    for (_, o) in &self.objects {
                        if o.kind == ObjKind::Card
                            && o.owner != p
                            && ((o.zone.is_public() && !o.exiled_face_down())
                                || (looked && o.zone == Zone::Hand))
                        {
                            know(false, o.card);
                        }
                    }
                    for (_, o) in &self.objects {
                        if o.kind == ObjKind::Card && o.owner == p {
                            know(true, o.card);
                        }
                    }
                    // CR 723.4: not when another player chooses for p.
                    if !self.outside_hidden(p) {
                        for r in &self.player(p).sideboard {
                            know(true, *r);
                        }
                    }
                    known.sort_unstable_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)));
                    // Then the rest of the pool in name order, less the
                    // known names, of which the walk meets each in turn.
                    let mut skip: Vec<u32> = known
                        .iter()
                        .filter_map(|(_, n, _)| self.pool.name_rank(n))
                        .collect();
                    skip.sort_unstable();
                    let mut skip = skip.into_iter().peekable();
                    let pool = self.pool.nameable();
                    // With the answer known (the action is replayed), the
                    // list is needed only as far as that; two options, so
                    // that it was a question.
                    let enough = self
                        .mid
                        .answers
                        .get(self.mid.next)
                        .map_or(usize::MAX, |a| *a as usize + 2);
                    let enough = enough.min(known.len() + pool.len());
                    let mut options: Vec<Choice> = Vec::with_capacity(enough.max(known.len()));
                    options.extend(known.iter().map(|(_, _, def)| Choice::Discard {
                        card: ObjId::default(),
                        def: *def,
                    }));
                    // Ranks count from 1.
                    let mut last = 0;
                    for c in pool {
                        if options.len() >= enough {
                            break;
                        }
                        while skip.next_if(|r| *r < c.rank).is_some() {}
                        if c.rank == last
                            || skip.peek() == Some(&c.rank)
                            || !allowed(c.types, c.supertypes)
                        {
                            continue;
                        }
                        last = c.rank;
                        options.push(Choice::Discard {
                            card: ObjId::default(),
                            def: c.def,
                        });
                    }
                    options
                };
                (DecisionKind::ChooseCard, options)
            }
            ChoiceKind::CreatureTypeIn { types, len } => (
                DecisionKind::ChooseType,
                types[..usize::from(len).min(types.len())]
                    .iter()
                    .map(|s| Choice::Subtype(*s))
                    .collect(),
            ),
            ChoiceKind::LandType(set) => (
                DecisionKind::ChooseType,
                set.iter()
                    .map(|c| Choice::Subtype(Subtype::basic(c)))
                    .collect(),
            ),
        };
        if options.is_empty() {
            return Chosen::None;
        }
        let answer = if options.len() == 1 {
            Some(0)
        } else {
            self.settled_mid(decision, options.len())
        };
        let choice = if let Some(k) = answer {
            options[k].clone()
        } else {
            // What the options stand for, where they don't say: a card
            // named is not discarded, and a named choice has its words.
            // Worked out only when the question is really put: there is
            // one for each card in the pool.
            let labels: Vec<String> = match kind {
                ChoiceKind::CardName { .. } | ChoiceKind::CardNameOf(_) => options
                    .iter()
                    .map(|c| match c {
                        Choice::Discard { def, .. } => {
                            ["name ", &self.pool.get(*def).name].concat()
                        }
                        _ => String::new(),
                    })
                    .collect(),
                ChoiceKind::Named(_) => {
                    let names = &self.pool.get(def).choice_names;
                    if names.len() == options.len() {
                        names.iter().map(|n| format!("choose {n}")).collect()
                    } else {
                        Vec::new()
                    }
                }
                _ => Vec::new(),
            };
            // The first option stands until the answer comes.
            let first = options[0].clone();
            self.choose_mid_labeled(p, decision, options, labels);
            first
        };
        match choice {
            Choice::Color(c) => Chosen::Color(c),
            Choice::Subtype(s) => Chosen::Subtype(s),
            Choice::Mode(i) => Chosen::Option(u8::try_from(i).unwrap_or(0)),
            Choice::Discard { def, .. } => Chosen::card(def),
            _ => Chosen::None,
        }
    }

    /// "Look at an opponent's hand": seen by `p` only (CR 701.20a reveals
    /// to every player; looking doesn't).
    fn look_at_opponents_hand(&mut self, p: PlayerId) {
        let opp = self.next_player(p);
        if opp != p {
            let bit = 1 << p.index().min(7);
            for i in 0..self.player(opp).hand.len() {
                let id = self.player(opp).hand[i];
                self.objects[id].revealed |= bit;
            }
        }
    }

    /// A card in a graveyard or face up in exile that a copy effect can
    /// copy (CR 707.2: its copiable values are the printed ones; a
    /// face-down card has none, CR 406.3, so nothing is copied).
    pub(super) fn copiable_card(&self, t: Target) -> Option<ObjId> {
        let Target::Object(id) = t else {
            return None;
        };
        self.objects
            .get(id)
            .is_some_and(|o| {
                matches!(o.zone, Zone::Graveyard | Zone::Exile) && !o.exiled_face_down()
                    // "becomes a copy of that spell" (The Myriad Pools): a
                    // spell's copiable values are its card's (CR 707.2).
                    || (o.zone == Zone::Stack && o.kind == ObjKind::Card)
                    // "If a creature card is revealed this way, you may
                    // have creatures you control ... become copies of that
                    // card" (Deceiver of Form, Vesuvan Drifter): the revealed
                    // top card of a library, the only library card an effect
                    // names (CR 707.2).
                    || o.zone == Zone::Library
            })
            .then_some(id)
    }

    /// The face of its card `obj` would enter as: a back face cast
    /// transformed (Lazotep Convert cast from a defeated Siege) or played
    /// (Glasspool Shore) has only its own abilities (CR 712.8).
    pub(super) fn entering_face(&self, obj: ObjId) -> crate::card::CardRef {
        let o = &self.objects[obj];
        if self.pool.get(o.card).faces.contains(&o.def) {
            o.def
        } else {
            o.card
        }
    }

    /// CR 707.?: "you may have ~ enter as a copy of ...". The controller
    /// chooses among the matching permanents, or the matching cards in
    /// graveyards (Echoing Deeps), or nothing, as the permanent enters
    /// (CR 614.1c, 614.12); the copy effect is set on the object so that
    /// it enters with the copied values (and the copied card's "enters"
    /// effects). If it copied something, whether it enters tapped for it.
    pub(super) fn choose_copy_on_entering(
        &mut self,
        obj: ObjId,
        controller: PlayerId,
    ) -> Option<bool> {
        // Most permanents have no such ability.
        let card = self.entering_face(obj);
        self.pool.get(card).enters_as_copy()?;
        // Grafdigger's Cage: it stays where it is, as itself. "... and has no
        // abilities" (Xu-Ifit): nor the one that copies.
        if self.enter_banned(obj) || self.entering_without_abilities(obj) {
            return None;
        }
        // A Clone cloaked or manifested is a 2/2 with no such ability (CR
        // 708.2a, 708.3).
        // Nor does what returns as an Aura (Bronzehide Lion) copy anything.
        let shown = self.objects[obj].def;
        if self.pool.is_face_down(shown) || self.pool.is_aura_return(shown) {
            return None;
        }
        // CR 707.5, 616.1f: what it copies may itself have such an ability
        // (a Clone that copied nothing), which then applies in turn. Nothing
        // is copied twice: it would change nothing, and never end.
        let mut copied: SmallVec<[ObjId; 2]> = SmallVec::new();
        let mut tapped = None;
        let mut card = card;
        while let Some((of, way)) = self.copy_one_entering(obj, controller, card, &copied) {
            copied.push(of);
            tapped = Some(tapped.unwrap_or(false) || way.tapped);
            card = self.objects[obj].def;
        }
        tapped
    }

    /// CR 616.1f, 707.5: another effect has just made `obj`, entering under
    /// `controller`, a copy of `of` (Mystic Reflection, Infinite
    /// Reflection). If that is a Clone that copied nothing, its own ability
    /// now applies to the event `enter`, as in `choose_copy_on_entering`.
    pub(super) fn copy_as_what_it_became(
        &mut self,
        obj: ObjId,
        controller: PlayerId,
        of: ObjId,
        enter: &mut crate::engine::replace::Enter,
    ) {
        let mut card = self.objects[obj].def;
        if self.pool.get(card).enters_as_copy().is_none() || self.entering_without_abilities(obj) {
            return;
        }
        // CR 616.1b: under whose control is settled already.
        self.enter_notes
            .push((obj, crate::state::EnterNote::Under(controller)));
        let mut copied: SmallVec<[ObjId; 2]> = smallvec::smallvec![of];
        while let Some((next, way)) = self.copy_one_entering(obj, controller, card, &copied) {
            copied.push(next);
            enter.tapped |= way.tapped;
            card = self.objects[obj].def;
        }
        self.enter_notes
            .retain(|(o, n)| *o != obj || !matches!(n, crate::state::EnterNote::Under(_)));
        // Those of the copy effects before were dropped.
        for (_, k, n) in self.except_counters.iter().filter(|c| c.0 == obj) {
            *enter = enter.add_counters(*k, *n);
        }
    }

    /// One "enter as a copy" ability of `card`, as which `obj` would enter:
    /// the permanent chosen, not one of those `copied` already, and how it
    /// was copied.
    #[allow(clippy::too_many_lines)] // the choice, then what it carries
    fn copy_one_entering(
        &mut self,
        obj: ObjId,
        controller: PlayerId,
        card: crate::card::CardRef,
        copied: &[ObjId],
    ) -> Option<(ObjId, crate::card::EntersCopy)> {
        let (filter, way) = self
            .pool
            .get(card)
            .enters_as_copy()
            .map(|(f, w)| (f.clone(), w))?;
        // CR 616.1b: under whose control it enters is settled first
        // (Gather Specimens: "you choose which creature it copies").
        let settled = self.enter_notes.iter().find_map(|(o, n)| match n {
            crate::state::EnterNote::Under(p) if *o == obj => Some(*p),
            _ => None,
        });
        let controller = if let Some(p) = settled {
            p
        } else if self.is_in(obj, Zone::Battlefield) {
            // Turned face up there, not entering (`turn_up_copying`).
            controller
        } else {
            // What it copies may not be a creature: noted for the event.
            let under = self.enters_under(obj, controller);
            if under != controller {
                self.enter_notes
                    .push((obj, crate::state::EnterNote::Under(under)));
            }
            under
        };
        // A land that would enter as a basic land type has no rules text
        // to copy with (CR 305.7, 614.12): Vesuva under Blood Moon enters
        // untapped, as a Mountain.
        if self.pool.get(card).is_land()
            && self.type_static_sources > 0
            && crate::layers::entering_loses_rules_text(self, obj, controller)
        {
            return None;
        }
        // "Raid — If you attacked this turn, you may have ..." (Protean
        // Raider).
        if let Some(c) = way.cond
            && !self.condition_now(self.pool.condition(c), controller, obj)
        {
            return None;
        }
        // "any creature on the battlefield with mana value less than or
        // equal to the amount of mana spent to cast this creature"
        // (Mockingbird): the count as it enters.
        let mut filter = filter;
        if let Some(b) = filter.status.bound {
            let v = self.eval_num_of(b.n, obj, controller);
            GameState::fill_bound(&mut filter, v);
        }
        let pool: Vec<ObjId> = if way.graveyard {
            self.players_in_game()
                .flat_map(|p| self.player(p).graveyard.iter().copied())
                .collect()
        } else {
            self.battlefield.clone()
        };
        let candidates: Vec<ObjId> = pool
            .into_iter()
            .filter(|id| {
                *id != obj && !copied.contains(id) && {
                    let t = &self.objects[*id];
                    self.characteristics(*id).is_some_and(|c| {
                        filter.matches(*id, t.controller, &c, Some(obj), Some(controller))
                    }) && self.status_ok(&filter, *id)
                }
            })
            // Not what is entering at the same time (Show and Tell).
            .filter(|id| !self.entered_together(*id))
            .collect();
        if candidates.is_empty() {
            return None;
        }
        let mut options: Vec<Choice> = candidates
            .iter()
            .map(|id| Choice::CopyOf {
                obj: *id,
                def: self.objects[*id].def,
            })
            .collect();
        options.push(Choice::NoCopy);
        let k = self.choose_mid(controller, DecisionKind::ChooseCopy, options);
        let of = candidates.get(k).copied()?;
        let (def, except, sized) = {
            let t = &self.objects[of];
            (self.pool.unchanged_text(t.def), t.except, t.sized)
        };
        let def = self.undesignated_def(def, Some(obj));
        self.drop_copy_extras(obj);
        // "If you do, it enters with additional counters on it equal to
        // the same number and kinds of counters the copied permanent has
        // on it." (Dominion Saboteur): taken up by
        // `put_onto_battlefield_with`.
        if way.counters {
            let counters: SmallVec<[(CounterKind, u32); 2]> = self.objects[of]
                .counters
                .iter()
                .filter(|(_, n)| *n > 0)
                .map(|(k, n)| (*k, *n))
                .collect();
            for (k, n) in counters {
                self.except_counters.push((obj, k, n));
            }
        }
        // The copying card's own exceptions (Phantasmal Image) come on top
        // of those of what it copies (CR 707.3).
        // A prototyped permanent's are its prototype face's (CR 718.3b:
        // "its power and toughness are equal to this creature's power and
        // toughness", Hulking Metamorph).
        let own = self.objects[obj].def;
        let exceptions = if own != card && self.pool.get(own).copy_except.is_some() {
            Some(own)
        } else {
            Some(card).filter(|c| self.pool.get(*c).copy_except.is_some())
        };
        let except = self.except_over(exceptions, except);
        // "... until end of turn" (Cursed Mirror): what it goes back to,
        // taken up once it is on the battlefield (`move_object_now`).
        if let Some(k) = way.counter_if_yours
            && self.objects[of].controller == controller
        {
            self.except_counters.push((obj, k, 1));
        }
        // A lasting copy effect after it outlasts it; of two that end, it
        // goes back to what it was before the first.
        if !way.until_eot {
            self.copy_eot_pending.retain(|p| p.0 != obj);
        } else if !self.copy_eot_pending.iter().any(|p| p.0 == obj) {
            let o = &self.objects[obj];
            self.copy_eot_pending.push((obj, o.def, o.except, o.sized));
        }
        self.mark_copy(obj);
        let s = &mut self.objects[obj];
        s.def = def;
        s.except = except;
        s.sized = sized;
        self.mark_back_copy(obj);
        // CR 730.2a: a merged permanent's abilities from under its top
        // card are copiable values (taken onto the battlefield with it).
        if !self.merged.is_empty() {
            self.inherit_merged(of, obj);
        }
        self.bump();
        self.emit(Event::BecameCopy { obj, of: def });
        // "When you do, exile that card." (Superior Spider-Man): the
        // card's reflexive ability, about the card copied (CR 603.12).
        if way.exile_copied {
            let d = self.pool.get(card);
            let reflexive = d
                .abilities
                .iter()
                .zip(d.ability_ids.iter())
                .find_map(|(a, id)| {
                    matches!(a, crate::card::AbilityDef::Triggered(t)
                    if t.trigger == crate::card::TriggerSpec::Reflexive)
                    .then_some(*id)
                });
            if let Some(ability) = reflexive {
                let timestamp = self.tick();
                self.pending_triggers.push(crate::state::PendingTrigger {
                    trigger_other: None,
                    controller,
                    ability: StackAbility {
                        ability,
                        source: obj,
                        def: card,
                        trigger_obj: Some(of),
                        trigger_player: None,
                        trigger_amount: 0,
                    },
                    timestamp,
                });
            }
        }
        Some((of, way))
    }

    /// "As this creature enters or is turned face up, you may choose
    /// another creature ..." (`EntersCopy::face_up`): the permanent `id`,
    /// turning face up as `card`, becomes a copy of the creature chosen. A
    /// creature it copies may have the same ability, which applies in turn
    /// (the card's rulings); one that only enters as a copy doesn't.
    #[cold]
    #[inline(never)]
    pub(super) fn turn_up_copying(&mut self, id: ObjId, card: crate::card::CardRef) {
        let mut copied: SmallVec<[ObjId; 2]> = SmallVec::new();
        let mut card = card;
        while self
            .pool
            .get(card)
            .enters_as_copy()
            .is_some_and(|(_, w)| w.face_up)
        {
            let you = self.objects[id].controller;
            let Some((of, _)) = self.copy_one_entering(id, you, card, &copied) else {
                break;
            };
            copied.push(of);
            card = self.objects[id].def;
            self.cbump();
        }
        if !copied.is_empty() {
            self.objects[id].chosen = crate::state::Chosen::None;
            self.renew_abilities(id);
        }
    }

    /// CR 707.9e, 707.9g: another copy effect applies to `obj` as it
    /// enters: what the exceptions of the ones before it add besides
    /// characteristics doesn't happen, and their linked "When you do"
    /// abilities don't trigger. The counters it would have entered with.
    pub(super) fn drop_copy_extras(&mut self, obj: ObjId) -> SmallVec<[(CounterKind, u32); 2]> {
        let mut dropped = SmallVec::new();
        self.except_counters.retain(|(o, k, n)| {
            if *o == obj {
                dropped.push((*k, *n));
            }
            *o != obj
        });
        if !self.pending_triggers.is_empty() {
            let pool = &self.pool;
            self.pending_triggers.retain(|t| {
                t.ability.source != obj
                    || !matches!(pool.ability(t.ability.ability),
                        crate::card::AbilityDef::Triggered(a)
                            if a.trigger == crate::card::TriggerSpec::Reflexive)
            });
        }
        dropped
    }

    /// `choose_copy_on_entering` for a permanent spell resolving. (Tapped
    /// only as a copy of a land with "enter tapped as a copy", a Clone of
    /// an animated Vesuva.)
    fn choose_copy_on_resolving(&mut self, spell: ObjId) {
        let controller = self.objects[spell].controller;
        if self.choose_copy_on_entering(spell, controller) == Some(true) {
            self.enter_notes
                .push((spell, crate::state::EnterNote::Tapped));
        }
    }

    /// The still-legal targets of a divided effect's group with what each
    /// was assigned (CR 601.2d).
    pub(super) fn divided(ctx: &EffectCtx, to: Recipient) -> SmallVec<[(Target, u32); 4]> {
        let first = match to {
            Recipient::Targets(a, _) => usize::from(a),
            Recipient::Target(i) => i,
            _ => return SmallVec::new(),
        };
        let count = ctx.targets.len().saturating_sub(first);
        (0..count)
            .filter(|k| ctx.legal.get(first + k).copied().unwrap_or(false))
            .filter_map(|k| {
                let n = ctx.division.get(k).copied().unwrap_or(0);
                ctx.targets.get(first + k).map(|t| (*t, n))
            })
            .filter(|(_, n)| *n > 0)
            .collect()
    }

    /// The creatures blocking the triggering object, or else the source
    /// ("each creature blocking it", CR 509.1h).
    fn blocking_it(&self, ctx: &EffectCtx) -> SmallVec<[ObjId; 4]> {
        let attacker = ctx
            .trigger_obj
            .and_then(|o| self.current_object(o))
            .or_else(|| self.source_now(ctx));
        // "Sacrifice it. If you do, it deals 4 damage to each creature
        // blocking it." (Ib Halfheart, Goblin Tactician): the blockers of
        // the attacker as it last existed (CR 608.2h).
        let left = || {
            let c = self.combat.as_ref()?;
            let t = ctx.trigger_obj?;
            c.left_attackers.iter().rev().find(|a| a.id == t)
        };
        let Some(a) = attacker
            .and_then(|a| self.combat.as_ref()?.attacker(a))
            .or_else(left)
        else {
            return SmallVec::new();
        };
        a.blockers
            .iter()
            .copied()
            .filter(|b| {
                self.objects
                    .get(*b)
                    .is_some_and(|o| o.zone == Zone::Battlefield)
            })
            .collect()
    }

    /// Remember the objects a group recipient denoted, for "them" and
    /// "those creatures" later in the resolution (`Recipient::ThoseObjects`).
    fn note_group(&mut self, out: &[Target]) {
        if let Some(log) = &mut self.this_way {
            log.group.clear();
            log.group.extend(out.iter().filter_map(|t| match t {
                Target::Object(id) => Some(*id),
                Target::Player(_) => None,
            }));
        }
    }

    /// Puts players in turn order from the active player (CR 101.4).
    pub(super) fn sort_in_turn_order(&self, players: &mut [Target]) {
        let (first, n) = (self.active_player.index(), self.num_players());
        players.sort_by_key(|t| match t {
            Target::Player(p) => (p.index() + n - first) % n,
            Target::Object(_) => n,
        });
    }

    /// `Recipient::TriggeringCard`: the card the triggering object became,
    /// where it went.
    fn triggering_card(&self, ctx: &EffectCtx) -> Option<ObjId> {
        let o = ctx.trigger_obj?;
        // "Whenever a Desert card is put into your graveyard from your hand
        // or library": the event names the card where it went.
        let there = self
            .objects
            .get(o)
            .is_some_and(|x| x.zone == Zone::Graveyard);
        let id = if there {
            o
        } else {
            // Gone from the graveyard since, that card is a new object the
            // ability can't find (CR 400.7).
            let l = self.lki.get(&o)?;
            (l.object.zone != Zone::Graveyard)
                .then_some(l.moved_to)
                .flatten()?
        };
        Some(self.madness_uncast(id).unwrap_or(id)).filter(|id| self.objects.contains_key(*id))
    }

    /// Who or what a `Recipient` denotes while `ctx`'s effects resolve.
    #[allow(clippy::too_many_lines)] // one arm per recipient kind
    pub(super) fn recipients(&mut self, ctx: &EffectCtx, r: Recipient) -> SmallVec<[Target; 2]> {
        let mut out = SmallVec::new();
        match r {
            Recipient::Target(i) => {
                if ctx.legal.get(i).copied().unwrap_or(false)
                    && let Some(t) = ctx.targets.get(i)
                {
                    // "Exile target creature, then return it": the effect
                    // that moved it finds the new object (CR 400.7).
                    match *t {
                        Target::Object(id)
                            if !self.objects.contains_key(id)
                                && ctx.created.is_some()
                                && self.current_object(id) == ctx.created =>
                        {
                            out.push(Target::Object(ctx.created.unwrap_or(id)));
                        }
                        _ => out.push(*t),
                    }
                }
            }
            Recipient::Targets(first, count) => {
                for i in usize::from(first)..usize::from(first) + usize::from(count) {
                    if ctx.legal.get(i).copied().unwrap_or(false)
                        && let Some(t) = ctx.targets.get(i)
                    {
                        // "Return up to three target creature cards ... to
                        // the battlefield. Put a +1/+1 counter on each of
                        // them.": a target this resolution put onto the
                        // battlefield is found there (CR 400.7, 608.2c; it
                        // was legal as the resolution began, so only the
                        // resolution moved it).
                        match *t {
                            Target::Object(id) if !self.objects.contains_key(id) => {
                                if let Some(new) = self.current_object(id)
                                    && self
                                        .objects
                                        .get(new)
                                        .is_some_and(|o| o.zone == Zone::Battlefield)
                                {
                                    out.push(Target::Object(new));
                                } else {
                                    out.push(*t);
                                }
                            }
                            _ => out.push(*t),
                        }
                    }
                }
            }
            // CR 608.2b: "If part of the effect requires information about
            // an illegal target, it fails to determine any such
            // information." One that was legal as the resolution began
            // still has its controller once the resolution has moved it.
            Recipient::ControllerOf(i) | Recipient::OwnerOf(i)
                if ctx.legal.get(i) == Some(&false) => {}
            Recipient::ControllerOf(i) | Recipient::OwnerOf(i) => {
                // "that player or that permanent's controller" (Chain
                // Lightning): a player target is that player.
                if let Some(Target::Player(p)) = ctx.targets.get(i)
                    && matches!(r, Recipient::ControllerOf(_))
                {
                    out.push(Target::Player(*p));
                }
                if let Some(Target::Object(id)) = ctx.targets.get(i) {
                    let owner = matches!(r, Recipient::OwnerOf(_));
                    // A permanent this resolution took control of: its
                    // controller as it was targeted ("Gain control of
                    // target nonland permanent an opponent controls. That
                    // opponent draws three cards.").
                    let was = (!owner)
                        .then_some(self.this_way.as_ref())
                        .flatten()
                        .and_then(|log| log.control_was.iter().find(|(o, _)| o == id))
                        .map(|(_, p)| *p);
                    let p = was
                        .or_else(|| {
                            self.objects
                                .get(*id)
                                .map(|o| if owner { o.owner } else { o.controller })
                        })
                        .or_else(|| {
                            self.lki.get(id).map(|l| {
                                if owner {
                                    l.object.owner
                                } else {
                                    l.object.controller
                                }
                            })
                        })
                        // "Put target ... card from an opponent's graveyard
                        // onto the battlefield under your control, then
                        // that player mills X cards" (Geth, Lord of the
                        // Vault): a card moved from a graveyard leaves no
                        // last known information; its owner is the player.
                        .or_else(|| self.current_object(*id).map(|c| self.objects[c].owner));
                    if let Some(p) = p {
                        out.push(Target::Player(p));
                    }
                }
            }
            Recipient::You => out.push(Target::Player(ctx.controller)),
            Recipient::SourceOwner => {
                let id = ctx.source;
                let p = self
                    .objects
                    .get(id)
                    .map(|o| o.owner)
                    .or_else(|| self.lki.get(&id).map(|l| l.object.owner));
                if let Some(p) = p {
                    out.push(Target::Player(p));
                }
            }
            Recipient::BlockingIt => {
                out.extend(self.blocking_it(ctx).into_iter().map(Target::Object));
            }
            Recipient::Convoked => {
                if let Some((_, cs)) = self.convoked.iter().find(|(s, _)| *s == ctx.source) {
                    out.extend(
                        cs.iter()
                            .filter(|c| {
                                self.objects
                                    .get(**c)
                                    .is_some_and(|o| o.zone == Zone::Battlefield)
                            })
                            .map(|c| Target::Object(*c)),
                    );
                }
            }
            Recipient::EachOpponent => {
                out.extend(
                    self.players_in_turn_order()
                        .filter(|p| *p != ctx.controller)
                        .map(Target::Player),
                );
            }
            Recipient::Source => {
                // CR 400.7: once something else has moved the card out
                // of the graveyard or exile it is a new object, not this
                // one (Murderous Rider returned by Graceful Reprieve
                // before its own trigger resolves).
                out.extend(self.source_now(ctx).map(Target::Object));
            }
            Recipient::TriggeringOther => {
                if ctx.trigger_obj != self.attached_or_was(ctx.source) {
                    return self.recipients(ctx, Recipient::TriggeringObject);
                }
            }
            Recipient::TriggeringObject => {
                // CR 400.7: a card that has since left the graveyard or
                // exile, but not by what this resolution did, is a new
                // object (Narcomoeba exiled in response).
                // One that entered, attacked, was dealt damage and the like
                // and has left the battlefield since is another object too
                // (Lightning Bolt in response to "whenever a creature
                // enters, exile it"; Sword of Kaldra's "Exile it only if
                // it's still on the battlefield").
                if let Some(o) = ctx.trigger_obj
                    && let Some(id) = self.current_object(o)
                    && (id == o
                        || self.moved_this_way(id)
                        || !(ctx.object_left
                            || ctx.cast_left
                            || (ctx.source_left && o == ctx.source)
                            || self.left_graveyard_since(o)
                            || self.lki.get(&o).is_some_and(|l| {
                                matches!(l.object.zone, Zone::Graveyard | Zone::Exile)
                            })))
                {
                    out.push(Target::Object(id));
                }
                // "those cards": the others of its group.
                if let Some((first, rest)) = &self.resolving_group
                    && ctx.trigger_obj == Some(*first)
                {
                    // Each by the same rule: not a card that has left exile
                    // or a graveyard on its own since (CR 400.7).
                    out.extend(
                        rest.iter()
                            .filter_map(|o| {
                                let id = self.current_object(*o)?;
                                (id == *o
                                    || self.moved_this_way(id)
                                    || !self.lki.get(o).is_some_and(|l| {
                                        matches!(l.object.zone, Zone::Graveyard | Zone::Exile)
                                    }))
                                .then_some(id)
                            })
                            .map(Target::Object),
                    );
                }
            }
            Recipient::TriggeringPlayer => {
                if let Some(p) = ctx.trigger_player {
                    out.push(Target::Player(p));
                }
            }
            Recipient::YouAndTriggeringPlayer => {
                out.push(Target::Player(ctx.controller));
                if let Some(p) = ctx.trigger_player {
                    out.push(Target::Player(p));
                }
            }
            Recipient::YouAndTarget(i) => {
                out.push(Target::Player(ctx.controller));
                out.extend(self.recipients(ctx, Recipient::Target(i)));
            }
            Recipient::PlayersSourceAttacked => {
                let src = ctx.source;
                out.extend(
                    self.players_in_turn_order()
                        .filter(|p| self.player_attackers_this_turn.contains(&(src, *p)))
                        .map(Target::Player),
                );
            }
            // Hive Mind: everyone but the caster.
            Recipient::OthersThanTriggeringPlayer => {
                let t = ctx.trigger_player;
                out.extend(
                    self.players_in_turn_order()
                        .filter(|p| Some(*p) != t)
                        .map(Target::Player),
                );
            }
            Recipient::TriggeringCard => {
                out.extend(self.triggering_card(ctx).map(Target::Object));
            }
            // `EffectCtx::trigger_other` holds the damage's source in what a
            // damage replacement does (CR 615.5).
            Recipient::DamageSourceController => {
                let p = ctx.trigger_other.and_then(|o| match self.objects.get(o) {
                    Some(x) if x.zone == Zone::Battlefield || x.zone == Zone::Stack => {
                        Some(x.controller)
                    }
                    x => self
                        .lki
                        .get(&o)
                        .map(|l| l.object.controller)
                        .or(x.map(|x| x.owner)),
                });
                if let Some(p) = p {
                    out.push(Target::Player(p));
                }
            }
            Recipient::TriggeringController => {
                let p = ctx.trigger_obj.and_then(|o| match self.objects.get(o) {
                    Some(x) if x.zone == Zone::Battlefield => Some(x.controller),
                    x => self
                        .lki
                        .get(&o)
                        .map(|l| l.object.controller)
                        .or(x.map(|x| x.controller)),
                });
                if let Some(p) = p {
                    out.push(Target::Player(p));
                }
            }
            // CR 506.2: the active player is the attacking player.
            Recipient::AttackingPlayer => out.push(Target::Player(self.active_player)),
            Recipient::DefendingPlayer | Recipient::DefendingPlayerOnly => {
                // CR 508.5: the player attacked, or the controller of the
                // planeswalker (the protector of the battle) attacked.
                out.push(Target::Player(
                    self.defending_player(ctx.trigger_obj, Some(ctx.source)),
                ));
            }
            Recipient::EachCreature => {
                out.extend(
                    self.battlefield
                        .iter()
                        .copied()
                        .filter(|id| self.is_creature_on_battlefield(*id))
                        .map(Target::Object),
                );
                self.note_group(&out);
            }
            Recipient::EachPlayer => out.extend(self.players_in_turn_order().map(Target::Player)),
            Recipient::Declined | Recipient::DeclinedOpponents => {
                let all = r == Recipient::Declined;
                if let Some(l) = &self.this_way {
                    out.extend(
                        l.declined
                            .iter()
                            .filter(|p| all || **p != ctx.controller)
                            .map(|p| Target::Player(*p)),
                    );
                }
            }
            Recipient::MostControl(f) => {
                let filter = self.pool.filter(f);
                let source = self.source_now(ctx);
                let counts: SmallVec<[(PlayerId, usize); 4]> = self
                    .players_in_turn_order()
                    .map(|q| {
                        let n = self
                            .permanents_of(q)
                            .filter(|id| {
                                self.characteristics(*id).is_some_and(|c| {
                                    filter.matches(*id, q, &c, source, Some(ctx.controller))
                                }) && self.status_ok(filter, *id)
                            })
                            .count();
                        (q, n)
                    })
                    .collect();
                let most = counts.iter().map(|(_, n)| *n).max().unwrap_or(0);
                out.extend(
                    counts
                        .iter()
                        .filter(|(_, n)| *n == most)
                        .map(|(q, _)| Target::Player(*q)),
                );
            }
            Recipient::Accepted | Recipient::AcceptedOpponents => {
                let all = r == Recipient::Accepted;
                if let Some(l) = &self.this_way {
                    out.extend(
                        l.asked
                            .iter()
                            .filter(|p| !l.declined.contains(p) && (all || **p != ctx.controller))
                            .map(|p| Target::Player(*p)),
                    );
                }
            }
            // "Destroy the rest.": what the last choice could have chosen
            // and didn't, still on the battlefield.
            Recipient::Rest => {
                if let Some(l) = &self.this_way {
                    out.extend(
                        l.unchosen
                            .iter()
                            .filter(|id| {
                                self.objects
                                    .get(**id)
                                    .is_some_and(|o| o.zone == Zone::Battlefield)
                            })
                            .map(|id| Target::Object(*id)),
                    );
                }
                self.note_group(&out);
            }
            Recipient::EachCreatureYouControl => {
                out.extend(self.creatures_of(ctx.controller).map(Target::Object));
                self.note_group(&out);
            }
            Recipient::EachPermanentYouControl => {
                out.extend(self.permanents_of(ctx.controller).map(Target::Object));
                self.note_group(&out);
            }
            // "cards exiled this way": still in exile (CR 608.2c).
            Recipient::OpponentsStack => {
                let you = ctx.controller;
                out.extend(
                    self.stack
                        .iter()
                        .filter(|id| {
                            **id != ctx.source
                                && self.objects.get(**id).is_some_and(|o| o.controller != you)
                        })
                        .map(|id| Target::Object(*id)),
                );
            }
            // "Counter all other spells." (Swift Silence).
            Recipient::OtherSpells => {
                out.extend(
                    self.stack
                        .iter()
                        .filter(|id| {
                            **id != ctx.source
                                && self
                                    .objects
                                    .get(**id)
                                    .is_some_and(|o| o.kind != ObjKind::Ability)
                        })
                        .map(|id| Target::Object(*id)),
                );
            }
            Recipient::SourcePermanent => {
                if self
                    .objects
                    .get(ctx.source)
                    .is_some_and(|o| o.zone == Zone::Battlefield)
                {
                    out.push(Target::Object(ctx.source));
                }
            }
            Recipient::SourceInYourGraveyard => {
                out.extend(
                    self.source_now(ctx)
                        .filter(|id| {
                            let o = &self.objects[*id];
                            o.zone == Zone::Graveyard && o.owner == ctx.controller
                        })
                        .map(Target::Object),
                );
            }
            // "counter all abilities" (Summary Dismissal).
            Recipient::StackAbilities => {
                out.extend(
                    self.stack
                        .iter()
                        .filter(|id| {
                            **id != ctx.source
                                && self
                                    .objects
                                    .get(**id)
                                    .is_some_and(|o| o.kind == ObjKind::Ability)
                        })
                        .map(|id| Target::Object(*id)),
                );
            }
            // "If an ability of an artifact, creature, or planeswalker is
            // countered this way, that permanent ...": judged as the effect
            // happens (Tishana's Tidebinder's ruling).
            Recipient::CounteredSources(f) => {
                let sources = self
                    .this_way
                    .as_ref()
                    .map(|log| log.countered_sources.clone())
                    .unwrap_or_default();
                if !sources.is_empty() {
                    let mut all = SmallVec::new();
                    self.group_into(ctx, f, &mut all);
                    out.extend(
                        all.into_iter()
                            .filter(|t| matches!(t, Target::Object(id) if sources.contains(id))),
                    );
                }
            }
            Recipient::ExiledThisWay => {
                if let Some(log) = &self.this_way {
                    out.extend(
                        log.moved
                            .iter()
                            .filter(|m| m.is(crate::card::ThisWay::Exiled))
                            .filter(|m| {
                                self.objects
                                    .get(m.new)
                                    .is_some_and(|o| o.zone == Zone::Exile)
                            })
                            .map(|m| Target::Object(m.new)),
                    );
                }
            }
            Recipient::ExiledThisWayYoursAndLesser => {
                if let Some(log) = &self.this_way {
                    let exiled: Vec<(ObjId, PlayerId)> = log
                        .moved
                        .iter()
                        .filter(|m| m.is(crate::card::ThisWay::Exiled))
                        .filter(|m| {
                            self.objects
                                .get(m.new)
                                .is_some_and(|o| o.zone == Zone::Exile)
                        })
                        .map(|m| (m.new, m.owner))
                        .collect();
                    let mv = |id: ObjId| self.mana_value(&self.objects[id]);
                    if let Some(&(mine, _)) = exiled.iter().find(|(_, o)| *o == ctx.controller) {
                        let bound = mv(mine);
                        out.push(Target::Object(mine));
                        out.extend(
                            exiled
                                .iter()
                                .filter(|(id, _)| *id != mine && mv(*id) < bound)
                                .map(|(id, _)| Target::Object(*id)),
                        );
                    }
                }
            }
            // "Untap them": what the last group denoted (CR 608.2c).
            Recipient::ThoseSpells => {
                if let Some(log) = &self.this_way {
                    out.extend(
                        log.group
                            .iter()
                            .filter(|id| {
                                self.objects
                                    .get(**id)
                                    .is_some_and(|o| o.zone == Zone::Stack)
                            })
                            .map(|id| Target::Object(*id)),
                    );
                }
            }
            Recipient::ThoseObjects => {
                if let Some(log) = &self.this_way {
                    out.extend(
                        log.group
                            .iter()
                            .filter(|id| {
                                self.objects
                                    .get(**id)
                                    .is_some_and(|o| o.zone == Zone::Battlefield)
                            })
                            .map(|id| Target::Object(*id)),
                    );
                }
            }
            Recipient::SameObject => {
                if let Some(id) = ctx.trigger_obj.filter(|id| self.objects.contains_key(*id)) {
                    out.push(Target::Object(id));
                } else if let Some(id) = ctx.trigger_obj.and_then(|o| {
                    // "You may exile it. If you do, return it to the
                    // battlefield": the card this resolution moved it to
                    // (CR 400.7 exceptions), not a card it became otherwise.
                    let log = self.this_way.as_ref()?;
                    log.moved.iter().find(|m| m.old == o).map(|m| m.new)
                }) && self.objects.contains_key(id)
                {
                    out.push(Target::Object(id));
                }
                // "those tokens": the others of its group, each only if it
                // is still the same object, or the one this resolution moved
                // it to ("return those cards to the battlefield and those
                // creatures gain haste", Legion's Initiative).
                if let Some((first, rest)) = &self.resolving_group
                    && ctx.trigger_obj == Some(*first)
                {
                    out.extend(
                        rest.iter()
                            .filter_map(|o| {
                                if self.objects.contains_key(*o) {
                                    return Some(*o);
                                }
                                let log = self.this_way.as_ref()?;
                                let new = log.moved.iter().find(|m| m.old == *o)?.new;
                                self.objects.contains_key(new).then_some(new)
                            })
                            .map(Target::Object),
                    );
                }
            }
            Recipient::CreatedObject => {
                if let Some(id) = ctx.created.filter(|id| self.objects.contains_key(*id)) {
                    // "that token", with several created at once by a
                    // replacement (a doubler, Chatterfang's Squirrels):
                    // each of them.
                    if ctx.created_tokens.len() > 1 && ctx.created_tokens.contains(&id) {
                        out.extend(
                            ctx.created_tokens
                                .iter()
                                .filter(|t| self.objects.contains_key(**t))
                                .map(|t| Target::Object(*t)),
                        );
                    } else {
                        out.push(Target::Object(id));
                    }
                } else if ctx.created.is_none()
                    && let Some(log) = &self.this_way
                    && log.paid > 0
                    && let Some(m) = log.moved[..log.paid].iter().rev().find(|m| {
                        self.objects
                            .get(m.new)
                            .is_some_and(|o| o.zone == Zone::Exile)
                    })
                {
                    // "Exile an artifact or creature card from your
                    // graveyard: Create a token that's a copy of the
                    // exiled card" (Tawnos, Solemn Survivor): with nothing
                    // moved by the resolution yet, the card its cost
                    // exiled.
                    out.push(Target::Object(m.new));
                }
            }
            Recipient::TappedThisWay => {
                if let Some(log) = &self.this_way {
                    out.extend(
                        log.moved
                            .iter()
                            .filter(|m| m.is(crate::card::ThisWay::Tapped))
                            .filter(|m| {
                                self.objects
                                    .get(m.new)
                                    .is_some_and(|o| o.zone == Zone::Battlefield)
                            })
                            .map(|m| Target::Object(m.new)),
                    );
                }
            }
            Recipient::PutOntoBattlefieldThisWay => {
                if let Some(log) = &self.this_way {
                    out.extend(
                        log.moved
                            .iter()
                            .filter(|m| m.is(crate::card::ThisWay::PutOntoBattlefield))
                            .filter(|m| {
                                self.objects
                                    .get(m.new)
                                    .is_some_and(|o| o.zone == Zone::Battlefield)
                            })
                            .map(|m| Target::Object(m.new)),
                    );
                }
            }
            // "put them into your graveyard": the cards the resolution
            // that made this delayed ability exiled, still exiled.
            Recipient::ThoseStillExiled => {
                if let Some(group) = (ctx.trigger_amount as usize)
                    .checked_sub(1)
                    .and_then(|i| self.remembered_exiles.get(i))
                {
                    for id in group {
                        if self.objects.get(*id).is_some_and(|o| o.zone == Zone::Exile) {
                            out.push(Target::Object(*id));
                        }
                    }
                }
            }
            Recipient::CreatedTokens => {
                for id in &ctx.created_tokens {
                    if self
                        .objects
                        .get(*id)
                        .is_some_and(|o| o.zone == Zone::Battlefield)
                    {
                        out.push(Target::Object(*id));
                    }
                }
            }
            // "Return Trusty Boomerang to its owner's hand": the granting
            // Aura or Equipment, while it is still that object (CR
            // 400.7); one that left is found as it last existed only by
            // effects that use last-known information (`DamageFrom`).
            Recipient::Granter => {
                if let Some(g) = self.this_way.as_ref().and_then(|l| l.granter)
                    && self.objects.contains_key(g)
                {
                    out.push(Target::Object(g));
                }
            }
            // "Hold for Ransom's controller": the granter's controller, as
            // it last existed once it has left (CR 608.2h).
            // Soul Ransom: the source's controller, not the activator.
            Recipient::SourceController => {
                let id = ctx.source;
                let p = match self.objects.get(id) {
                    Some(o) if o.zone == Zone::Battlefield => Some(o.controller),
                    _ => self.lki.get(&id).map(|l| l.object.controller),
                };
                if let Some(p) = p {
                    out.push(Target::Player(p));
                }
            }
            Recipient::GranterController => {
                if let Some(g) = self.this_way.as_ref().and_then(|l| l.granter) {
                    let p = match self.objects.get(g) {
                        Some(o) if o.zone == Zone::Battlefield => Some(o.controller),
                        _ => self.lki.get(&g).map(|l| l.object.controller),
                    };
                    if let Some(p) = p {
                        out.push(Target::Player(p));
                    }
                }
            }
            Recipient::Attached => {
                // "Sacrifice this Equipment: Equipped creature can't be
                // blocked this turn": a source that has left uses what it
                // was attached to as it last existed (CR 608.2h).
                let attached = match self.objects.get(ctx.source) {
                    Some(o) if o.zone == Zone::Battlefield => o.attached_to,
                    _ => self.lki.get(&ctx.source).and_then(|l| l.object.attached_to),
                };
                if let Some(t) = attached.filter(|t| self.objects.contains_key(*t)) {
                    out.push(Target::Object(t));
                } else if let Some(p) = self.attached_player_of(ctx.source) {
                    // "enchanted player" (CR 303.4).
                    out.push(Target::Player(p));
                }
            }
            // "the chosen creature" (Dauntless Bodyguard): what the source
            // chose as it entered, still that permanent.
            Recipient::ChosenLinked => {
                if let Some(&(_, id)) = self
                    .chosen_links
                    .iter()
                    .rev()
                    .find(|(s, _)| *s == ctx.source)
                    && self
                        .objects
                        .get(id)
                        .is_some_and(|o| o.zone == Zone::Battlefield)
                {
                    out.push(Target::Object(id));
                }
            }
            // "the chosen player": the source's choice, as it last existed.
            // "Choose a player. That player adds ..." (Spectral
            // Searchlight): the player chosen as this resolves, else the
            // source's.
            Recipient::ChosenPlayer if ctx.chosen.player().is_some() => {
                if let Some(p) = ctx.chosen.player() {
                    out.push(Target::Player(p));
                }
            }
            Recipient::ChosenPlayer => {
                let chosen = match self.objects.get(ctx.source) {
                    Some(o) => o.chosen,
                    None => self
                        .lki
                        .get(&ctx.source)
                        .map(|l| l.object.chosen)
                        .unwrap_or_default(),
                };
                if let Some(p) = chosen.player() {
                    out.push(Target::Player(p));
                }
            }
            // "destroy that creature" (Artificer's Hex): what the
            // enchanted Equipment is attached to now.
            Recipient::AttachedHost => {
                if let Some(h) = self
                    .objects
                    .get(ctx.source)
                    .and_then(|o| o.attached_to)
                    .and_then(|h| self.objects.get(h)?.attached_to)
                    .filter(|t| {
                        self.objects
                            .get(*t)
                            .is_some_and(|o| o.zone == Zone::Battlefield)
                    })
                {
                    out.push(Target::Object(h));
                }
            }
            // "that creature" (Unforge): what the target is attached to,
            // or was as it last existed once it has left (CR 608.2h).
            Recipient::TargetPartner(n) => {
                if let Some(Target::Object(t)) = ctx.targets.get(n).copied()
                    && let Some(p) = self.partner(t)
                {
                    out.push(Target::Object(p));
                }
            }
            Recipient::TargetHost(n) => {
                if let Some(Target::Object(t)) = ctx.targets.get(n).copied() {
                    let host = match self.objects.get(t) {
                        Some(o) if o.zone == Zone::Battlefield => o.attached_to,
                        _ => self.lki.get(&t).and_then(|l| l.object.attached_to),
                    };
                    if let Some(h) = host.filter(|h| {
                        self.objects
                            .get(*h)
                            .is_some_and(|o| o.zone == Zone::Battlefield)
                    }) {
                        out.push(Target::Object(h));
                    }
                }
            }
            // "enchanted creature deals 1 damage to its owner" (Enslave):
            // as it last existed if it has left.
            Recipient::AttachedOwner => {
                let attached = match self.objects.get(ctx.source) {
                    Some(o) if o.zone == Zone::Battlefield => o.attached_to,
                    _ => self.lki.get(&ctx.source).and_then(|l| l.object.attached_to),
                };
                let p = attached.and_then(|t| match self.objects.get(t) {
                    Some(o) if o.zone == Zone::Battlefield => Some(o.owner),
                    _ => self.lki.get(&t).map(|l| l.object.owner),
                });
                if let Some(p) = p {
                    out.push(Target::Player(p));
                }
            }
            Recipient::AttachedController => {
                if let Some(p) = self.attached_player_of(ctx.source) {
                    out.push(Target::Player(p));
                    return out;
                }
                let attached = match self.objects.get(ctx.source) {
                    Some(o) if o.zone == Zone::Battlefield => o.attached_to,
                    _ => self.lki.get(&ctx.source).and_then(|l| l.object.attached_to),
                };
                let p = attached.and_then(|t| match self.objects.get(t) {
                    Some(o) if o.zone == Zone::Battlefield => Some(o.controller),
                    _ => self.lki.get(&t).map(|l| l.object.controller),
                });
                if let Some(p) = p {
                    out.push(Target::Player(p));
                }
            }
            Recipient::Group(f) => {
                self.group_into(ctx, f, &mut out);
                self.note_group(&out);
            }
            // "for each of them": one that has left is copied as it last
            // existed (CR 608.2h, 707.2).
            Recipient::Batch => {
                if let Some(log) = &self.this_way {
                    out.extend(log.batch.iter().copied().map(Target::Object));
                }
            }
            // CR 603.2c: the batch's objects as it triggered, those still
            // where they were put (a zone change makes a new object, CR
            // 400.7).
            Recipient::BatchKept => {
                if let Some(log) = &self.this_way {
                    out.extend(
                        log.batch
                            .iter()
                            .filter_map(|o| {
                                if self.objects.contains_key(*o) {
                                    return Some(*o);
                                }
                                // A discarded card (`TriggerSpec::DiscardsBatch`,
                                // kept from the hand): the card its discard
                                // put into the graveyard, if still there.
                                let l = self.lki.get(o)?;
                                if l.object.zone != Zone::Hand {
                                    return None;
                                }
                                l.moved_to.filter(|n| {
                                    self.objects
                                        .get(*n)
                                        .is_some_and(|m| m.zone == Zone::Graveyard)
                                })
                            })
                            .map(Target::Object),
                    );
                }
            }
            // "a copy of one of them", "suspect one of the other
            // creatures": one of the batch still on the battlefield, the
            // controller's choice (the first, the triggering object, as
            // unasked); without a kept batch, the triggering object.
            Recipient::BatchOne { .. } => {
                let mut batch: Vec<ObjId> = self
                    .recipients(ctx, Recipient::BatchKept)
                    .into_iter()
                    .filter_map(|t| match t {
                        Target::Object(id)
                            if self
                                .objects
                                .get(id)
                                .is_some_and(|o| o.zone == Zone::Battlefield) =>
                        {
                            Some(id)
                        }
                        _ => None,
                    })
                    .collect();
                if batch.is_empty() {
                    out.extend(ctx.trigger_obj.map(Target::Object));
                } else {
                    if let Some(first) = ctx.trigger_obj
                        && let Some(i) = batch.iter().position(|id| *id == first)
                    {
                        batch.swap(0, i);
                        batch[1..].sort_by_key(|id| self.objects[*id].timestamp);
                    }
                    let k = if batch.len() == 1 {
                        0
                    } else {
                        let options: Vec<Choice> = batch
                            .iter()
                            .map(|id| Choice::Target(Target::Object(*id)))
                            .collect();
                        self.choose_mid(ctx.controller, DecisionKind::ChooseCard, options)
                    };
                    out.push(Target::Object(batch[k.min(batch.len() - 1)]));
                }
            }
            Recipient::YouAndGroup(f) => {
                out.push(Target::Player(ctx.controller));
                self.group_into(ctx, f, &mut out);
            }
            // "Put a stun counter on each of those creatures you don't
            // control" (Lost in the Maze): the legal targets from `first`
            // on that are among the group's objects.
            Recipient::TargetsWhere(first, f) => {
                let mut group = SmallVec::new();
                self.group_into(ctx, f, &mut group);
                let targets = self.recipients(ctx, Recipient::Targets(first, u8::MAX));
                out.extend(targets.into_iter().filter(|t| group.contains(t)));
            }
            Recipient::GroupExceptTarget(t, f) => {
                self.group_into(ctx, f, &mut out);
                if let Some(Target::Object(id)) = ctx.targets.get(usize::from(t)) {
                    let id = *id;
                    out.retain(|o| *o != Target::Object(id));
                }
                self.note_group(&out);
            }
            Recipient::ExiledCard => {
                // CR 607.2a: what the source's linked ability exiled, while
                // it's still in exile.
                let objects = &self.objects;
                self.linked_exiles
                    .retain(|l| objects.get(l.card).is_some_and(|o| o.zone == Zone::Exile));
                out.extend(
                    self.exiled_with_or_before(ctx.source, ctx.lent)
                        .into_iter()
                        .map(Target::Object),
                );
            }
            Recipient::ExiledCardOwner => {
                for l in &self.linked_exiles {
                    if !l.is_of(ctx.source, ctx.lent) {
                        continue;
                    }
                    if let Some(o) = self.objects.get(l.card)
                        && o.zone == Zone::Exile
                        && !out.contains(&Target::Player(o.owner))
                    {
                        out.push(Target::Player(o.owner));
                    }
                }
            }
            Recipient::ExiledWith(f) => {
                // CR 607.2a: what the source's abilities exiled, still in
                // exile, matching the filter as cards there.
                let objects = &self.objects;
                self.linked_exiles
                    .retain(|l| objects.get(l.card).is_some_and(|o| o.zone == Zone::Exile));
                let filter = self.pool.filter(f);
                let you = ctx.controller;
                // "Return each other card exiled with this land": other
                // than the one the resolution chose from them.
                let other = filter.relation == crate::card::Relation::Other;
                let chosen: &[(PlayerId, ObjId)] = if other {
                    self.this_way.as_ref().map_or(&[], |l| &l.chosen)
                } else {
                    &[]
                };
                // "exile up to one other target creature until this
                // Vehicle leaves the battlefield. If a creature is put into
                // exile this way, return each other card exiled with this
                // Vehicle ..." (Mysterious Limousine): with nothing chosen,
                // other than the cards this resolution exiled.
                let exiled_now: SmallVec<[ObjId; 2]> = if other && chosen.is_empty() {
                    self.this_way.as_ref().map_or_else(SmallVec::new, |l| {
                        l.moved[l.paid.min(l.moved.len())..]
                            .iter()
                            .filter(|m| m.to == Zone::Exile)
                            .map(|m| m.new)
                            .collect()
                    })
                } else {
                    SmallVec::new()
                };
                let any;
                let filter = if other {
                    any = crate::card::ObjFilter {
                        relation: crate::card::Relation::Any,
                        ..filter.clone()
                    };
                    &any
                } else {
                    filter
                };
                // "a spell with mana value X from among cards exiled with
                // Kaho" (CR 107.3): the mana value isn't a characteristic
                // `matches` sees; X is the ability's.
                let filled;
                let filter = if filter.status.mana_value_x {
                    let mut g = filter.clone();
                    g.status.mana_value_x = false;
                    g.mana_value = g.mana_value.map(|(cmp, n)| {
                        (
                            cmp,
                            u8::try_from(ctx.x).unwrap_or(u8::MAX).saturating_add(n),
                        )
                    });
                    filled = g;
                    &filled
                } else {
                    filter
                };
                out.extend(
                    self.exiled_by(ctx.source, ctx.lent)
                        .filter(|id| {
                            let o = &self.objects[*id];
                            let c = self.zone_characteristics(*id, o);
                            !chosen.iter().any(|(_, ch)| ch == id)
                                && !exiled_now.contains(id)
                                && (!filter.status.you_own || o.owner == you)
                                && filter.mana_value.is_none_or(|(cmp, n)| {
                                    cmp.holds(self.mana_value(o), u32::from(n))
                                })
                                && filter.matches(*id, o.owner, &c, None, Some(you))
                        })
                        .map(Target::Object),
                );
                self.note_group(&out);
            }
            Recipient::TriggerSpellTarget => {
                if let Some(id) = ctx.trigger_other
                    && self
                        .objects
                        .get(id)
                        .is_some_and(|o| o.zone == Zone::Battlefield)
                {
                    out.push(Target::Object(id));
                }
            }
            Recipient::TriggerSpellCreatures => {
                if let Some(spell) = ctx.trigger_obj.and_then(|s| self.objects.get(s)) {
                    let mut seen: SmallVec<[ObjId; 4]> = SmallVec::new();
                    for t in &spell.targets {
                        if let Target::Object(id) = *t
                            && !seen.contains(&id)
                            && self
                                .objects
                                .get(id)
                                .is_some_and(|o| o.zone == Zone::Battlefield)
                            && self.characteristics(id).is_some_and(|c| c.is_creature())
                        {
                            seen.push(id);
                            out.push(Target::Object(id));
                        }
                    }
                }
            }
            Recipient::DamagedThisWay => {
                if let Some(log) = &self.this_way {
                    // "Tap each creature dealt damage this way." (Aurelia's
                    // Fury): not a planeswalker the damage also hit.
                    out.extend(
                        log.damaged
                            .iter()
                            .filter(|id| {
                                self.objects
                                    .get(**id)
                                    .is_some_and(|o| o.zone == Zone::Battlefield)
                                    && self
                                        .characteristics(**id)
                                        .is_some_and(|c| c.types.contains(CardType::Creature))
                            })
                            .map(|id| Target::Object(*id)),
                    );
                }
            }
            Recipient::DamagedWhere(f) => {
                if let Some(log) = &self.this_way {
                    let filter = Some(self.pool.filter(f));
                    out.extend(
                        log.damaged
                            .iter()
                            .filter(|id| {
                                self.objects
                                    .get(**id)
                                    .is_some_and(|o| o.zone == Zone::Battlefield)
                                    && self.damaged_is(ctx, filter, **id)
                            })
                            .map(|id| Target::Object(*id)),
                    );
                }
            }
            Recipient::CounteredObjsThisWay => {
                if let Some(log) = &self.this_way {
                    out.extend(
                        log.countered_objs
                            .iter()
                            .filter(|id| {
                                self.objects
                                    .get(**id)
                                    .is_some_and(|o| o.zone == Zone::Battlefield)
                            })
                            .map(|id| Target::Object(*id)),
                    );
                }
            }
            Recipient::PlayersDamagedThisWay => {
                if let Some(log) = &self.this_way {
                    out.extend(log.damaged_players.iter().map(|p| Target::Player(*p)));
                }
            }
            Recipient::WithoutMaxSpeed => {
                let players: SmallVec<[PlayerId; 4]> = self
                    .players_in_game()
                    .filter(|q| self.desig.speed(*q) < 4)
                    .collect();
                out.extend(players.into_iter().map(Target::Player));
            }
            Recipient::PlayersWhere { opponents, test } => {
                let players: SmallVec<[PlayerId; 4]> = self
                    .players_in_game()
                    .filter(|q| !opponents || *q != ctx.controller)
                    .collect();
                let source = self.source_now(ctx);
                for q in players {
                    let pass = match test {
                        crate::card::PlayerTest::Controls(f) => {
                            let filter = self.pool.filter(f);
                            self.permanents_of(q).any(|id| {
                                self.characteristics(id).is_some_and(|c| {
                                    filter.matches(id, q, &c, source, Some(ctx.controller))
                                }) && self.status_ok(filter, id)
                            })
                        }
                        crate::card::PlayerTest::PoisonAtLeast(n) => {
                            self.player(q).poison >= u32::from(n)
                        }
                        crate::card::PlayerTest::LifeExactly(n) => {
                            self.player(q).life == i32::from(n)
                        }
                        crate::card::PlayerTest::MostHand => {
                            let mine = self.cards_in_hand(q);
                            self.players_in_game()
                                .all(|p| p == q || self.cards_in_hand(p) < mine)
                        }
                        crate::card::PlayerTest::LowestLife => {
                            let mine = self.player(q).life;
                            self.players_in_game().all(|p| self.player(p).life >= mine)
                        }
                        crate::card::PlayerTest::DidntDiscard(f) => {
                            let filter = self.pool.filter(f);
                            !self.this_way.as_ref().is_some_and(|l| {
                                l.moved.iter().any(|m| {
                                    // Discarded, wherever the card went
                                    // (CR 701.9c: Leyline of the Void, a
                                    // madness card).
                                    m.owner == q
                                        && m.is(crate::card::ThisWay::Discarded)
                                        && self.moved_matches(ctx, m, filter)
                                })
                            })
                        }
                    };
                    if pass {
                        out.push(Target::Player(q));
                    }
                }
            }
            Recipient::OpponentsWithout(f) => {
                let filter = self.pool.filter(f);
                let source = self.source_now(ctx);
                let players: SmallVec<[PlayerId; 4]> = self
                    .players_in_game()
                    .filter(|q| *q != ctx.controller)
                    .collect();
                for q in players {
                    let controls = self.permanents_of(q).any(|id| {
                        self.characteristics(id).is_some_and(|c| {
                            filter.matches(id, q, &c, source, Some(ctx.controller))
                        }) && self.status_ok(filter, id)
                    });
                    if !controls {
                        out.push(Target::Player(q));
                    }
                }
            }
            Recipient::RandomTarget(first, count) => {
                let all = self.recipients(ctx, Recipient::Targets(first, count));
                if !all.is_empty() {
                    let i = rand::Rng::random_range(&mut self.rng, 0..all.len());
                    out.push(all[i]);
                }
            }
            Recipient::RandomOf(f) => {
                let mut all = SmallVec::new();
                self.group_into(ctx, f, &mut all);
                if !all.is_empty() {
                    let i = rand::Rng::random_range(&mut self.rng, 0..all.len());
                    out.push(all[i]);
                }
            }
            // "This creature and up to one other target creature you
            // control" (Ballroom Brawlers): each as it would be alone.
            Recipient::SourceAndTarget(i) => {
                out.extend(self.recipients(ctx, Recipient::Source));
                out.extend(self.recipients(ctx, Recipient::Target(i)));
            }
            // "that creature and each other creature you control that shares
            // a creature type with it" (Holy Frazzle-Cannon).
            Recipient::TriggeringAndGroup(f) => {
                out.extend(self.recipients(ctx, Recipient::TriggeringObject));
                let mut group = SmallVec::new();
                self.group_into(ctx, f, &mut group);
                for t in group {
                    if !out.contains(&t) {
                        out.push(t);
                    }
                }
                self.note_group(&out);
            }
            Recipient::SourceAndGroup(f) => {
                self.group_into(ctx, f, &mut out);
                let source = Target::Object(ctx.source);
                if !out.contains(&source) {
                    out.push(source);
                }
            }
            // "Enchanted creature and other creatures that share a creature
            // type with it" (CR 205.3m).
            Recipient::AttachedAndSharing(f) => {
                // The enchanted creature may have left: its types as it last
                // existed still say which others share one (CR 608.2h).
                let Some(h) = self.attached_or_was(ctx.source) else {
                    return out;
                };
                if self.objects.contains_key(h) {
                    out.push(Target::Object(h));
                }
                let Some(hc) = self.characteristics_or_lki(h) else {
                    return out;
                };
                let mut group = SmallVec::new();
                self.group_into(ctx, f, &mut group);
                out.extend(group.into_iter().filter(|t| {
                    match t {
                        Target::Object(id) => {
                            *id != h
                                && self
                                    .characteristics(*id)
                                    .is_some_and(|c| c.shares_creature_type(&hc))
                        }
                        Target::Player(_) => false,
                    }
                }));
                self.note_group(&out);
            }
            // "Target creature and all other creatures with the same name as
            // that creature": the target, if still legal, and the group
            // judged against it as it is now (CR 608.2b, 608.2h).
            Recipient::TargetAndGroup(i, f) => {
                if !ctx.legal.get(i).copied().unwrap_or(false) {
                    return out;
                }
                let Some(t) = ctx.targets.get(i) else {
                    return out;
                };
                out.push(*t);
                // "target creature card and all other cards with the same
                // name as that card from your graveyard": a card's group is
                // in its graveyard.
                if let Target::Object(id) = *t
                    && let Some(o) = self.objects.get(id)
                    && o.zone == Zone::Graveyard
                {
                    let filter = &*self.chosen_filter(self.pool.filter(f), ctx);
                    let graveyard = &self.player(o.owner).graveyard;
                    out.extend(
                        graveyard
                            .iter()
                            .copied()
                            .filter(|card| *card != id)
                            .filter(|card| {
                                let owner = self.objects[*card].owner;
                                self.characteristics(*card).is_some_and(|ch| {
                                    filter.matches(*card, owner, &ch, None, Some(ctx.controller))
                                })
                            })
                            .map(Target::Object),
                    );
                    return out;
                }
                let mut group = SmallVec::new();
                self.group_into(ctx, f, &mut group);
                out.extend(group.into_iter().filter(|g| g != t));
                // "Untap target creature and each other creature that
                // shares a color with it. Those creatures get +2/+0": the
                // target and the group (CR 608.2c).
                self.note_group(&out);
            }
        }
        out
    }

    /// Attach `obj` to `host` (CR 701.3a). An Aura goes only where its
    /// enchant ability allows, an Equipment only onto a creature, and an
    /// Equipment that is a creature doesn't equip (CR 301.5c); an object
    /// can't be attached to itself. Otherwise, or if it is already attached
    /// to `host`, nothing happens (CR 701.3b, 701.3c).
    /// Whether the Equipment `obj` could be attached to `host` (CR 301.5c,
    /// 701.3b).
    fn equipment_could_attach(&self, obj: ObjId, host: ObjId) -> bool {
        // CR 702.151b: an Equipment with reconfigure attaches, and stops
        // being a creature while attached; not once it has lost the ability
        // (Tamiyo's Compleation's ruling).
        (self.characteristics(obj).is_some_and(|c| !c.is_creature())
            || self.pool.get(self.objects[obj].def).reconfigure
                && !self.printed_abilities_lost(obj))
            && (self.is_legal_attachment(TargetSpec::Creature, host)
                || self.equips_planeswalker(obj, host))
            && self.can_be_equipped(host)
            && self.attach_only_ok(obj, host)
            && !self.protected_attachment(obj, host)
    }

    /// "Equip planeswalker {1}" (Luxior, Giada's Gift): its ruling, "Attach
    /// this permanent to target planeswalker you control as though that
    /// planeswalker were a creature." Whether `host` is a planeswalker and
    /// the Equipment `obj` has such an equip ability (only a host that
    /// isn't a creature asks).
    fn equips_planeswalker(&self, obj: ObjId, host: ObjId) -> bool {
        if !self
            .characteristics(host)
            .is_some_and(|h| h.is_planeswalker())
        {
            return false;
        }
        self.printed_in_force(obj).iter().any(|a| {
            matches!(self.pool.ability(*a), AbilityDef::Activated(ab)
                if ab.is_equip()
                    && matches!(ab.targets.first(), Some(TargetSpec::Filtered(f))
                        if self.pool.filter(*f).types.contains(crate::card::CardType::Planeswalker)))
        })
    }

    /// `Effect::ReattachSameController`.
    #[cold]
    #[inline(never)]
    fn reattach_same_controller(
        &mut self,
        ctx: &mut EffectCtx,
        what: Recipient,
        auras_on: bool,
        any_creature: bool,
        any_permanent: bool,
    ) {
        let Some(first) = self
            .recipients(ctx, what)
            .into_iter()
            .find_map(|t| match t {
                Target::Object(id) => self
                    .objects
                    .get(id)
                    .is_some_and(|o| o.zone == Zone::Battlefield)
                    .then_some(id),
                Target::Player(_) => None,
            })
        else {
            return;
        };
        let is_aura = |s: &Self, id: ObjId| {
            s.characteristics(id)
                .is_some_and(|c| c.has_subtype(crate::card::Subtype::AURA))
        };
        let (host, auras): (ObjId, Vec<ObjId>) = if auras_on {
            let auras = self
                .battlefield
                .iter()
                .copied()
                .filter(|a| self.objects[*a].attached_to == Some(first) && is_aura(self, *a))
                .collect();
            (first, auras)
        } else {
            let Some(host) = self.objects[first].attached_to.filter(|h| {
                self.objects
                    .get(*h)
                    .is_some_and(|o| o.zone == Zone::Battlefield)
            }) else {
                return;
            };
            if !is_aura(self, first) {
                return;
            }
            (host, vec![first])
        };
        if auras.is_empty() {
            return;
        }
        let owner = self.objects[host].controller;
        let cands: Vec<ObjId> = self
            .battlefield
            .iter()
            .copied()
            .filter(|p| {
                *p != host
                    && (any_permanent
                        || if any_creature {
                            self.characteristics(*p).is_some_and(|c| c.is_creature())
                        } else {
                            self.objects[*p].controller == owner
                        })
                    && !auras.contains(p)
                    && auras.iter().all(|a| {
                        let spec = self
                            .pool
                            .get(self.objects[*a].def)
                            .enchant()
                            .unwrap_or(TargetSpec::Creature);
                        self.could_enchant(*a, spec, *p, self.objects[*a].controller)
                    })
            })
            .collect();
        let to = match cands.as_slice() {
            [] => return,
            [one] => *one,
            _ => {
                let options: Vec<Choice> = cands.iter().map(|id| Choice::Sacrifice(*id)).collect();
                let k = self.choose_mid(ctx.controller, DecisionKind::ChooseCard, options);
                cands[k]
            }
        };
        for a in auras {
            self.attach(a, to);
        }
    }

    pub(crate) fn attach(&mut self, obj: ObjId, host: ObjId) {
        if obj == host || self.objects[obj].attached_to == Some(host) {
            return;
        }
        let Some(c) = self.characteristics(obj) else {
            return;
        };
        let legal = if c.has_subtype(crate::card::Subtype::AURA) {
            let def = self.objects[obj].def;
            let spec = self.pool.get(def).enchant().unwrap_or(TargetSpec::Creature);
            self.could_enchant(obj, spec, host, self.objects[obj].controller)
        } else if c.has_subtype(crate::card::Subtype::EQUIPMENT) {
            self.equipment_could_attach(obj, host)
        } else if c.has_subtype(crate::card::Subtype::FORTIFICATION) {
            // CR 301.6: a Fortification attaches only to a land.
            // Not to one with protection from it (CR 702.16d).
            !c.is_creature()
                && self.characteristics(host).is_some_and(|h| h.is_land())
                && !self.protected_attachment(obj, host)
        } else {
            false
        };
        if !legal {
            return;
        }
        // CR 701.3b: moved from another permanent, it becomes unattached
        // from that one ("Whenever this Equipment becomes unattached from
        // a permanent").
        let old = self.objects[obj].attached_to.replace(host);
        // CR 613.7e: it receives a new timestamp as it becomes attached.
        if self.objects[obj].zone == Zone::Battlefield {
            let t = self.tick();
            self.set_effect_timestamp(obj, t);
        }
        self.cbump();
        self.settle_linked_copies();
        if let Some(from) = old {
            self.emit(Event::Unattached { obj, from });
        }
        self.emit(Event::Attached { obj, to: host });
    }

    /// Attach the permanent `obj` to player `p`: an Aura that can enchant
    /// them (CR 303.4, 701.3a), moving from another player. Anything else
    /// stays where it is (CR 701.3b). Whether it became attached.
    pub(crate) fn attach_to_player(&mut self, obj: ObjId, p: PlayerId) -> bool {
        let o = &self.objects[obj];
        let by = o.controller;
        let can = match self.pool.get(o.def).enchant() {
            Some(TargetSpec::Player) => true,
            Some(TargetSpec::Opponent) => p != by,
            _ => false,
        };
        if !can
            || o.attached_player() == Some(p)
            || !self
                .characteristics(obj)
                .is_some_and(|c| c.has_subtype(crate::card::Subtype::AURA))
            || self.player_shielded_from_aura(p, obj, by)
        {
            return false;
        }
        self.objects[obj].targets = SmallVec::from_slice(&[Target::Player(p)]);
        // CR 613.7e.
        let t = self.tick();
        self.set_effect_timestamp(obj, t);
        self.cbump();
        true
    }

    /// What a filter's "attached to" names as `ctx`'s effects resolve: the
    /// source, what it's attached to, or a target still legal.
    /// `ObjFilter::blocked_with` against a particular creature
    /// (`BlockOther::Of`), named by the effect: the source, a target, or
    /// the object a delayed trigger is about, even one that has since
    /// left the battlefield ("It doesn't matter whether the targeted
    /// creature is still on the battlefield", Gaze of the Gorgon).
    fn block_anchor_ok(&self, f: &crate::card::ObjFilter, ctx: &EffectCtx, id: ObjId) -> bool {
        use crate::card::{AttachedTo, BlockOther};
        let Some(bw) = f.blocked_with else {
            return true;
        };
        let BlockOther::Of(a) = bw.other else {
            return true;
        };
        let other = match a {
            AttachedTo::Source => Some(ctx.source),
            AttachedTo::SourceHost => self
                .objects
                .get(ctx.source)
                .and_then(|o| o.attached_to)
                .or_else(|| self.lki.get(&ctx.source)?.object.attached_to),
            AttachedTo::Target(n) => match ctx.targets.get(usize::from(n)) {
                Some(Target::Object(t)) => Some(*t),
                _ => None,
            },
            AttachedTo::TriggeringObject => ctx.trigger_obj.or(Some(ctx.source)),
            AttachedTo::Controller | AttachedTo::Targets => None,
        };
        other.is_some_and(|o| self.blocked_with_ok(bw, id, Some(o)))
    }

    fn attached_host(&self, ctx: &EffectCtx, a: crate::card::AttachedTo) -> Option<ObjId> {
        use crate::card::AttachedTo;
        match a {
            AttachedTo::Source => self.source_now(ctx),
            AttachedTo::SourceHost => self
                .objects
                .get(ctx.source)
                .and_then(|o| o.attached_to)
                .or_else(|| self.lki.get(&ctx.source)?.object.attached_to),
            AttachedTo::Target(n) => {
                let n = usize::from(n);
                match ctx.targets.get(n) {
                    Some(Target::Object(id)) if ctx.legal.get(n).copied().unwrap_or(false) => {
                        Some(*id)
                    }
                    _ => None,
                }
            }
            // "At the beginning of your upkeep, return enchanted creature
            // and all Auras attached to that creature to their owners'
            // hands" (Mark of Eviction): with no triggering object, "that
            // creature" is the one the source is attached to.
            AttachedTo::TriggeringObject if ctx.trigger_obj.is_none() => {
                self.attached_host(ctx, AttachedTo::SourceHost)
            }
            AttachedTo::TriggeringObject => ctx.trigger_obj.filter(|id| {
                self.objects
                    .get(*id)
                    .is_some_and(|o| o.zone == Zone::Battlefield)
            }),
            // A player, not an object, or several objects (`group_into`
            // judges them).
            AttachedTo::Controller | AttachedTo::Targets => None,
        }
    }

    /// What was attached to the permanent a filter's "attached to" names,
    /// if that permanent has left the battlefield (CR 608.2h): the source
    /// or the triggering object as it last was.
    fn attached_was(
        &self,
        ctx: &EffectCtx,
        a: crate::card::AttachedTo,
    ) -> Option<&[crate::state::AttachedWas]> {
        use crate::card::AttachedTo;
        let id = match a {
            AttachedTo::Source => ctx.source,
            AttachedTo::TriggeringObject => ctx.trigger_obj?,
            _ => return None,
        };
        if self.objects.contains_key(id) {
            return None;
        }
        let l = self.lki.get(&id)?;
        (l.object.zone == Zone::Battlefield).then_some(l.attached.as_slice())
    }

    /// Every battlefield object in the pool's `f`th filter, as `ctx`'s
    /// effects resolve.
    #[allow(clippy::too_many_lines)] // one filter step per group quality
    fn group_into(&self, ctx: &EffectCtx, f: u16, out: &mut SmallVec<[Target; 2]>) {
        let filter = &*self.chosen_filter(self.pool.filter(f), ctx);
        // "all Auras attached to it": nothing if what it names is gone.
        // "all Curses attached to you" (Witchbane Orb): a player host.
        let to_you = filter.attached_to == Some(crate::card::AttachedTo::Controller);
        // "unattach all Equipment from them" (Fulgent Distraction): the
        // targets still legal.
        let to_targets = filter.attached_to == Some(crate::card::AttachedTo::Targets);
        let hosts: SmallVec<[ObjId; 2]> = if to_targets {
            ctx.targets
                .iter()
                .enumerate()
                .filter(|(i, _)| ctx.legal.get(*i).copied().unwrap_or(false))
                .filter_map(|(_, t)| match t {
                    Target::Object(id) => Some(*id),
                    Target::Player(_) => None,
                })
                .collect()
        } else {
            SmallVec::new()
        };
        let host = filter
            .attached_to
            .filter(|_| !to_you && !to_targets)
            .map(|a| self.attached_host(ctx, a));
        let was = filter.attached_to.and_then(|a| self.attached_was(ctx, a));
        if host == Some(None) && was.is_none() {
            return;
        }
        let Some(that) = self.that_player_in(filter, ctx) else {
            return;
        };
        let source = self.source_now(ctx);
        // "Target creature you control gets +3/+3 and each other creature
        // you control gets +1/+1": a spell's "other" is other than its
        // targets, and than the tokens it created ("Create X 1/1 white
        // Soldier creature tokens. If X is 5 or more, destroy all other
        // creatures.", Martial Coup).
        let other_than_targets = filter.relation == crate::card::Relation::Other
            && self
                .objects
                .get(ctx.source)
                .is_some_and(|o| o.zone == Zone::Stack);
        // A permanent's "Create a token ... Then exile all other Nightmare
        // tokens you control." (Abyssal Harvester): "other" tokens are
        // other than the ones just created, as well as the source.
        let other_than_created = filter.relation == crate::card::Relation::Other
            && filter.status.token == Some(true)
            && !ctx.created_tokens.is_empty();
        // "Whenever equipped creature deals damage to a blocking creature,
        // Kusari-Gama deals that much damage to each other creature
        // defending player controls.": a noncreature source's "other
        // creature" is other than the triggering creature.
        let other_than_trigger = match ctx.trigger_obj {
            Some(t)
                if filter.relation == crate::card::Relation::Other
                    && filter.types.contains(crate::card::CardType::Creature)
                    && !self
                        .characteristics_or_lki(ctx.source)
                        .is_some_and(|c| c.is_creature()) =>
            {
                Some(t)
            }
            _ => None,
        };
        out.extend(
            self.battlefield
                .iter()
                .copied()
                .filter(|id| other_than_trigger != Some(*id))
                .filter(|id| {
                    !other_than_targets
                        || !(ctx.targets.contains(&Target::Object(*id))
                            || ctx.created_tokens.contains(id))
                })
                .filter(|id| !other_than_created || !ctx.created_tokens.contains(id))
                .filter(|id| match was {
                    Some(w) => w.iter().any(|a| a.id == *id),
                    None => host.is_none_or(|h| self.objects[*id].attached_to == h),
                })
                .filter(|id| !to_you || self.objects[*id].attached_player() == Some(ctx.controller))
                .filter(|id| {
                    !to_targets
                        || self.objects[*id]
                            .attached_to
                            .is_some_and(|h| hosts.contains(&h))
                })
                .filter(|id| {
                    let o = &self.objects[*id];
                    // "all artifacts target player owns" (Hurkyl's Recall).
                    let side = if filter.status.that_owns {
                        o.owner
                    } else {
                        o.controller
                    };
                    that.is_none_or(|p| side == p)
                })
                // "all Auras you own".
                .filter(|id| !filter.status.you_own || self.objects[*id].owner == ctx.controller)
                .filter(|id| !filter.status.not_own || self.objects[*id].owner != ctx.controller)
                // "each battle they protect" (Joyful Stormsculptor; CR
                // 310.8): the protector judged from the effect's controller.
                .filter(|id| {
                    filter.status.protector.is_none_or(|w| {
                        self.protector(*id).is_some_and(|p| match w {
                            crate::card::Who::You => p == ctx.controller,
                            crate::card::Who::Opponents => p != ctx.controller,
                            crate::card::Who::Any => true,
                        })
                    })
                })
                .filter(|id| {
                    let o = &self.objects[*id];
                    self.characteristics(*id).is_some_and(|c| {
                        filter.matches(*id, o.controller, &c, source, Some(ctx.controller))
                    }) && self.status_ok(filter, *id)
                        && self.combat_with_ok(filter.combat_with, Some(ctx.source), *id)
                        && self.block_anchor_ok(filter, ctx, *id)
                        && self.chosen_ok(filter, *id)
                        && (!filter.status.player_quals()
                            || self.player_quals_ok(&filter.status, *id, ctx.controller))
                })
                .map(Target::Object),
        );
    }

    /// Whether a count asks about a target that is illegal by now: the
    /// number can't be determined (CR 608.2b), so a difference with it is
    /// no number either ("the number of creatures you control in excess of
    /// the number of creatures target opponent controls", Superior
    /// Numbers).
    fn count_undetermined(&self, c: &crate::card::CountExpr, ctx: &EffectCtx) -> bool {
        use crate::card::{CountExpr, ThatPlayer};
        c.any(&|c| {
            if let CountExpr::TargetStat { n, .. }
            | CountExpr::TargetManaValue(n)
            | CountExpr::TargetHand(n)
            | CountExpr::TargetPlayerCards { n, .. } = c
            {
                return ctx.known_target(*n).is_none();
            }
            matches!(c, CountExpr::Permanents(f)
                if matches!(
                    f.that_player,
                    Some(
                        ThatPlayer::Target(_)
                            | ThatPlayer::TargetOrController { .. }
                            | ThatPlayer::ControllerOf(_)
                    )
                ) && self.that_player_in(f, ctx).is_none())
        })
    }

    /// The player a group's or count's filter is held to
    /// (`ObjFilter::that_player`, "creatures target player controls"):
    /// `Some(None)` for no such relation, `None` if that player is not to
    /// be had (an illegal target, CR 608.2b), so nothing matches.
    #[allow(clippy::option_option)] // "no relation" differs from "no player"
    pub(super) fn that_player_in(
        &self,
        f: &crate::card::ObjFilter,
        ctx: &EffectCtx,
    ) -> Option<Option<PlayerId>> {
        use crate::card::ThatPlayer;
        let Some(rel) = f.that_player else {
            return Some(None);
        };
        let target = |n: u8| {
            let n = usize::from(n);
            ctx.targets
                .get(n)
                .copied()
                .filter(|_| ctx.legal.get(n).copied().unwrap_or(true))
        };
        match rel {
            ThatPlayer::Triggering | ThatPlayer::TriggeringOrProtects => {
                ctx.trigger_player.map(Some)
            }
            ThatPlayer::Acting => self.acting().map(Some),
            // "for each creature that player controls" after "choose an
            // opponent" (Canker Abomination): the entering object's choice.
            ThatPlayer::Chosen => {
                let chosen = match self.objects.get(ctx.source) {
                    Some(o) => o.chosen,
                    None => self
                        .lki
                        .get(&ctx.source)
                        .map(|l| l.object.chosen)
                        .unwrap_or_default(),
                };
                chosen.player().map(Some)
            }
            // Counted against each target (`CountExpr::Permanents`).
            ThatPlayer::Targets => Some(None),
            ThatPlayer::Target(n) => match target(n)? {
                Target::Player(p) => Some(Some(p)),
                Target::Object(_) => None,
            },
            ThatPlayer::TargetOrController { n, .. } => match target(n)? {
                Target::Player(p) => Some(Some(p)),
                Target::Object(id) => self
                    .objects
                    .get(id)
                    .map(|o| o.controller)
                    .or_else(|| self.lki.get(&id).map(|l| l.object.controller))
                    .map(Some),
            },
            ThatPlayer::ControllerOf(n) => match target(n)? {
                Target::Object(id) => self
                    .objects
                    .get(id)
                    .map(|o| o.controller)
                    .or_else(|| self.lki.get(&id).map(|l| l.object.controller))
                    .map(Some),
                Target::Player(_) => None,
            },
        }
    }

    /// What "the chosen color" or "that type" refers to as `ctx`'s effects
    /// resolve: the choice made earlier in the resolution (CR 608.2d), or
    /// else the one the source made as it entered (CR 607.2a), as it last
    /// existed if it has left.
    /// The definition of the resolving spell or ability's source.
    fn source_def(&self, ctx: &EffectCtx) -> crate::card::CardRef {
        self.objects
            .get(ctx.source)
            .map(|o| o.def)
            .or_else(|| self.lki.get(&ctx.source).map(|l| l.object.def))
            .unwrap_or(crate::card::CardRef(u32::MAX))
    }

    pub(super) fn resolution_chosen(&self, ctx: &EffectCtx) -> Chosen {
        if ctx.chosen != Chosen::None {
            return ctx.chosen;
        }
        self.source_choice(ctx.source)
    }

    /// `chosen_filter` for `f` and each of its `or` alternatives ("cards
    /// ... that are Oozes or are named Slime Against Humanity").
    fn chosen_filter_chain(
        &self,
        f: &crate::card::ObjFilter,
        ctx: &EffectCtx,
    ) -> crate::card::ObjFilter {
        let mut g = self.chosen_filter(f, ctx).into_owned();
        if let Some(alt) = &g.or {
            g.or = Some(Box::new(self.chosen_filter_chain(alt, ctx)));
        }
        g
    }

    /// `f` with "of the chosen type" filled in (`ObjFilter::with_chosen`);
    /// other filters as they are.
    #[allow(clippy::too_many_lines)] // one fill per kind of quality
    fn chosen_filter<'f>(
        &self,
        f: &'f crate::card::ObjFilter,
        ctx: &EffectCtx,
    ) -> std::borrow::Cow<'f, crate::card::ObjFilter> {
        let names_others = f
            .name_like
            .as_ref()
            .is_some_and(|l| l.relation == crate::card::Relation::Other);
        if !f.chosen
            && f.same.is_none()
            && !f.status.mana_value_x
            && f.status.bound.is_none()
            && !f.enchanted_player
            && !f.status.except_your_tokens
            && !f.status.controller_combat_damaged
            && !f.asks_defending()
            && !names_others
        {
            return std::borrow::Cow::Borrowed(f);
        }
        // "with the same name as another creature you control" (Pattern
        // Matcher): other than the source, which `status_ok` doesn't know.
        if names_others {
            let g = self.with_names_of_others(f, ctx.source, ctx.controller);
            return std::borrow::Cow::Owned(self.chosen_filter(&g, ctx).into_owned());
        }
        // "each land defending player controls" (CR 508.5).
        if f.asks_defending() {
            let g = f.with_defending(self.defending_player(ctx.trigger_obj, Some(ctx.source)));
            return std::borrow::Cow::Owned(self.chosen_filter(&g, ctx).into_owned());
        }
        // "each nonland permanent ... whose controller was dealt combat
        // damage by this creature this turn" (Steel Hellkite): the players
        // the source, as the object it was (CR 400.7, 608.2h), dealt combat
        // damage to this turn.
        if f.status.controller_combat_damaged {
            let mut g = f.clone();
            g.status.controller_combat_damaged = false;
            let hit: Vec<PlayerId> = self
                .players_in_game()
                .filter(|p| {
                    self.combat_damaged_players_this_turn
                        .contains(&(ctx.source, *p))
                })
                .collect();
            match hit.as_slice() {
                [p] => g.controlled_by = Some(*p),
                // No player: nothing matches.
                [] => g.named = Some((crate::card::NameId::NONE, true)),
                // Every player (CR 802 has more; this game has two).
                _ => {}
            }
            return std::borrow::Cow::Owned(self.chosen_filter(&g, ctx).into_owned());
        }
        // "each creature except for tokens you control": the effect's
        // controller's.
        if f.status.except_your_tokens && f.or.is_none() {
            let mut g = f.clone();
            g.status.except_your_tokens = false;
            let mut theirs = g.clone();
            theirs.controlled_by = Some(self.opponent(ctx.controller));
            g.status.token = Some(false);
            g.or = Some(Box::new(theirs));
            return std::borrow::Cow::Owned(self.chosen_filter(&g, ctx).into_owned());
        }
        // "each creature enchanted player controls" (CR 303.4).
        let f = &if f.enchanted_player {
            f.with_enchanted_player(self.attached_player_of(ctx.source))
        } else {
            f.clone()
        };
        let mut g = if f.chosen {
            f.with_chosen(self.resolution_chosen(ctx), &self.pool)
        } else {
            f.clone()
        };
        // "each creature with power less than or equal to the number of
        // ...": the count as the effect happens.
        if let Some(b) = g.status.bound {
            let v = self.eval_threshold(b.n, ctx);
            GameState::fill_bound(&mut g, v);
        }
        // "Destroy each artifact with mana value X or less": X of the
        // resolving spell or ability (CR 107.3); unfilled, the filter
        // wouldn't restrict the mana value at all.
        if g.status.mana_value_x {
            g.status.mana_value_x = false;
            g.mana_value = g.mana_value.map(|(cmp, n)| {
                (
                    cmp,
                    u8::try_from(ctx.x).unwrap_or(u8::MAX).saturating_add(n),
                )
            });
        }
        if let Some(same) = g.same {
            // "that shares a color with a legendary creature you control"
            // (Ringsight): every such creature, as it is now.
            if let crate::card::SameOf::YouControl(legendary) = same.of {
                return std::borrow::Cow::Owned(self.with_same_you_control(
                    &g,
                    ctx.controller,
                    legendary,
                ));
            }
            if same.of == crate::card::SameOf::YouControlOrGraveyard {
                return std::borrow::Cow::Owned(self.with_same_you_control(
                    &g,
                    ctx.controller,
                    false,
                ));
            }
            let of = match same.of {
                // The cards exiled with the source (`with_same_exiled`).
                crate::card::SameOf::Source | crate::card::SameOf::Exiled(_) => Some(ctx.source),
                // "that shares a creature type with equipped creature": what
                // the source is attached to, or was as it left.
                crate::card::SameOf::Host => self.attached_or_was(ctx.source),
                crate::card::SameOf::TopOfLibrary => {
                    self.player(ctx.controller).library.last().copied()
                }
                crate::card::SameOf::TriggeringOther => {
                    g.not_obj = ctx.trigger_obj;
                    ctx.trigger_obj
                }
                crate::card::SameOf::Revealed => ctx.revealed.first().copied(),
                crate::card::SameOf::Sacrificed => self
                    .this_way
                    .as_ref()
                    .and_then(|log| log.moved.iter().find(|m| m.sacrificed))
                    .map(|m| m.old),
                crate::card::SameOf::Target(n) => match ctx.targets.get(usize::from(n)) {
                    Some(Target::Object(id)) => Some(*id),
                    _ => None,
                },
                // "all cards with the same name as that spell" (Bloodbond
                // March): the triggering object as it is or last existed
                // (CR 608.2h).
                // "exile cards ... until you exile a legendary nonland card
                // with lesser mana value" (Jodah, the Unifier): than the
                // triggering spell, as it is or last existed.
                crate::card::SameOf::Triggering
                    if matches!(
                        same.what,
                        crate::card::SameWhat::Name
                            | crate::card::SameWhat::TotalPowerToughness
                            | crate::card::SameWhat::LesserManaValue
                            | crate::card::SameWhat::ManaValueAtMost
                            | crate::card::SameWhat::GreaterManaValue
                            | crate::card::SameWhat::Color
                            | crate::card::SameWhat::SharesType
                            | crate::card::SameWhat::SharesPermanentType
                            | crate::card::SameWhat::SharesCreatureType
                            | crate::card::SameWhat::SharesNoCreatureType
                    ) =>
                {
                    ctx.trigger_obj
                }
                // Judged for targets only (`trigger_rel_ok`).
                // `YouControl`: filled in above.
                crate::card::SameOf::YouControl(_)
                | crate::card::SameOf::YouControlOrGraveyard
                | crate::card::SameOf::Triggering => None,
            };
            // "deals X damage to target creature and 1 damage to each other
            // creature with the same controller" (Fear, Fire, Foes!): a
            // group controlled by the target's controller, as it last
            // existed.
            if same.what == crate::card::SameWhat::SameController
                && matches!(same.of, crate::card::SameOf::Target(_))
            {
                let ctl = of.and_then(|id| {
                    self.objects
                        .get(id)
                        .map(|o| o.controller)
                        .or_else(|| self.lki.get(&id).map(|l| l.object.controller))
                });
                g.same = None;
                match ctl {
                    Some(p) => g.controlled_by = Some(p),
                    None => g.named = Some((crate::card::NameId::NONE, true)),
                }
                return std::borrow::Cow::Owned(g);
            }
            g = self.with_same_of(&g, of);
        }
        std::borrow::Cow::Owned(g)
    }

    /// "Each player loses 2 life unless they discard a card" / "... unless
    /// they sacrifice a creature, artifact, or land of their choice": each
    /// player in turn order, from the active player, chooses (CR 101.4),
    /// then all of it happens at once (CR 608.2e).
    fn punish_each(
        &mut self,
        ctx: &mut EffectCtx,
        life: u32,
        unless: Option<&crate::card::ObjFilter>,
    ) {
        let def = self
            .objects
            .get(ctx.source)
            .or_else(|| self.lki.get(&ctx.source).map(|l| &l.object))
            .map(|o| o.def);
        let n = self.num_players();
        let first = self.active_player.index();
        let mut discards: SmallVec<[(PlayerId, ObjId); 2]> = SmallVec::new();
        let mut sacrifices: SmallVec<[ObjId; 2]> = SmallVec::new();
        let mut losers: SmallVec<[PlayerId; 2]> = SmallVec::new();
        for k in 0..n {
            let p = PlayerId(u8::try_from((first + k) % n).unwrap_or(0));
            if self.player(p).lost.is_some() {
                continue;
            }
            // What the player could sacrifice.
            let options: Vec<Choice> = match unless {
                Some(f) if !self.sacrifice_barred(p) => self
                    .permanents_of(p)
                    .filter(|id| {
                        self.can_be_sacrificed(*id)
                            && self
                                .characteristics(*id)
                                .is_some_and(|c| f.matches(*id, p, &c, Some(ctx.source), Some(p)))
                            && self.status_ok(f, *id)
                    })
                    .map(Choice::Sacrifice)
                    .collect(),
                _ => Vec::new(),
            };
            let can = match unless {
                None => self.can_discard(p, 1),
                Some(_) => !options.is_empty(),
            };
            // `Mode(0)` avoids the life loss, `Mode(1)` takes it.
            let avoid = can
                && def.is_some_and(|def| {
                    let avoid = match unless {
                        None => "discard a card",
                        Some(_) => "sacrifice a permanent",
                    };
                    self.choose_mid_labeled(
                        p,
                        DecisionKind::ChooseOption { def },
                        vec![Choice::Mode(0), Choice::Mode(1)],
                        vec![avoid.to_string(), format!("lose {life} life")],
                    ) == 0
                });
            if !avoid {
                losers.push(p);
            } else if unless.is_none() {
                discards.extend(self.discard_picks(p, 1).into_iter().map(|c| (p, c)));
            } else {
                let i = self.choose_mid(p, DecisionKind::Edict, options.clone());
                if let Choice::Sacrifice(id) = options[i] {
                    sacrifices.push(id);
                }
            }
        }
        for (p, card) in discards {
            self.discard_card(p, card);
        }
        let together = self.begin_together(sacrifices.len());
        for id in sacrifices {
            self.sacrifice(id);
        }
        self.end_together(together);
        let saved = ctx.controller;
        for p in losers {
            ctx.controller = p;
            self.apply_effect(
                ctx,
                &Effect::LoseLife {
                    amount: crate::card::Num::N(life),
                    who: Recipient::You,
                },
            );
        }
        ctx.controller = saved;
    }

    /// `Effect::ExileUntilTotal`: each player exiles from the top of
    /// their library until the cards they exiled this way have total mana
    /// value `total` or greater.
    #[cold]
    #[inline(never)]
    fn exile_until_total(&mut self, ctx: &mut EffectCtx, who: Recipient, total: crate::card::Num) {
        let need = self.eval_num(total, ctx);
        for t in self.recipients(ctx, who) {
            let Target::Player(pl) = t else {
                continue;
            };
            let mut sum = 0u32;
            while sum < need
                && let Some(top) = self.player(pl).library.last().copied()
            {
                self.own_event();
                let new = self.move_object(top, Zone::Exile, true);
                let Some(o) = self.objects.get(new) else {
                    continue;
                };
                if o.zone != Zone::Exile {
                    continue;
                }
                sum += self.mana_value(o);
                ctx.created = Some(new);
            }
        }
    }

    /// Hideaway N (CR 702.75a): look at the top N cards of the
    /// controller's library, exile one of them face down (linked to the
    /// source, CR 607.2a), and put the rest on the bottom in a random
    /// order.
    fn hideaway(&mut self, ctx: &mut EffectCtx, count: u32) {
        let p = ctx.controller;
        let mut top: Vec<ObjId> = self
            .player(p)
            .library
            .iter()
            .rev()
            .take(count as usize)
            .copied()
            .collect();
        if top.is_empty() {
            return;
        }
        let bits = 1u8 << p.index().min(7);
        for id in &top {
            self.objects[*id].revealed |= bits;
        }
        let k = if top.len() == 1 {
            0
        } else {
            let options: Vec<Choice> = top
                .iter()
                .map(|id| Choice::Target(Target::Object(*id)))
                .collect();
            self.choose_mid(p, DecisionKind::ChooseCard, options)
        };
        let card = top.remove(k);
        let new = self.move_object(card, Zone::Exile, false);
        if self.objects.get(new).is_some_and(|o| o.zone == Zone::Exile) {
            self.link_exile(ctx.source, new, false);
            // CR 702.75a, 406.3: face down; its controller may look at it.
            self.turn_face_down_in_exile(new, crate::card::ExileFace::Look, p);
            // "If you don't, put that card into your hand." (Discover the
            // Impossible): the resolution's card.
            ctx.created = Some(new);
            ctx.did = true;
        }
        rand::seq::SliceRandom::shuffle(top.as_mut_slice(), &mut self.rng);
        for id in top {
            self.move_object(id, Zone::Library, false);
        }
    }

    /// Mad Wizard's Lair: "Draw three cards and reveal them. You may cast
    /// one of them without paying its mana cost."
    fn draw_cast_one(&mut self, ctx: &mut EffectCtx, count: u32) {
        let p = ctx.controller;
        // Not a card a replacement of the draw put there (CR 121.6c).
        let drawn = self.draw_in_hand(ctx, crate::card::Num::N(count));
        for &id in &drawn {
            self.reveal_in_hand(id);
        }
        let castable: Vec<ObjId> = drawn
            .into_iter()
            .filter(|id| !self.castable_faces(p, *id, AltCast::Free).is_empty())
            .collect();
        if castable.is_empty() {
            return;
        }
        let mut options: Vec<Choice> = castable
            .iter()
            .map(|id| Choice::Discard {
                card: *id,
                def: self.objects[*id].def,
            })
            .collect();
        options.push(Choice::Done);
        let k = self.choose_mid(p, DecisionKind::ChooseCard, options);
        if let Some(&card) = castable.get(k) {
            let faces = self.castable_faces(p, card, AltCast::Free);
            self.choose_cast_face(p, card, &faces);
            self.exile_casts
                .get_or_insert_with(Box::default)
                .pending
                .push((p, card, AltCast::Free));
        }
    }

    /// `Effect::RevealEachUnlessLife` (Sword-Point Diplomacy). The cards
    /// were revealed, so every player still knows those put into the hand
    /// (CR 701.20a).
    #[cold]
    #[inline(never)]
    fn reveal_each_unless_life(&mut self, ctx: &mut EffectCtx, count: u8, life: u8) {
        let p = ctx.controller;
        let def = self
            .objects
            .get(ctx.source)
            .map(|o| o.def)
            .or_else(|| self.lki.get(&ctx.source).map(|l| l.object.def))
            .expect("a resolving spell or its last known information exists");
        let top: Vec<ObjId> = self
            .player(p)
            .library
            .iter()
            .rev()
            .take(usize::from(count))
            .copied()
            .collect();
        for &id in &top {
            self.reveal_in_library(id);
        }
        let life_n = i32::from(life);
        let mut rest = Vec::new();
        // The caster chooses the order the cards are offered in (its
        // ruling), the top card first as unasked.
        let mut left = top;
        while !left.is_empty() {
            let k = if left.len() == 1 {
                0
            } else {
                let options: Vec<Choice> = left
                    .iter()
                    .map(|id| Choice::Target(Target::Object(*id)))
                    .collect();
                self.choose_mid(p, DecisionKind::ChooseCard, options)
            };
            let id = left.remove(k.min(left.len() - 1));
            let mut opp = self.next_player(p);
            let mut paid = false;
            for _ in 1..self.num_players() {
                if self.player(opp).lost.is_none() && self.payable_life(opp) >= life_n {
                    let options = vec![Choice::Accept, Choice::Decline];
                    let labels = vec![format!("pay {life_n} life"), String::new()];
                    let k = self.choose_mid_labeled(
                        opp,
                        DecisionKind::PayOrCounter { def },
                        options,
                        labels,
                    );
                    if k == 0 {
                        self.pay_life(opp, life_n);
                        paid = true;
                        break;
                    }
                }
                opp = self.next_player(opp);
            }
            if paid {
                rest.push(id);
            } else if self
                .objects
                .get(id)
                .is_some_and(|o| o.zone == Zone::Library)
            {
                let new = self.move_object(id, Zone::Hand, false);
                if let Some(o) = self.objects.get_mut(new)
                    && o.zone == Zone::Hand
                {
                    o.revealed = u8::MAX;
                }
            }
        }
        for id in rest {
            if self
                .objects
                .get(id)
                .is_some_and(|o| o.zone == Zone::Library)
            {
                self.move_object(id, Zone::Exile, false);
            }
        }
    }

    /// Throne of the Dead Three: "Reveal the top ten cards of your
    /// library. Put a creature card from among them onto the battlefield
    /// with three +1/+1 counters on it. ... Then shuffle."
    fn reveal_put_creature(&mut self, ctx: &mut EffectCtx, count: u32, counters: u32) {
        let p = ctx.controller;
        let top: Vec<ObjId> = self
            .player(p)
            .library
            .iter()
            .rev()
            .take(count as usize)
            .copied()
            .collect();
        for &id in &top {
            let def = self.objects[id].def;
            self.emit(Event::Revealed { obj: id, def });
        }
        let creatures: Vec<ObjId> = top
            .into_iter()
            .filter(|id| {
                self.card_types(&self.objects[*id])
                    .contains(crate::card::CardType::Creature)
            })
            .collect();
        let pick = match creatures.len() {
            0 => None,
            1 => Some(creatures[0]),
            _ => {
                let options = creatures
                    .iter()
                    .map(|id| Choice::Discard {
                        card: *id,
                        def: self.objects[*id].def,
                    })
                    .collect();
                Some(creatures[self.choose_mid(p, DecisionKind::ChooseCard, options)])
            }
        };
        if let Some(id) = pick {
            let new = self.put_onto_battlefield_with(
                id,
                p,
                super::replace::Enter {
                    tapped: false,
                    counters: Some((CounterKind::PlusOnePlusOne, counters)),
                    ..super::replace::Enter::default()
                },
            );
            if self
                .objects
                .get(new)
                .is_some_and(|o| o.zone == Zone::Battlefield)
            {
                ctx.created = Some(new);
            }
        }
        self.shuffle_library(p);
    }

    /// CR 611.2b: inside an `Effect::Lasting`, an effect that would last
    /// until end of turn lasts its duration instead; `id` is the object it
    /// affects (the source's, for an effect on no object).
    #[inline]
    fn lasting_or(&mut self, duration: Duration, ctx: &EffectCtx, id: ObjId) -> Duration {
        let Some(l) = self.lasting else {
            return duration;
        };
        if duration != Duration::UntilEndOfTurn {
            return duration;
        }
        let d = match l {
            crate::card::Lasting::YourNextTurn => Duration::UntilYourNextTurn(ctx.controller),
            crate::card::Lasting::SourceOnBattlefield | crate::card::Lasting::UntilSourceLeaves => {
                Duration::WhileOnBattlefield(ctx.source)
            }
            crate::card::Lasting::WhileTapped => Duration::WhileTapped(id),
            crate::card::Lasting::YouControlSource => {
                Duration::WhileControlled(ctx.source, ctx.controller)
            }
            crate::card::Lasting::SourceTapped => Duration::WhileTapped(ctx.source),
            crate::card::Lasting::SourceTappedControlled => {
                Duration::WhileTappedControlled(ctx.source, ctx.controller)
            }
            crate::card::Lasting::UntilCastFromExile => {
                Duration::WhileInExile(self.source_in_exile(ctx).unwrap_or_default())
            }
            crate::card::Lasting::Forever => Duration::Permanent,
            crate::card::Lasting::EndOfCombat => {
                self.combat_durations += 1;
                Duration::UntilEndOfCombat
            }
            // "gain control of that creature until the end of your next
            // turn" (Evil's Thrall); a delayed trigger reads
            // `self.lasting` itself.
            crate::card::Lasting::EndOfYourNextTurn => {
                Duration::UntilEndOfYourNextTurn(ctx.controller, self.turn_number)
            }
            crate::card::Lasting::WhileCounter(k) => Duration::WhileCounter(id, k),
            crate::card::Lasting::WhileAttached => {
                Duration::WhileAttached(self.trigger_aura(ctx).unwrap_or_default(), id)
            }
            crate::card::Lasting::WhileEnchanted => Duration::WhileEnchanted(id),
        };
        if d.linked() {
            self.linked_durations += 1;
        }
        d
    }

    /// "You may activate each of those abilities only once each turn."
    /// (Locus of Enlightenment, `CardDef::granted_once`): whether `ability`
    /// of the permanent `id` is one it has from a card exiled with it (its
    /// craft materials, CR 702.167c), not one of its own.
    pub(super) fn once_granted(&self, id: ObjId, ability: AbilityId) -> bool {
        let Some(o) = self.objects.get(id) else {
            return false;
        };
        if !self.flags_of(o).has_granted_once() {
            return false;
        }
        self.exiled_with(id).any(|e| {
            self.base_characteristics(&self.objects[e])
                .abilities
                .contains(&ability)
        })
    }

    /// "that Aura" of a `TriggerSpec::AuraAttachedTo` trigger: the Aura
    /// whose attaching triggered it (`EffectCtx::trigger_other`), while it
    /// is still attached to the triggering permanent. An Aura that left
    /// the battlefield is a new object (CR 400.7), and one moved to another
    /// permanent is no longer attached to it.
    fn trigger_aura(&self, ctx: &EffectCtx) -> Option<ObjId> {
        let host = ctx.trigger_obj?;
        let aura = ctx.trigger_other?;
        self.objects
            .get(host)
            .filter(|o| o.zone == Zone::Battlefield)?;
        self.objects
            .get(aura)
            .filter(|o| o.zone == Zone::Battlefield && o.attached_to == Some(host))?;
        Some(aura)
    }

    /// The card an ability activated from the hand exiled as its cost
    /// ("Exile this card from your hand"), while it is still in exile.
    fn source_in_exile(&self, ctx: &EffectCtx) -> Option<ObjId> {
        self.source_now(ctx)
            .filter(|id| self.objects[*id].zone == Zone::Exile)
    }

    /// CR 611.2b: the effects of `Effect::Lasting`. A duration linked to
    /// the source does nothing if the source has already left the
    /// battlefield (or its controller no longer controls it).
    /// `Effect::Repeat`: "Then repeat this process X more times." Each pass
    /// after the first starts a fresh this-way log, so "them" is what that
    /// pass exiled (CR 608.2c).
    #[cold]
    #[inline(never)]
    fn apply_repeat(
        &mut self,
        ctx: &mut EffectCtx,
        extra: crate::card::Num,
        effects: &[Effect],
        exact: bool,
    ) {
        let n = self.eval_num(extra, ctx);
        let passes = if exact { n } else { n.saturating_add(1) };
        for pass in 0..passes {
            if pass > 0
                && let Some(log) = &mut self.this_way
            {
                let granter = log.granter;
                *log = crate::state::ThisWayLog::default();
                log.granter = granter;
            }
            for e in effects {
                self.apply_effect(ctx, e);
            }
        }
    }

    /// `Effect::RepeatProcessWhile`: "If the exiled card is a land card,
    /// repeat this process.", "Then if ..., repeat this process once.":
    /// another pass each time `Effect::RepeatProcessAgain` is reached,
    /// each with a fresh this-way log (CR 608.2c) keeping whether the
    /// library was searched, for "If you search your library this way,
    /// shuffle." after it. A pass that changes nothing asks again only
    /// while something is left to do (an emptied graveyard or library
    /// stops it); the bound is a guard against a loop no card has.
    #[cold]
    #[inline(never)]
    fn apply_repeat_while(&mut self, ctx: &mut EffectCtx, effects: &[Effect]) {
        // What the earlier passes moved: a sentence after the process
        // counts every pass ("Create a 1/1 red Warrior creature token for
        // each nonland card exiled this way.", Rally the Horde; "deals 1
        // damage to you for each card put into your hand this way",
        // Demonlord Belzenlok).
        let mut earlier = Vec::new();
        for pass in 0..1000 {
            if pass > 0
                && let Some(log) = &mut self.this_way
            {
                let granter = log.granter;
                let searched = log.searched;
                earlier.append(&mut log.moved);
                *log = crate::state::ThisWayLog::default();
                log.granter = granter;
                log.searched = searched;
            }
            // "the exiled card" is this pass's: none if it found nothing.
            if pass > 0 {
                ctx.created = None;
            }
            for e in effects {
                self.apply_effect(ctx, e);
            }
            let asked = self
                .this_way
                .as_mut()
                .and_then(|log| log.repeat_asked.take());
            // "repeat this process once": no third pass.
            if asked.is_none_or(|once| once && pass > 0) || self.result.is_some() {
                break;
            }
        }
        if !earlier.is_empty()
            && let Some(log) = &mut self.this_way
        {
            earlier.append(&mut log.moved);
            log.moved = earlier;
        }
    }

    fn apply_lasting(
        &mut self,
        ctx: &mut EffectCtx,
        lasting: crate::card::Lasting,
        effects: &[Effect],
    ) {
        let source_ok = || {
            self.objects
                .get(ctx.source)
                .is_some_and(|o| o.zone == Zone::Battlefield)
        };
        // CR 611.2b: over before the effect began, even if the source is
        // tapped or controlled again by now (Rubinia Soulsinger's ruling).
        {
            use crate::card::Lasting as L;
            use crate::state::SourceBroke as B;
            if self.source_broke_since(ctx, |how| match lasting {
                L::SourceTapped => how == B::Untapped,
                L::YouControlSource => how == B::Lost,
                L::SourceTappedControlled => true,
                _ => false,
            }) {
                return;
            }
        }
        match lasting {
            crate::card::Lasting::SourceOnBattlefield | crate::card::Lasting::UntilSourceLeaves
                if !source_ok() =>
            {
                return;
            }
            // CR 611.2b: untapped already, the duration has ended.
            crate::card::Lasting::SourceTapped
                if !source_ok() || !self.objects[ctx.source].tapped =>
            {
                return;
            }
            crate::card::Lasting::SourceTappedControlled
                if !source_ok()
                    || !self.objects[ctx.source].tapped
                    || self.objects[ctx.source].controller != ctx.controller =>
            {
                return;
            }
            crate::card::Lasting::YouControlSource
                if !source_ok() || self.objects[ctx.source].controller != ctx.controller =>
            {
                return;
            }
            // Already cast (or otherwise gone): the duration is over.
            crate::card::Lasting::UntilCastFromExile if self.source_in_exile(ctx).is_none() => {
                return;
            }
            // The Aura no longer attached to that permanent: over.
            crate::card::Lasting::WhileAttached if self.trigger_aura(ctx).is_none() => {
                return;
            }
            _ => {}
        }
        let outer = self.lasting.replace(lasting);
        for e in effects {
            self.apply_effect(ctx, e);
        }
        self.lasting = outer;
    }

    /// Store an "until end of turn" effect on one object (CR 611.2a, 611.2c).
    /// The keywords effects gave `spell` until end of turn while it was on
    /// the stack, for `new`, the permanent it became.
    #[cold]
    #[inline(never)]
    pub(super) fn apply_spell_grants(&mut self, spell: ObjId, new: ObjId) {
        let mut i = 0;
        while i < self.spell_grants.len() {
            let (s, keywords, source, controller, forever, ability) = self.spell_grants[i];
            if s != spell {
                i += 1;
                continue;
            }
            self.spell_grants.remove(i);
            if !self
                .objects
                .get(new)
                .is_some_and(|o| o.zone == Zone::Battlefield)
            {
                continue;
            }
            let duration = if forever {
                Duration::Permanent
            } else {
                Duration::UntilEndOfTurn
            };
            let parts: SmallVec<[Modification; 2]> = smallvec::smallvec![ability.map_or(
                Modification::AddKeywords(keywords),
                Modification::AddAbility
            )];
            if ability.is_some() {
                self.note_grants(&parts, duration);
            } else if keywords.intersects(KeywordSet::TRIGGERED) && !forever {
                self.eot_grants += 1;
            }
            let timestamp = self.tick();
            self.effects.push(ContinuousEffect {
                source: Some(source),
                controller,
                timestamp,
                duration,
                affected: Affected::Objects(smallvec::smallvec![new]),
                parts,
            });
            self.cbump();
            self.deny_keywords(new);
        }
    }

    fn effect_until_end_of_turn(
        &mut self,
        ctx: &EffectCtx,
        id: ObjId,
        parts: SmallVec<[Modification; 2]>,
    ) {
        self.effect_on(ctx, id, parts, Duration::UntilEndOfTurn);
    }

    /// CR 603.10a: several permanents leaving the battlefield at once
    /// ("Destroy all creatures") are one event, and leaves-the-battlefield
    /// triggers look back at the battlefield as it was before it, as for
    /// state-based actions. Whether this call started the look-back, for
    /// `end_together`.
    pub(super) fn begin_together(&mut self, n: usize) -> bool {
        if n > 1 && self.lookback.is_none() {
            self.lookback = Some(self.snapshot_battlefield());
            true
        } else {
            false
        }
    }

    pub(super) fn end_together(&mut self, started: bool) {
        if started {
            self.lookback = None;
            // "Until this leaves the battlefield" (CR 610.3): now.
            self.end_untils();
            self.settle_linked_copies();
        }
    }

    /// Store an effect on one object for `duration` (CR 611.2a, 611.2c):
    /// until end of turn, or indefinitely.
    pub(super) fn effect_on(
        &mut self,
        ctx: &EffectCtx,
        id: ObjId,
        parts: SmallVec<[Modification; 2]>,
        duration: Duration,
    ) {
        let duration = self.lasting_or(duration, ctx, id);
        self.note_grants(&parts, duration);
        let timestamp = self.tick();
        self.effects.push(ContinuousEffect {
            source: Some(ctx.source),
            controller: ctx.controller,
            timestamp,
            duration,
            affected: Affected::Objects(smallvec::smallvec![id]),
            parts,
        });
        self.cbump();
        self.deny_keywords(id);
    }

    /// The effect just stored on `id` doesn't give it a keyword it "can't
    /// have or gain": that part isn't created, so `id` doesn't have it once
    /// the Archetype has left either (the Archetypes' ruling). Static
    /// abilities' effects and keyword counters are only held back, in the
    /// layers. Asked with the effect in place: it may have made `id` a
    /// creature.
    fn deny_keywords(&mut self, id: ObjId) {
        let gives = |m: &Modification| match m {
            Modification::AddKeywords(_) => true,
            Modification::AddAbility(a) => {
                matches!(self.pool.ability(*a), AbilityDef::HexproofFrom(_))
            }
            _ => false,
        };
        if !self
            .effects
            .last()
            .is_some_and(|e| e.parts.iter().any(gives))
        {
            return;
        }
        let denied = self.keywords_denied(id);
        if denied.is_empty() {
            return;
        }
        let pool = &self.pool;
        if let Some(e) = self.effects.last_mut() {
            e.parts.retain(|m| match m {
                Modification::AddKeywords(ks) => {
                    *ks = ks.difference(denied);
                    !ks.is_empty()
                }
                // CR 702.11e: "hexproof from" is hexproof.
                Modification::AddAbility(a) => {
                    !(denied.contains(Keyword::Hexproof)
                        && matches!(pool.ability(*a), AbilityDef::HexproofFrom(_)))
                }
                _ => true,
            });
            if e.parts.is_empty() {
                self.effects.pop();
            }
        }
        self.cbump();
    }

    /// The counts that gate the slow paths for what a granted ability or
    /// keyword can do from now on (trigger detection, attack rules, player
    /// statics, counter bans, state triggers).
    fn note_grants(&mut self, parts: &[Modification], duration: Duration) {
        // An ability gained this way ("gains undying until end of turn",
        // a granted triggered ability) can trigger: trigger detection
        // looks past definitions while grants exist (`grants_exist`).
        if parts.iter().any(|m| match m {
            Modification::AddAbility(_) => true,
            Modification::AddKeywords(ks) => ks.intersects(KeywordSet::TRIGGERED),
            _ => false,
        }) {
            self.eot_grants += 1;
            if duration != Duration::UntilEndOfTurn {
                self.lasting_grants += 1;
            }
        }
        // A gained "can't attack unless ..." (Veiled Serpent's "becomes a
        // 4/4 Serpent creature with ...", CR 508.1c) is looked for from
        // now on: counted for good, as the effect may outlast its source.
        if parts.iter().any(|m| {
            matches!(m, Modification::AddAbility(a)
                if matches!(self.pool.ability(*a), AbilityDef::AttackUnless { .. }))
        }) {
            self.attack_rule_sources += 1;
        }
        // A gained player-level static ability ("You may play lands from
        // your graveyard", Nog, Ambitious Cadet) applies from now on:
        // counted for good, as for "can't attack unless" above.
        if parts.iter().any(|m| {
            matches!(m, Modification::AddAbility(a)
                if matches!(self.pool.ability(*a), AbilityDef::PlayerStatic { .. }))
        }) {
            self.granted_player_statics += 1;
            self.player_static_sources += 1;
        }
        // A gained "can't have counters put on it" (Suncleanser) is looked
        // for from now on: counted for good, as above.
        if parts.iter().any(|m| {
            matches!(m, Modification::AddKeywords(ks) if ks.contains(Keyword::CantHaveCounters))
        }) {
            self.counter_deniers += 1;
        }
        // A gained state trigger (CR 603.8) is checked from now on:
        // counted for good, as above.
        if parts.iter().any(|m| {
            matches!(m, Modification::AddAbility(a)
                if matches!(self.pool.ability(*a),
                    AbilityDef::Triggered(t) if matches!(t.trigger, crate::card::TriggerSpec::State(_))))
        }) {
            self.granted_state_triggers += 1;
            self.state_trigger_sources += 1;
        }
    }

    #[allow(clippy::too_many_lines)] // one arm per effect kind
    pub(super) fn apply_effect(&mut self, ctx: &mut EffectCtx, effect: &Effect) {
        // An "Otherwise" is about the conditional right before it.
        if ctx.idle == Idle::Branch && !matches!(effect, Effect::Otherwise(_)) {
            ctx.idle = Idle::Action;
        }
        // "When you do" is about the instruction right before it.
        if ctx.drew_short && !matches!(effect, Effect::Reflexive(_)) {
            ctx.drew_short = false;
        }
        if ctx.each_put > 0 && !matches!(effect, Effect::Reflexive(_)) {
            ctx.each_put = 0;
        }
        // CR 603.2c: each instruction is its own event for "one or more"
        // triggers ("discard a card, then ... discards a card": two).
        // What a card joins with "and" is one event, kept as several
        // instructions of one kind (`GameState::batch_kind`).
        let kind = match effect {
            Effect::CreateToken { .. } => 1,
            Effect::Exile { .. } => 2,
            Effect::ReturnToHand { .. } => 3,
            Effect::Together(all) => match all.first() {
                Some(Effect::Exile { .. }) => 2,
                Some(Effect::ReturnToHand { .. }) => 3,
                _ => 0,
            },
            _ => 0,
        };
        if kind == 0 || kind != self.batch_kind {
            self.batch_from = self.next_timestamp;
            // CR 611.3a: control given by a permanent that an earlier
            // instruction removed has ended by now (Calming Verse, Annex).
            if self.control_dirty {
                self.sync_control();
            }
        }
        self.batch_kind = kind;
        if !self.damage_run {
            self.new_damage();
            self.next_time_batch.clear();
        }
        self.follow_damage_riders();
        self.shield_batch.clear();
        self.shield_counter_batch.clear();
        let outer = self.effect_controller.replace(ctx.controller);
        let entering = self.entering.len();
        // What this instruction puts onto the battlefield enters at once
        // (`GameState::held_enters`). An instruction inside this one is
        // its own: what entered before it has entered.
        if !self.held_keep {
            self.release_enters();
        }
        let holding = self.held_enters.is_some();
        if !holding {
            self.held_enters = Some(Vec::new());
        }
        // What an earlier instruction inside the same one dealt has had its
        // results before this one, unless both deal damage and are one
        // event (`apply_effects`).
        if !deals_damage(effect) {
            self.settle_damage();
        }
        // CR 120.4c: the results of all that one instruction deals at once
        // are worked out together (one life gain for a lifelink source, CR
        // 120.3f).
        let damage = self.begin_simultaneous_damage();
        let announced =
            deals_damage(effect) && self.damage_ahead.is_empty() && self.limited_shield_up();
        if announced {
            self.announce_damage(ctx, std::slice::from_ref(effect));
        }
        self.apply_effect_now(ctx, effect);
        if announced {
            self.damage_ahead.clear();
        }
        self.end_simultaneous_damage(damage);
        if !self.bottomed.is_empty() {
            self.order_bottomed();
        }
        if !self.graved.is_empty() {
            self.order_graved();
        }
        if !self.held_keep {
            self.release_enters();
        }
        if !holding {
            self.held_enters = None;
        }
        self.entering.truncate(entering);
        // An instruction inside this one set its own kind.
        self.batch_kind = kind;
        self.effect_controller = outer;
        // CR 702.131b: a permanent's ascend gives the city's blessing any
        // time its controller has ten permanents, so the next instruction
        // sees it (Ocelot Pride); storied likewise.
        if self.mark_sources > 0 {
            self.count_designations();
        }
    }

    #[allow(clippy::too_many_lines)]
    fn apply_effect_now(&mut self, ctx: &mut EffectCtx, effect: &Effect) {
        match effect {
            Effect::DealDamage { amount, to } => self.deal_damage_effect(ctx, *amount, *to),
            Effect::Pump {
                power,
                toughness,
                to,
            } => self.pump_effect(ctx, *power, *toughness, *to),
            Effect::Destroy { to } => self.destroy_effect(ctx, &[*to], true),
            Effect::GainLife { amount, who } => self.gain_life_effect(ctx, *amount, *who),
            Effect::LoseLife { amount, who } => self.lose_life_effect(ctx, *amount, *who),
            Effect::LoseGame { who } => self.lose_game_effect(ctx, *who),
            Effect::LoseHalfLife { who } => self.lose_half_life_effect(ctx, *who),
            Effect::DrawCards { count, who } => self.draw_cards_effect(ctx, *count, *who),
            Effect::AtOnce(effects) => {
                for e in effects {
                    self.apply_effect_now(ctx, e);
                }
            }
            Effect::OneByOne { times, effects } => {
                for _ in 0..self.eval_num(*times, ctx) {
                    self.batch_kind = 0;
                    for e in effects {
                        self.apply_effect(ctx, e);
                    }
                }
            }
            Effect::AddCounters { kind, count, to } => {
                self.add_counters_effect(ctx, *kind, *count, *to);
            }
            Effect::AddCountersOneOf { kind, count, of } => {
                self.add_counters_one_of_effect(ctx, *kind, *count, *of);
            }
            Effect::CountersEachColor {
                kind,
                count,
                filter,
                win_at,
            } => self.counters_each_color_effect(ctx, *kind, *count, filter, *win_at),
            Effect::AddCountersCapped {
                kind,
                count,
                to,
                cap,
            } => self.add_counters_capped_effect(ctx, *kind, *count, *to, *cap),
            // CR 601.2d, 608.2b: the division announced on casting holds;
            // what an illegal target was assigned is not dealt.
            Effect::DealDamageDivided { to, .. } => {
                for (t, n) in Self::divided(ctx, *to) {
                    self.deal_damage(ctx.source, t, n, false);
                }
            }
            Effect::DealDamageEvenly { amount, to } => {
                self.deal_damage_evenly_effect(ctx, *amount, *to);
            }
            Effect::DistributeCounters { kind, to, .. } => {
                self.distribute_counters_effect(ctx, *kind, *to);
            }
            Effect::DistributeOne(kind) => self.distribute_one_effect(ctx, *kind),
            Effect::DistributeFlush => self.distribute_flush_effect(),
            Effect::ReturnToHand { what } => self.return_to_hand_effect(ctx, &[*what]),
            Effect::RemoveCounters { kind, count, to } => {
                self.remove_counters_effect(ctx, *kind, *count, *to);
            }
            Effect::RemoveCountersAmong {
                kind,
                count,
                up_to,
                filter,
            } => self.remove_counters_among_effect(ctx, *kind, *count, *up_to, filter),
            Effect::RemoveCounterChosen {
                to,
                up_to,
                up_to_x,
                kind,
            } => self.remove_counter_chosen_effect(ctx, *to, *up_to, *up_to_x, *kind),
            Effect::TriggerAgainWhileTapped { to } => {
                self.trigger_again_while_tapped_effect(ctx, *to);
            }
            Effect::AddCounterChosen { to } => self.add_counter_chosen_effect(ctx, *to),
            Effect::AddOrRemoveEachKind { to } => self.add_or_remove_each_kind_effect(ctx, *to),
            Effect::RandomCounterKind { kinds, to } => {
                self.random_counter_kind_effect(ctx, kinds, *to);
            }
            Effect::ChosenCounterKind {
                kinds,
                to,
                count,
                plus_one,
            } => self.chosen_counter_kind_effect(ctx, kinds, *to, *count, *plus_one),
            Effect::KeywordCountersFrom { from, kinds } => {
                self.keyword_counters_from_effect(ctx, *from, kinds);
            }
            Effect::RemoveAllCounters { to } => self.remove_all_counters_effect(ctx, *to),
            Effect::Regenerate { to } => self.regenerate_effect(ctx, *to),
            Effect::DestroyNoRegen { to } => self.destroy_effect(ctx, &[*to], false),
            Effect::Together(all) => self.together_effect(ctx, all),
            Effect::Mill {
                count: crate::card::Num::N(crate::card::MILL_BOTTOM),
                who,
            } => self.mill_bottom_effect(ctx, *who),
            Effect::Mill { count, who } => self.mill_effect(ctx, *count, *who),
            Effect::ExileTop { who, count, face } => {
                self.exile_top_effect(ctx, *who, *count, *face);
            }
            Effect::CreateEmblem {
                emblem,
                who: Some(who),
            } => self.create_emblem_for_effect(ctx, *emblem, *who),
            Effect::CreateEmblem { emblem, who: None } => self.create_emblem_effect(ctx, *emblem),
            Effect::Counter { to, dest } => self.counter_effect(ctx, *to, *dest),
            Effect::ChangeTarget { what } => self.change_target_effect(ctx, *what),
            Effect::ChangeTargetToThis { what, a } => {
                self.change_target_to_this_effect(ctx, *what, *a);
            }
            Effect::ChangeTargetTo { what, to } => self.change_target_to_effect(ctx, *what, *to),
            Effect::NewTargets { what, how } => self.new_targets_effect(ctx, *what, *how),
            Effect::CounterUnlessPays {
                to,
                mana,
                x,
                counted,
                dest,
                discard,
            } => self.counter_unless_pays_effect(ctx, *to, mana, (*x, *counted), *dest, *discard),
            Effect::BecomeDayNight { night } => {
                let night = night.unwrap_or(self.desig.day_night != crate::state::DayNight::Night);
                self.set_day_night(!night);
            }
            Effect::RedistributeLife => self.redistribute_life_effect(ctx),
            Effect::ExchangeHandGraveyard => self.exchange_hand_graveyard_effect(ctx),
            Effect::GraveyardKeep { who, n } => self.graveyard_keep_effect(ctx, *who, *n),
            Effect::ExchangeHandLibrary => self.exchange_hand_library_effect(ctx),
            Effect::Fateseal { count } => {
                let n = self.eval_num(*count, ctx);
                let def = self.resolving_def(ctx);
                self.fateseal(ctx.controller, n, def);
            }
            Effect::Scry { count, who } => self.scry_effect(ctx, *count, *who),
            Effect::Search { .. } => self.search_effect(ctx, effect),
            Effect::Meld {
                partner,
                into,
                attacking,
            } => {
                self.meld(ctx.source, ctx.controller, partner, into, *attacking);
            }
            Effect::Flip { what } => self.flip_effect(ctx, *what),
            Effect::Transform { what } => self.transform_effect(ctx, *what),
            Effect::AddMana(mana) => self.add_mana_effect(ctx, mana),
            Effect::AddManaOneOf(mana) => self.add_mana_one_of_effect(ctx, mana),
            Effect::AddManaTimes { mana, count } => self.add_mana_times_effect(ctx, *mana, *count),
            Effect::AddManaProduced => self.add_mana_produced_effect(ctx),
            Effect::AddManaProducedNamesakes => {
                let n = ctx
                    .trigger_obj
                    .map_or(0, |t| self.other_namesake_lands(ctx.controller, t));
                for _ in 0..n {
                    self.add_mana_produced_effect(ctx);
                }
            }
            Effect::AddManaExiledColors
            | Effect::AddManaColorAmong { .. }
            | Effect::AddManaSourceColor => self.add_mana_exiled_colors_effect(ctx, effect),
            Effect::AddManaColorsAmong(_) | Effect::AddManaEachExiledColor => {
                self.add_mana_colors_among_effect(ctx, effect);
            }
            Effect::AddManaLandCould {
                whose,
                basic,
                any_type,
                gate,
                times,
            } => self.add_mana_land_could_effect(ctx, *whose, *basic, *any_type, *gate, *times),
            Effect::AddManaTwoColors(n) => self.add_mana_two_colors_effect(ctx, *n),
            Effect::AddManaCombination {
                count,
                colors,
                different,
            } => self.add_mana_combination_effect(ctx, *count, *colors, *different),
            Effect::AddManaOneOfTimes { colors, count } => {
                self.add_mana_one_of_times_effect(ctx, *colors, *count);
            }
            Effect::Surveil { count } => {
                self.scry_or_surveil(ctx.controller, self.eval_num(*count, ctx), true);
            }
            Effect::Discard { count, who } => self.discard_effect(ctx, *count, *who),
            Effect::DiscardAllButOne(who) => self.discard_all_but_one_effect(ctx, *who),
            Effect::HandToLibrary {
                count,
                who,
                bottom,
                shuffle,
            } => self.hand_to_library_effect(ctx, *count, *who, *bottom, *shuffle),
            Effect::ShuffleIntoLibrary {
                who,
                hand,
                both,
                filter,
                permanents: true,
            } => self.shuffle_all_into_library_effect(ctx, *who, *hand, *both, filter.as_ref()),
            Effect::ShuffleIntoLibrary {
                who,
                hand,
                both,
                filter,
                ..
            } => self.shuffle_into_library_effect(ctx, *who, *hand, *both, filter.as_ref()),
            Effect::GraveyardToBottom { who } => self.graveyard_to_bottom_effect(ctx, *who),
            Effect::Fight { a, b } => self.fight_effect(ctx, *a, *b),
            Effect::ToughnessEachOther { a, b } => self.toughness_each_other_effect(ctx, *a, *b),
            Effect::Bite { source, to, twice } if source == to => {
                self.bite_self_effect(ctx, *source, *twice);
            }
            Effect::Bite { source, to, twice } => self.bite_effect(ctx, *source, *to, *twice),
            Effect::DamageFrom { source, amount, to } => {
                self.damage_from_effect(ctx, *source, *amount, *to);
            }
            Effect::DamageFromEachToOwn {
                source,
                amount,
                attached,
            } => self.damage_from_each_to_own_effect(ctx, *source, *amount, *attached),
            Effect::ExileGraveyard { who, filter, hand } => {
                self.exile_graveyard_effect(ctx, *who, filter.as_deref(), *hand);
            }
            Effect::SuspendSpell(n) => self.suspend_spell_effect(ctx, *n),
            Effect::SuspendCard { what, n } => self.suspend_card_effect(ctx, *what, *n),
            Effect::SuspendSelf(n) => self.suspend_self_effect(ctx, *n),
            Effect::DoublePool => self.double_pool_effect(ctx),
            Effect::BattlefieldAndGraveyards { group, to_hand } => {
                self.battlefield_and_graveyards_effect(ctx, *group, *to_hand);
            }
            Effect::ExileAllGraveyards => self.exile_all_graveyards_effect(),
            Effect::CreateReplacement(r) => self.create_replacement(ctx, r),
            Effect::CreateReplacementNext(r) => self.create_replacement_next_effect(ctx, r),
            Effect::Whole { act, who } => self.whole_effect(ctx, *act, *who),
            Effect::PickCards(p) => self.pick_cards_effect(ctx, p),
            Effect::MovePicked { others, to } => self.move_picked_effect(ctx, *others, *to),
            Effect::EachPutsFromGraveyard { who, filter, count } => {
                self.each_puts_from_graveyard_effect(ctx, *who, filter, *count);
            }
            Effect::ForEachMovedController {
                verb,
                filter,
                effects,
            } => self.for_each_moved_controller_effect(ctx, *verb, filter, effects),
            Effect::ThosePlayersPutExiled { verb, filter } => {
                self.those_players_put_exiled_effect(ctx, *verb, filter);
            }
            Effect::SearchForEachMoved { .. } => self.search_for_each_moved_effect(ctx, effect),
            Effect::ForEachTargetController(effects) => {
                self.for_each_target_controller_effect(ctx, effects);
            }
            Effect::RepeatEach { times, effects } => self.repeat_each_effect(ctx, *times, effects),
            Effect::ForEachCouldnt(effects) => self.for_each_couldnt_effect(ctx, effects),
            Effect::PlayerRule { who, kind } => self.player_rule_effect(ctx, *who, *kind),
            Effect::CastBan { who, spells, until } => {
                self.cast_ban_effect(ctx, *who, spells, *until);
            }
            Effect::OneMoreSpell => {
                let p = ctx.controller;
                let n = self.tallied(crate::card::TurnEvent::Cast, p) + 1;
                self.cast_caps.push((p, n));
            }
            Effect::Rule(kind) => self.rule_effect(ctx, *kind),
            Effect::Tap { to } => self.tap_effect(ctx, *to),
            Effect::ExtraLandPlays(n) => self.extra_land_plays_effect(ctx, *n),
            Effect::SpellGainsForever(keywords) => self.spell_gains_forever_effect(ctx, *keywords),
            Effect::SpellUncounterable => self.spell_uncounterable_effect(ctx),
            Effect::TargetUncounterable(r) => self.target_uncounterable_effect(ctx, *r),
            Effect::SpellGains { what, keywords } => self.spell_gains_effect(ctx, *what, *keywords),
            Effect::SpellBloodthirst { what, n } => self.spell_bloodthirst_effect(ctx, *what, *n),
            Effect::SpellEntersWith { what, count, kind } => {
                self.spell_enters_with_effect(ctx, *what, *count, *kind);
            }
            Effect::SpellsThisTurn { .. } => self.spells_this_turn_effect(ctx, effect),
            Effect::SpellsMoreThisTurn { who, more, spells } => {
                self.spells_more_this_turn_effect(ctx, *who, *more, spells);
            }
            Effect::NextSpellUncounterable => {
                self.next_uncounterable |= 1 << ctx.controller.index().min(7);
            }
            Effect::NextSpellFree(f) => {
                self.next_spell_free
                    .push((ctx.controller, f.clone(), false));
            }
            Effect::SpellsFreeThisTurn(f) => {
                self.next_spell_free.push((ctx.controller, f.clone(), true));
            }
            Effect::OutsidePlayThisTurn => self.outside_plays.push(ctx.controller),
            Effect::NextSpellLess(n) => {
                let i = ctx.controller.index().min(3);
                self.next_spell_less[i] =
                    self.next_spell_less[i].saturating_add(u16::try_from(*n).unwrap_or(u16::MAX));
            }
            Effect::ExileSameName {
                what,
                player: Some(who),
                library,
                ..
            } => self.exile_same_name_from_player_effect(ctx, *what, *who, *library),
            Effect::ExileSameName { .. } => self.exile_same_name_effect(ctx, effect),
            Effect::BanChosenName { opponents, lands } => {
                self.ban_chosen_name_effect(ctx, *opponents, *lands);
            }
            Effect::BanOwnerName { what } => self.ban_owner_name_effect(ctx, *what),
            Effect::ExileChosenName {
                who,
                limit,
                per_hand,
            } => self.exile_chosen_name_effect(ctx, *who, *limit, *per_hand),
            Effect::TapOrUntap { to } => self.tap_or_untap_effect(ctx, *to),
            Effect::Untap { to } => self.untap_effect(ctx, *to),
            Effect::RemoveFromCombat { what } => self.remove_from_combat_effect(ctx, *what),
            Effect::BecomeBlocked { what } => self.become_blocked_effect(ctx, *what),
            Effect::Grant { keywords, to } => self.grant_effect(ctx, *keywords, *to),
            Effect::GrantShared {
                keywords,
                holders,
                graveyard,
                to,
            } => self.grant_shared_effect(ctx, *keywords, holders, *graveyard, *to),
            Effect::GainControl { of, forever } => self.gain_control_effect(ctx, *of, *forever),
            Effect::PumpVar {
                power,
                toughness,
                times,
                to,
            } => self.pump_var_effect(ctx, *power, *toughness, *times, *to),
            Effect::GrantAbility { ability, to, rule } => {
                self.grant_ability_effect(ctx, *ability, *to, *rule);
            }
            Effect::BlocksIfAble { blocker, attacker } => {
                self.blocks_if_able_effect(ctx, *blocker, *attacker);
            }
            Effect::CantBeRegenerated { to } => self.cant_be_regenerated_effect(ctx, *to),
            Effect::DamageUnpreventable => {
                if let Some(log) = &mut self.this_way {
                    log.unpreventable = true;
                }
            }
            Effect::ExcessToController => {
                if let Some(log) = &mut self.this_way {
                    log.excess_to_controller = true;
                }
            }
            Effect::AssignsNoCombatDamage { to, combat } => {
                self.assigns_no_combat_damage_effect(ctx, *to, *combat);
            }
            Effect::CantBlockThis { blocker, attacker } => {
                self.cant_block_this_effect(ctx, *blocker, *attacker);
            }
            Effect::SkipNext { who, what } => self.skip_next_effect(ctx, *who, *what),
            Effect::ExtraTurns {
                who,
                n,
                no_powerup,
                unpreventable,
            } => self.extra_turns_effect(ctx, *who, *n, *no_powerup, *unpreventable),
            Effect::AdditionalPhases {
                combats,
                main,
                main_phase,
            } => {
                self.additional_phases_effect(*combats, *main, *main_phase);
            }
            // The restriction is on the combat phase this resolution
            // added (at the front of the queue): kept with how many
            // queued phases come after it, which phases added later
            // (in front of it) don't change.
            Effect::AddedCombatAttackers(f) => {
                let after = self.extra_phases.len().saturating_sub(1);
                self.pending_combat_attackers.push((f.clone(), after));
            }
            Effect::ExtraSteps {
                step,
                n,
                after_phase,
                yours,
            } => self.extra_steps_effect(ctx, *step, *n, *after_phase, *yours),
            Effect::ChooseSkipThisTurn { who } => self.choose_skip_this_turn_effect(ctx, *who),
            Effect::SkipNextUntap { to, whose } => self.skip_next_untap_effect(ctx, *to, *whose),
            Effect::LoseLandTypes { to } => self.lose_land_types_effect(ctx, *to),
            Effect::CreatureTypes { to, all } => self.creature_types_effect(ctx, *to, *all),
            Effect::GrantFlashback {
                to,
                harmonize,
                free,
                embalm,
            } => self.grant_flashback_effect(ctx, *to, *harmonize, *free, *embalm),
            Effect::GrantGraveyardCast(filter)
            | Effect::GrantFlashbackAll(filter)
            | Effect::GrantGraveyardPlay(filter) => {
                self.grant_graveyard_cast_effect(ctx, filter, effect);
            }
            // CR 601.3: "Until end of turn, you may cast creature spells
            // from your graveyard by foraging ..." (Osteomancer Adept).
            Effect::GraveCastTurn { cards, rider } => {
                self.grave_turn_grants
                    .push((ctx.controller, cards.clone(), (**rider).clone()));
                self.bump();
            }
            // "Until end of turn, you may look at the top card of your
            // library any time, and you may play lands and cast spells from
            // the top of your library." (CR 601.3, 305.1).
            Effect::TopPermission(t) => {
                self.top_grants.push((ctx.controller, (**t).clone()));
                self.bump();
            }
            Effect::LoyaltyAnyTime(f) => {
                self.loyalty_any_time.push((ctx.controller, (**f).clone()));
            }
            Effect::LoyaltyTwice(f) => {
                self.loyalty_twice.push((ctx.controller, (**f).clone()));
            }
            Effect::LoyaltyAgain => self.loyalty_again_effect(ctx),
            Effect::SwitchPt { to } => self.switch_pt_effect(ctx, *to),
            Effect::PutFromHand { filter, tapped, .. }
                if filter.relation == crate::card::Relation::This =>
            {
                self.put_this_from_hand_effect(ctx, *tapped);
            }
            Effect::RevealHandOrTopPut { filter } => {
                self.reveal_hand_or_top_put_effect(ctx, filter);
            }
            Effect::PutFromHand {
                filter,
                tapped,
                graveyard,
                attach,
            } => self.put_from_hand_effect(ctx, filter, *tapped, *graveyard, *attach),
            Effect::Strip { keywords, to } => self.strip_effect(ctx, *keywords, *to),
            Effect::PutInLibrary {
                what,
                place: crate::card::LibraryPlace::Shuffle,
                by: Some(by),
            } => self.shuffles_into_library_effect(ctx, *by, *what),
            Effect::PutInLibrary { what, place, by } => {
                self.put_in_library_effect(ctx, *what, *place, by.is_some());
            }
            Effect::PutInGraveyard { what } => self.put_in_graveyard_effect(ctx, *what),
            Effect::CantBeTargeted { what, ban } => self.cant_be_targeted_effect(ctx, *what, *ban),
            Effect::PlayerChooses { who, filter } => self.player_chooses_effect(ctx, *who, filter),
            Effect::ChooseFor(spec) => self.choose_for(ctx, spec),
            Effect::Balance(kinds) => self.balance(kinds),
            Effect::PermanentPilesSacrifice { who } => {
                self.permanent_piles_sacrifice_effect(ctx, *who);
            }
            Effect::ThreePilesRandomSacrifice => self.three_piles_random_sacrifice(ctx.controller),
            Effect::Procedure { what, who } => self.procedure_effect(ctx, *what, *who),
            Effect::LookPayLifeEach { count, life } => {
                self.look_pay_life_each_effect(ctx, *count, *life);
            }
            Effect::SacrificeAllBut { who, keep } => {
                self.sacrifice_all_but_effect(ctx, *who, *keep);
            }
            Effect::ReshufflePermanents => self.reshuffle_permanents(ctx.controller),
            Effect::Trickery(n) => {
                if let Some(Target::Object(id)) = ctx.targets.get(usize::from(*n)).copied() {
                    self.trickery(id);
                }
            }
            Effect::PickTarget {
                first,
                by_controller,
                act,
                ..
            } => self.pick_target_effect(ctx, *first, *by_controller, *act),
            Effect::SacrificeInOrder { who, types } => {
                self.sacrifice_in_order_effect(ctx, *who, types);
            }
            Effect::SacrificeParts { who, parts } => {
                self.sacrifice_parts_effect(ctx, *who, parts);
            }
            Effect::SacrificeChosen { who, filter, .. }
            | Effect::ReturnChosen { who, filter, .. }
            | Effect::ExileChosen { who, filter, .. } => {
                self.sacrifice_chosen_effect(ctx, *who, filter, effect);
            }
            Effect::ExileLibrary { who, keep, face } => {
                self.exile_library_effect(ctx, *who, *keep, *face);
            }
            Effect::ExileFromHand { .. } => self.exile_from_hand_effect(ctx, effect),
            Effect::DrawDiscardDrawn { draw, discard } => {
                self.draw_discard_drawn_effect(ctx, *draw, *discard);
            }
            Effect::ExileFromGraveyardOrHand {
                who,
                filter,
                hand_only,
            } => self.exile_from_graveyard_or_hand_effect(ctx, *who, filter, *hand_only),
            Effect::RevealHand { who } => self.reveal_hand_effect(ctx, *who),
            Effect::ExileRandomFromHand { who } => self.exile_random_from_hand_effect(ctx, *who),
            Effect::RevealRandom { who } => self.reveal_random_effect(ctx, *who),
            Effect::Vote { options, words } => self.vote_effect(ctx, *options, words),
            Effect::VoteReturn { filter } => self.vote_return_effect(ctx, filter),
            Effect::FlipCoins { n, called } => self.flip_coins_effect(ctx, *n, *called),
            Effect::FlipUntilLose => self.flip_until_lose_effect(ctx),
            Effect::RevealRandomLandOrCast { who } => {
                self.reveal_random_land_or_cast_effect(ctx, *who);
            }
            Effect::ReorderGraveyard => self.reorder_graveyard_effect(ctx),
            Effect::SearchRandomOfDifferent { filter, n } => {
                self.search_random_of_different_effect(ctx, filter, *n);
            }
            Effect::FlipUntilLoseOrStop { tiers } => {
                self.flip_until_lose_or_stop_effect(ctx, tiers);
            }
            Effect::DestroyOnTails { to } => self.destroy_on_tails_effect(ctx, *to),
            Effect::ScrambleControl { of } => self.scramble_control_effect(ctx, *of),
            Effect::IfRolledAtLeast(n, then) => self.if_rolled_at_least_effect(ctx, *n, then),
            Effect::RandomGraveyardCard => self.random_graveyard_card_effect(ctx),
            Effect::SacrificeRandomUntilLand { who } => {
                self.sacrifice_random_until_land_effect(ctx, *who);
            }
            Effect::FlipDamageUntilHeads { with } => {
                self.flip_damage_until_heads_effect(ctx, *with);
            }
            Effect::LookExileRandom { look, exile } => {
                self.look_exile_random_effect(ctx, *look, *exile);
            }
            // Fall.
            Effect::RevealEachUnlessLife { count, life } => {
                self.reveal_each_unless_life(ctx, *count, *life);
            }
            Effect::RevealRandomDiscardNonland { who, count } => {
                self.reveal_random_discard_nonland_effect(ctx, *who, *count);
            }
            Effect::FlipCoin { won, lost, no_call } => {
                self.flip_coin_effect(ctx, won, lost, *no_call);
            }
            Effect::Clash { won } => self.clash_effect(ctx, won),
            Effect::RollDie {
                sides,
                modifier,
                rows,
            } => self.roll_die_effect(ctx, *sides, *modifier, rows),
            Effect::DiscardRandom { count, who } => self.discard_random_effect(ctx, *count, *who),
            Effect::DiscardChosen { .. } => self.discard_chosen_effect(ctx, effect),
            Effect::Sacrifice { what } => self.sacrifice_effect(ctx, *what),
            Effect::SacrificeBy { who, what } => self.sacrifice_by_effect(ctx, *who, *what),
            Effect::CreateToken {
                token,
                count,
                who,
                tapped,
                attached,
            } => self.create_token_effect(ctx, *token, *count, *who, *tapped, *attached),
            Effect::Attach { what, to } => self.attach_effect(ctx, *what, *to),
            Effect::ReattachSameController {
                what,
                auras_on,
                any_creature,
                any_permanent,
            } => {
                self.reattach_same_controller(ctx, *what, *auras_on, *any_creature, *any_permanent);
            }
            Effect::Unattach { what } => self.unattach_effect(ctx, *what),
            Effect::Animate { .. } => self.animate_effect(ctx, effect),
            Effect::Assimilated { to, borg } => self.assimilated_effect(ctx, *to, *borg),
            Effect::ChangeText {
                to,
                colors,
                lands,
                until_eot,
            } => self.change_text_effect(ctx, *to, *colors, *lands, *until_eot),
            Effect::BecomeColor {
                to,
                colors,
                indefinite,
                in_addition,
            } => self.become_color_effect(ctx, *to, *colors, *indefinite, *in_addition),
            Effect::TypeChange {
                to,
                add,
                types,
                supertype,
            } => self.type_change_effect(ctx, *to, *add, *types, *supertype),
            Effect::BecomeLandType {
                to,
                land,
                indefinite,
            } => self.become_land_type_effect(ctx, *to, *land, *indefinite),
            // CR 608.2d: chosen as the effect resolves, for what follows.
            Effect::Choose(kind) => {
                let def = self.source_def(ctx);
                ctx.chosen = self.choose_kind(ctx.controller, *kind, def);
            }
            Effect::ChooseBy { who, kind } => self.choose_by_effect(ctx, *who, *kind),
            Effect::FromOutside {
                reveal,
                keep,
                legendary_creature,
                library,
            } => self.bring_from_outside(ctx, *reveal, *keep, *legendary_creature, *library),
            Effect::WishCard { filter, exile, top } => {
                self.wish_card(ctx, filter.as_deref(), *exile, *top);
            }
            Effect::ChooseKept(kind) => self.choose_kept_effect(ctx, *kind),
            Effect::HexproofFromChosen { to, abilities } => {
                self.hexproof_from_chosen_effect(ctx, *to, *abilities);
            }
            Effect::ProtectionFromTypeOfChoice { to, abilities } => {
                self.protection_from_type_of_choice_effect(ctx, *to, *abilities);
            }
            Effect::ProtectionOfControllersChoice { to } => {
                self.protection_of_controllers_choice_effect(ctx, *to);
            }
            Effect::ProtectionFromChosen { to } => self.protection_from_chosen_effect(ctx, *to),
            Effect::BecomeChosen { to, indefinite, .. } => {
                self.become_chosen_effect(ctx, *to, *indefinite);
            }
            Effect::OfChoice {
                to,
                kind,
                protection,
                in_addition,
            } => self.of_choice_effect(ctx, *to, *kind, *protection, *in_addition),
            Effect::IfCondition(cond, inner) => self.if_condition_effect(ctx, *cond, inner),
            Effect::IfThisWay { cond, then } => self.if_this_way_effect(ctx, cond, then),
            Effect::WithX { n, then } => self.with_x_effect(ctx, *n, then),
            Effect::FixAmount { n, then } => self.fix_amount_effect(ctx, *n, then),
            Effect::IfExcessDamage(then) => self.if_excess_damage_effect(ctx, then),
            Effect::IfAny { conds, then } => self.if_any_effect(ctx, conds, then),
            Effect::ChooseAct {
                act,
                filter,
                count,
                up_to,
            } => self.choose_act_effect(ctx, *act, filter, *count, *up_to),
            Effect::OneOf(options) => self.one_of_effect(ctx, options),
            Effect::DiscardUnless { who, count, filter } => {
                self.discard_unless_effect(ctx, *who, *count, filter);
            }
            Effect::DiscardAll { who, filter, one } => {
                self.discard_all_effect(ctx, *who, filter.as_ref(), *one);
            }
            Effect::IfTarget {
                n,
                filter,
                then,
                negated,
                last_known,
            } => self.if_target_effect(ctx, *n, filter, then, *negated, *last_known),
            Effect::Instead { cond, base, alt } => self.instead_effect(ctx, cond, base, alt),
            Effect::IfKicked(inner) => self.if_kicked_effect(ctx, inner),
            Effect::SetBasePt {
                to,
                power,
                toughness,
            } => self.set_base_pt_effect(ctx, *to, *power, *toughness),
            Effect::LoseSubtype { to, subtype } => self.lose_subtype_effect(ctx, *to, *subtype),
            Effect::SetBaseToughness { to, n } => self.set_base_toughness_effect(ctx, *to, *n),
            Effect::SetBasePower { to, n } => self.set_base_power_effect(ctx, *to, *n),
            Effect::SetBasePtVar { to, n } => self.set_base_pt_var_effect(ctx, *to, *n),
            Effect::YouMay(inner) => self.you_may_effect(ctx, inner),
            Effect::PlayerMay {
                who,
                effects,
                have_you,
            } => self.player_may_effect(ctx, *who, effects, *have_you),
            Effect::PlayerDoes { who, effects } => self.player_does_effect(ctx, *who, effects),
            Effect::AnyPlayerMay {
                opponents,
                effects,
                have_you,
            } => self.any_player_may_effect(ctx, *opponents, effects, *have_you),
            Effect::Waterbend(mana) => self.waterbend_effect(ctx, mana, effect),
            Effect::Pay {
                mana,
                any_times: true,
                max_times,
                ..
            } => self.pay_any_times_effect(ctx, mana, *max_times),
            Effect::Pay {
                life_count: Some(n),
                ..
            } => self.pay_life_count_effect(ctx, *n),
            Effect::Pay {
                mana,
                life,
                max_times,
                ..
            } => self.pay_effect(ctx, mana, *life, *max_times),
            Effect::UnlessYou { act, effects } => self.unless_you_effect(ctx, act, effects),
            Effect::Otherwise(inner) => self.otherwise_effect(ctx, inner),
            Effect::IfYouDo(inner) => self.if_you_do_effect(ctx, inner),
            Effect::IfYouDoOr(cond, inner) => self.if_you_do_or_effect(ctx, *cond, inner),
            Effect::OnExiledReturn(ability) => self.on_exiled_return_effect(ctx, *ability),
            Effect::Reflexive(ability) => {
                for _ in 0..ctx.each_put.max(1) {
                    self.reflexive_effect(ctx, *ability, None);
                }
            }
            Effect::ReflexiveTokens {
                ability,
                token,
                each,
            } => self.reflexive_tokens_effect(ctx, *ability, *token, *each),
            Effect::OpponentChoosesGraveyardRepeat { who, mana } => {
                self.opponent_chooses_graveyard_repeat_effect(ctx, *who, mana);
            }
            Effect::BounceEachUnlessPays { what, mana } => {
                self.bounce_each_unless_pays_effect(ctx, *what, mana);
            }
            Effect::UnlessPays { .. } | Effect::UnlessPaysCost { .. } if ctx.echo_free => {
                self.free_echo_effect(ctx, effect);
            }
            Effect::UnlessPays { .. } => self.unless_pays_effect(ctx, effect),
            Effect::UnlessPaysCost {
                payer,
                alts,
                effects,
            } => self.unless_pays_cost_effect(ctx, *payer, alts, effects),
            Effect::UnlessSacrifices { .. } => self.unless_sacrifices_effect(ctx, effect),
            Effect::MayOr {
                who,
                sacrifice,
                discard,
            } => self.may_or_effect(ctx, *who, sacrifice.as_ref(), *discard),
            Effect::Champion(filter) => self.champion_effect(ctx, filter),
            Effect::ExileHaunting => self.exile_haunting_effect(ctx),
            Effect::Delayed {
                ability,
                about,
                this_turn,
                watch_source,
            } => self.delayed_effect(ctx, *ability, *about, *this_turn, *watch_source),
            Effect::Exile { what } => self.exile_effect(ctx, &[*what]),
            Effect::ExileUntilHost { what, host } => {
                self.exile_until_host_effect(ctx, *what, *host);
            }
            Effect::ExileLinked { what, until } => {
                self.exile_linked_effect(ctx, &[*what], *until);
            }
            Effect::ReturnToBattlefield { .. } => self.return_to_battlefield_effect(ctx, effect),
            Effect::BecomeCopy {
                of,
                except,
                who,
                until,
            } => self.become_copy_effect(ctx, *of, *except, *who, *until),
            Effect::AddEnergy { count, who } => self.add_energy_effect(ctx, *count, *who),
            Effect::PayEnergy(crate::card::PAY_ANY_ENERGY) => self.pay_any_energy_effect(ctx),
            Effect::PayAnyLife => self.pay_any_life_effect(ctx),
            Effect::PayEnergyCount(count) => self.pay_energy_count_effect(ctx, *count),
            Effect::PayEnergy(n) => self.pay_energy_effect(ctx, *n),
            Effect::AddPoison { count, who, rad } => {
                self.add_poison_effect(ctx, *count, *who, *rad);
            }
            Effect::Proliferate { times } => self.proliferate_effect(ctx, *times),
            Effect::BecomeStage { stage, case } => {
                self.become_stage(ctx.source, *stage, *case);
            }
            Effect::BecomeMonarch { who } => self.become_monarch_effect(ctx, *who),
            Effect::TakeInitiative { who } => self.take_initiative_effect(ctx, *who),
            Effect::Venture { undercity } => self.venture(ctx.controller, *undercity),
            Effect::RingTempts => self.ring_tempts(ctx.controller),
            Effect::IncreaseSpeed => self.increase_speed(ctx.controller),
            Effect::Ascend => {
                self.ascend(ctx.controller);
            }
            Effect::UntilYourNextTurn { to, parts } => {
                self.until_your_next_turn_effect(ctx, *to, parts);
            }
            Effect::Lasting { lasting, effects } => self.apply_lasting(ctx, *lasting, effects),
            Effect::Repeat {
                extra,
                effects,
                exact,
            } => self.apply_repeat(ctx, *extra, effects, *exact),
            Effect::RepeatProcessWhile(effects) => self.apply_repeat_while(ctx, effects),
            Effect::RepeatProcessAgain { once } => {
                if let Some(log) = &mut self.this_way {
                    log.repeat_asked = Some(*once);
                }
            }
            Effect::CopySpell => self.copy_spell_effect(ctx),
            Effect::CopySpells {
                what,
                times,
                new_targets,
                except,
                gains,
            } => self.copy_spells(ctx, *what, *times, *new_targets, *except, *gains),
            Effect::CopyForEachTarget { among, one } => {
                self.copy_for_each_target(ctx, *among, *one);
            }
            Effect::FaceDownSpellsLess(n) => {
                let i = ctx.controller.index().min(3);
                let less = &mut self.turn_log.face_down_less[i];
                *less = less.saturating_add(u8::try_from(*n).unwrap_or(u8::MAX));
            }
            Effect::TurnFaceUp { what } => self.turn_face_up_effect(ctx, *what),
            Effect::TurnFaceDown { what } => self.turn_face_down_effect(ctx, *what),
            Effect::FlickerWith { also } => self.flicker_with_effect(ctx, also),
            Effect::ReturnFaceDownTurnUp { what } => {
                self.return_face_down_turn_up_effect(ctx, *what);
            }
            Effect::ReturnFaceDown {
                what,
                yours,
                either,
            } => self.return_face_down_effect(ctx, *what, *yours, *either),
            Effect::RevealFaceDown { what } => self.reveal_face_down_effect(ctx, *what),
            Effect::LookAtFaceDown { what } => self.look_at_face_down_effect(ctx, *what),
            Effect::LookAtPlayer { who } => self.look_at_player_effect(ctx, *who),
            Effect::Goad { what } => self.goad_effect(ctx, *what),
            Effect::AttackDemand { who, aim, span } => {
                self.attack_demand_effect(ctx, *who, *aim, *span);
            }
            Effect::ExileOnLeave {
                what,
                granted,
                turn,
            } => {
                self.exile_on_leave_effect(ctx, *what, *granted, *turn);
            }
            Effect::PunishEach { life, unless } => self.punish_each(ctx, *life, unless.as_ref()),
            Effect::DrawCastOne { count } => self.draw_cast_one(ctx, *count),
            Effect::CastAmong { .. } => self.cast_among_effect(ctx, effect),
            Effect::ExileUntilTotal { who, total } => self.exile_until_total(ctx, *who, *total),
            Effect::CastFree { .. } => self.cast_free_effect(ctx, effect),
            Effect::Hideaway { count, .. } => self.hideaway(ctx, *count),
            Effect::RevealPutCreature { count, counters } => {
                self.reveal_put_creature(ctx, *count, *counters);
            }
            Effect::PhaseOut { what } => self.phase_out_effect(ctx, *what),
            Effect::AddCounterByType {
                to,
                creature,
                other,
            } => self.add_counter_by_type_effect(ctx, *to, *creature, *other),
            Effect::NoPhaseIn => self.no_phase_in_effect(ctx),
            Effect::Explore { what, times } => self.explore_effect(ctx, *what, *times),
            Effect::Endure { what, count, token } => self.endure_effect(ctx, *what, *count, *token),
            Effect::Amass { count, token } => self.amass_effect(ctx, *count, *token),
            Effect::EmpowerJace { count, token } => self.empower_jace_effect(ctx, *count, *token),
            // Modes resolve through the chosen mode (`effects_of`); CR
            // 903.4f: the game has no commanders, so no mana.
            // `Effect::RollAgain` is read by the `Effect::RollDie` above.
            Effect::Modes(_) | Effect::AddManaCommander { .. } | Effect::RollAgain => {}
            Effect::LookAtTop {
                count,
                who,
                looker,
                reorder,
            } => {
                self.look_at_top_effect(ctx, *count, *who, *looker, *reorder);
            }
            Effect::TopToBottom { count, reveal } => {
                self.top_to_bottom_effect(ctx, *count, *reveal);
            }
            Effect::RevealTop { who, look } => self.reveal_top_effect(ctx, *who, *look),
            Effect::ExileUntilCard { who, filter } => {
                self.exile_until_card_effect(ctx, *who, filter);
            }
            Effect::MayPlayCard { .. } => self.may_play_card_effect(ctx, effect),
            Effect::RevealUntil { who, filter, count } => {
                self.reveal_until_effect(ctx, *who, filter, *count);
            }
            Effect::IfCard {
                filter,
                negated,
                shares_type,
                revealed,
                then,
            } => self.if_card_effect(ctx, filter, *negated, *shares_type, *revealed, then),
            Effect::PutCard { what, to, random } => self.put_card(ctx, *what, *to, *random),
            Effect::RevealCard => self.reveal_card_effect(ctx),
            Effect::DrawReveal => self.draw_reveal_effect(ctx),
            Effect::MoveCounters {
                from,
                to,
                kind,
                count,
            } => self.move_counters(ctx, *from, *to, *kind, *count),
            Effect::ShuffleLibrary { who } => self.shuffle_library_effect(ctx, *who),
            Effect::EpicCopy => self.epic_copy(ctx.source),
            Effect::CastParadigmCopy => self.cast_paradigm_copy_effect(ctx),
            Effect::CastCipherCopy => self.cast_cipher_copy_effect(ctx),
            Effect::CastCopy {
                what,
                free,
                among,
                times,
            } => self.cast_copy(ctx, *what, *free, *among, *times),
            Effect::CastExiled(kind) => self.cast_exiled_effect(ctx, *kind),
            Effect::SuspendTick => self.suspend_tick_effect(ctx),
            Effect::Cascade => self.cascade(ctx, None),
            Effect::Ripple => self.ripple(ctx),
            Effect::Discover(n) => self.discover_effect(ctx, *n),
            Effect::Exploit => self.exploit(ctx),
            Effect::MoveSourceCounters { to } => self.move_source_counters_effect(ctx, *to),
            Effect::Soulbond { triggering } => self.soulbond(ctx, *triggering),
            Effect::CumulativeUpkeep(cost) => self.cumulative_upkeep_effect(ctx, cost),
            Effect::CumulativeUpkeepCost(cost) => self.cumulative_upkeep_cost_effect(ctx, cost),
            Effect::CumulativeUpkeepDo(effects) => self.cumulative_upkeep_do_effect(ctx, effects),
            Effect::Adapt(n) => self.adapt_effect(ctx, *n),
            Effect::Bolster(n) => {
                let n = self.eval_num(*n, ctx);
                self.bolster(ctx, n);
            }
            Effect::Populate => self.populate(ctx),
            Effect::Harness => self.harness_effect(ctx),
            Effect::ExchangeControl { a, b } => self.exchange_control_effect(ctx, *a, *b),
            Effect::TokenPtX(n) => {
                let x = u8::try_from(self.eval_num(*n, ctx)).unwrap_or(u8::MAX);
                self.token_pt = Some(self.token_size(crate::state::CreatedSize::X(x)));
            }
            Effect::TokenPt { power, toughness } => {
                let clamp =
                    |n: i32| i16::try_from(n).unwrap_or(if n < 0 { i16::MIN } else { i16::MAX });
                let size = crate::state::CreatedSize::Pt(
                    clamp(self.eval_base_pt(*power, ctx)),
                    clamp(self.eval_base_pt(*toughness, ctx)),
                );
                self.token_pt = Some(self.token_size(size));
            }
            Effect::ExchangeLife { with } => self.exchange_life_effect(ctx, *with),
            Effect::ExchangeLifePt {
                who,
                with,
                toughness,
            } => self.exchange_life_pt_effect(ctx, *who, *with, *toughness),
            Effect::ExchangeLifeBetween { who } => self.exchange_life_between_effect(ctx, *who),
            Effect::CantAttackThisTurn { who } => self.cant_attack_this_turn_effect(ctx, *who),
            Effect::CantAttackYouThisTurn { who } => {
                self.cant_attack_you_this_turn_effect(ctx, *who);
            }
            Effect::CantAttackYouUntilYourNextTurn => {
                if !self.attack_you_bans.contains(&ctx.controller) {
                    self.attack_you_bans.push(ctx.controller);
                }
            }
            Effect::ChooseBlocks {
                combat_only,
                must_block,
            } => self.choose_blocks_effect(ctx, *combat_only, *must_block),
            Effect::ChooseAttackers => self.choose_attackers_effect(ctx),
            Effect::AttackTaxUntilYourNextTurn(generic) => {
                self.attack_tax_until_your_next_turn_effect(ctx, *generic);
            }
            Effect::OpponentsCastFromHandOnly => {
                if !self.hand_only_casts.contains(&ctx.controller) {
                    self.hand_only_casts.push(ctx.controller);
                }
            }
            Effect::ControlPlayer {
                who,
                combat_only,
                then_extra,
                ..
            } => self.control_player_effect(ctx, *who, *combat_only, *then_extra),
            Effect::RestartGame => self.restart_game_effect(ctx),
            Effect::CrossReveal { who } => self.cross_reveal_effect(ctx, *who),
            Effect::GiveControl { of, to, to_owners } => {
                self.give_control_effect(ctx, *of, *to, *to_owners);
            }
            Effect::EndTurn => self.end_turn_effect(),
            Effect::Incubate {
                count,
                token,
                times,
            } => self.incubate_effect(ctx, *count, *token, *times),
            Effect::Fabricate { count, token } => self.fabricate(ctx, *count, *token),
            Effect::EntersWith { kind, count } => self.enters_with_effect(ctx, *kind, *count),
            Effect::BecomeRenowned => self.become_renowned_effect(ctx),
            Effect::Exert => self.exert_effect(ctx),
            Effect::BecomePrepared { what, on } => self.become_prepared_effect(ctx, *what, *on),
            Effect::BecomePlotted { what } => self.become_plotted_effect(ctx, *what),
            Effect::Door { what, own, lock } => self.door_effect(ctx, *what, *own, *lock),
            Effect::ExileWithCounter {
                what,
                kind,
                on_resolve,
            } => self.exile_with_counter_effect(ctx, *what, *kind, *on_resolve),
            Effect::ExileOnResolve { what, then } => {
                self.exile_on_resolve_effect(ctx, *what, *then);
            }
            Effect::RevealDrawOrPay { life } => self.reveal_draw_or_pay_effect(ctx, *life),
            Effect::PlotOnResolve { what } => self.plot_on_resolve_effect(ctx, *what),
            Effect::Suspect { what, on } => self.suspect_effect(ctx, *what, *on),
            Effect::BlightBy { who, n } => self.blight_by_effect(ctx, *who, *n),
            Effect::DoublePt {
                to,
                toughness,
                toughness_only,
                triple,
            } => self.double_pt_effect(ctx, *to, *toughness, *toughness_only, *triple),
            Effect::DoubleCounters {
                kind: Some(CounterKind::Any),
                to,
            } => self.double_each_counter_kind_effect(ctx, *to),
            Effect::DoubleCounters { kind, to } => self.double_counters_effect(ctx, *kind, *to),
            Effect::ChooseExiledCard { counter } => self.choose_exiled_card_effect(ctx, *counter),
            Effect::ChooseExiledThisWay { filter } => {
                self.choose_exiled_this_way_effect(ctx, filter);
            }
            Effect::ChooseExiledPlay { filter } => self.choose_exiled_play_effect(ctx, filter),
            Effect::NoMaxHandSize {
                who,
                until_next_turn,
            } => self.no_max_hand_size_effect(ctx, *who, *until_next_turn),
            Effect::NoMaxHandSizeWhileControlled => {
                // CR 611.2b: nothing if the source has already left.
                let (src, p) = (ctx.source, ctx.controller);
                if self
                    .objects
                    .get(src)
                    .is_some_and(|o| o.zone == Zone::Battlefield && o.controller == p)
                {
                    let at = self.tick();
                    self.player_mut(p)
                        .hand_size_effects
                        .push((at, crate::state::HandSizeEffect::NoneWhile(src)));
                }
            }
            Effect::ReduceMaxHandSize { by } => self.reduce_max_hand_size_effect(ctx, *by),
            Effect::LifeBecomesHalfStarting { who } => {
                self.life_becomes_half_starting_effect(ctx, *who);
            }
            Effect::LifeBecomes { who, to } => self.life_becomes_effect(ctx, *who, *to),
            Effect::WinGame { who } => self.win_game_effect(ctx, *who),
            Effect::DoubleLife { who } => self.double_life_effect(ctx, *who),
            Effect::SpendOnly {
                effects,
                restriction,
            } => self.spend_only_effect(ctx, effects, restriction),
            Effect::SpendRider {
                effects,
                spells,
                ability,
            } => self.spend_rider_effect(ctx, effects, spells, *ability),
            Effect::KeepMana(inner) => self.keep_mana_effect(ctx, inner),
            Effect::KeepRedManaThisTurn => {
                self.player_mut(ctx.controller).keep_red_turn = true;
            }
            Effect::Firebend(n) => self.firebend_effect(ctx, *n),
            Effect::GraveyardToHand {
                filter,
                each_player,
            } => self.graveyard_to_hand_effect(ctx, filter, *each_player),
            Effect::GraveyardToBattlefield { .. } => {
                self.graveyard_to_battlefield_effect(ctx, effect);
            }
            Effect::CloakTop { of } => self.cloak_top_effect(ctx, *of),
            Effect::Cloak { from } => self.cloak(ctx, *from),
            Effect::ExilePile { .. } => self.exile_pile_effect(ctx, effect),
            Effect::Airbend { what } => self.airbend_effect(ctx, *what),
            Effect::Recruit { token } => self.recruit_effect(ctx, *token),
            Effect::Earthbend { count, to } => self.earthbend_effect(ctx, *count, *to),
            Effect::Monstrosity(n) => self.monstrosity_effect(ctx, *n),
            Effect::ConniveN { what, n } => self.connive_n_effect(ctx, *what, *n),
            Effect::Connive { what } => self.connive_effect(ctx, *what),
            Effect::Dig { .. } => self.dig_effect(ctx, effect),
            Effect::DigSplit {
                count,
                of,
                reveal,
                opponent,
                piles,
                rest,
                alternate,
            } => self.dig_split(
                ctx, *count, *of, *reveal, *opponent, piles, *rest, *alternate,
            ),
            Effect::Piles { .. } => self.piles_effect(ctx, effect),
            Effect::MayCastThisFromExile => self.may_cast_this_from_exile_effect(ctx),
            Effect::WarpExile => self.warp_exile_effect(ctx),
            Effect::ExilePlayable { .. } => self.exile_playable_effect(ctx, effect),
            Effect::ExileHandOrTarget { who, filter, or } => {
                self.exile_hand_or_target_effect(ctx, *who, filter.as_ref(), *or);
            }
            Effect::ChooseLinked(f) => self.choose_linked_effect(ctx, f),
            Effect::PlayOneExiledWith => self.play_one_exiled_with_effect(ctx),
            Effect::Manifest => self.manifest_effect(ctx),
            Effect::ManifestTop(n) => {
                for _ in 0..*n {
                    self.apply_effect(ctx, &Effect::Manifest);
                }
            }
            Effect::Blight(n) => self.blight_effect(ctx, *n),
            Effect::CollectEvidence(crate::card::COLLECT_EVIDENCE_X) => {
                self.collect_evidence_x_effect(ctx);
            }
            Effect::CollectEvidence(n) => {
                ctx.did = self.collect_evidence(ctx.controller, *n, ctx.source);
            }
            Effect::BecomeAura => self.become_aura_effect(ctx),
            Effect::ReturnAsAura { template, .. } => self.return_as_aura_effect(ctx, *template),
            Effect::BecomeLicid { to, pay } => self.become_licid_effect(ctx, *to, pay),
            Effect::Forage => self.forage_effect(ctx),
            Effect::ReturnTransformed => self.return_transformed_effect(ctx),
            Effect::DreadCardToHand => self.dread_card_to_hand_effect(ctx),
            Effect::ManifestDread => {
                if let Some(new) = self.manifest_dread(ctx.controller) {
                    ctx.created = Some(new);
                }
            }
            Effect::ManifestOneOfTopTwo => self.manifest_one_of_top_two_effect(ctx),
            Effect::Behold(b) => self.behold_effect(ctx, b),
            Effect::ReduceSpeed { who } => self.reduce_speed_effect(ctx, *who),
            Effect::GaveGift => self.emit(Event::GaveGift {
                player: ctx.controller,
            }),
            Effect::ManifestDreadTimes { count } => self.manifest_dread_times_effect(ctx, *count),
            Effect::ManifestDreadBy { who } => self.manifest_dread_by_effect(ctx, *who),
            Effect::ClearEcho => self.clear_echo_effect(ctx),
            Effect::BecomeSaddled => self.become_saddled_effect(ctx),
            Effect::BecomeSaddledTarget { what } => self.become_saddled_target_effect(ctx, *what),
            Effect::CreatedBlock { what } | Effect::EnteredBlock { what } => {
                self.created_block_effect(ctx, *what, effect);
            }
            Effect::CreatedAttack
            | Effect::EnteredAttack
            | Effect::CreatedAttackOpponent
            | Effect::EnteredAttackOpponent => {
                self.created_attack_effect(ctx, effect);
            }
            Effect::EnterAttacking => self.enter_attacking_effect(ctx),
            Effect::CreateTokenCopy { .. } => self.create_token_copy_effect(ctx, effect),
        }
    }

    /// CR 303.4f: an Aura put onto the battlefield other than by
    /// resolving is attached to an object or player `chooser` chooses that
    /// it could enchant: `Ok(Some(host))`; `Ok(None)` for a card that isn't
    /// an Aura; `Err(())` when there is nothing to enchant (it stays where
    /// it is, CR 303.4g).
    pub(super) fn aura_host_for(
        &mut self,
        card: ObjId,
        chooser: PlayerId,
    ) -> Result<Option<Target>, ()> {
        self.aura_host_among(card, chooser, false)
    }

    /// `aura_host_for`, with `creatures_only` ("Only creatures can be
    /// enchanted this way.", Retether) offering only creatures.
    pub(super) fn aura_host_among(
        &mut self,
        card: ObjId,
        chooser: PlayerId,
        creatures_only: bool,
    ) -> Result<Option<Target>, ()> {
        let Some(spec) = self.pool.get(self.objects[card].def).enchant() else {
            return Ok(None);
        };
        // "a token that's a copy of that permanent attached to that
        // creature": there or nowhere.
        if let Some(h) = self.rare.as_ref().and_then(|r| r.token_host) {
            let host = Target::Object(h);
            return if self.aura_hosts(card, spec, chooser).contains(&host) {
                Ok(Some(host))
            } else {
                Err(())
            };
        }
        let options: Vec<Choice> =
            if creatures_only && matches!(spec, TargetSpec::Player | TargetSpec::Opponent) {
                Vec::new()
            } else {
                self.aura_hosts(card, spec, chooser)
                    .into_iter()
                    .filter(|t| {
                        !creatures_only
                            || matches!(t, Target::Object(h) if self.is_creature_on_battlefield(*h))
                    })
                    .map(Choice::Target)
                    .collect()
            };
        if options.is_empty() {
            return Err(());
        }
        let k = self.choose_mid(chooser, DecisionKind::ChooseCard, options.clone());
        match options[k] {
            Choice::Target(t) => Ok(Some(t)),
            _ => Ok(None),
        }
    }

    /// The objects or players the Aura `card`, entering under `p`'s control
    /// with the enchant ability `spec`, could enchant (CR 303.4f, 702.5d,
    /// 702.16c).
    fn aura_hosts(&self, card: ObjId, spec: TargetSpec, p: PlayerId) -> Vec<Target> {
        if matches!(spec, TargetSpec::Player | TargetSpec::Opponent) {
            return self
                .players_in_game()
                .filter(|q| spec == TargetSpec::Player || *q != p)
                .filter(|q| !self.player_shielded_from_aura(*q, card, p))
                .map(Target::Player)
                .collect();
        }
        // Not a permanent entering at the same time (CR 303.4f: one on
        // the battlefield; Living End returning an Aura with creatures).
        let together = self.entering_together();
        self.aura_places(spec)
            .into_iter()
            .filter(|h| self.could_enchant(card, spec, *h, p))
            .filter(|h| !together || !self.entered_together(*h))
            .map(Target::Object)
            .collect()
    }

    /// `Effect::MoveCounters` (CR 122.5).
    #[allow(clippy::too_many_lines)] // all, X, any number, one kind at a time
    fn move_counters(
        &mut self,
        ctx: &EffectCtx,
        from: Recipient,
        to: Recipient,
        kind: Option<CounterKind>,
        count: Option<u32>,
    ) {
        let on_battlefield = |st: &GameState, t: Target| match t {
            Target::Object(id) => st
                .objects
                .get(id)
                .is_some_and(|o| o.zone == Zone::Battlefield)
                .then_some(id),
            Target::Player(_) => None,
        };
        let dest: Vec<ObjId> = self
            .recipients(ctx, to)
            .into_iter()
            .filter_map(|t| on_battlefield(self, t))
            .collect();
        let srcs: Vec<ObjId> = self
            .recipients(ctx, from)
            .into_iter()
            .filter_map(|t| on_battlefield(self, t))
            .collect();
        // "move any number of +1/+1 counters from other permanents you
        // control onto this creature" (Aetherborn Marauder): from each
        // permanent of a group in turn, the destination left out.
        // CR 122.5: a counter can't be moved from an object onto itself;
        // none is removed or put (Simic Fluxmage targeting itself).
        if !srcs.is_empty() {
            for id in srcs {
                if !dest.contains(&id) {
                    self.move_counters_from(ctx, Some(id), &dest, kind, count, from);
                }
            }
            return;
        }
        self.move_counters_from(ctx, None, &dest, kind, count, from);
    }

    /// One source's part of `Effect::MoveCounters`.
    fn move_counters_from(
        &mut self,
        ctx: &EffectCtx,
        src: Option<ObjId>,
        dest: &[ObjId],
        kind: Option<CounterKind>,
        count: Option<u32>,
        from: Recipient,
    ) {
        let counters = match src {
            Some(id) => self.objects[id].counters.clone(),
            // "put its counters on ...": as the source last existed.
            // One that left before the ability resolved has none to move
            // (the ruling for The Ozolith).
            None if from == Recipient::Source && !ctx.source_left => {
                match self.lki.get(&ctx.source) {
                    Some(l) => l.object.counters.clone(),
                    None => return,
                }
            }
            // "Whenever another creature you control dies, ... put its
            // counters on this creature": as that creature last existed.
            None if from == Recipient::TriggeringObject => {
                match ctx.trigger_obj.and_then(|o| self.lki.get(&o)) {
                    Some(l) => l.object.counters.clone(),
                    None => return,
                }
            }
            None => return,
        };
        if dest.is_empty() {
            return;
        }
        // "Move any number of +1/+1 counters": how many, chosen now (most
        // first, so the engine's default moves them all).
        let count = if count == Some(crate::card::MOVE_ANY_NUMBER) {
            let have: u32 = counters
                .iter()
                .filter(|(k, _)| kind.is_none_or(|x| x == *k))
                .map(|(_, n)| *n)
                .sum();
            if have == 0 {
                return;
            }
            let options: Vec<Choice> = (0..=have).rev().map(Choice::X).collect();
            let k = self.choose_mid(
                ctx.controller,
                DecisionKind::ChooseX { spell: ctx.source },
                options,
            );
            Some(have.saturating_sub(u32::try_from(k).unwrap_or(0)))
        } else if count == Some(crate::card::MOVE_X) {
            Some(ctx.x)
        } else {
            count
        };
        // "Move a counter from target creature onto a second target
        // creature" (Leech Bonder): a kind at a time, the controller's
        // choice among those on it.
        if kind.is_none()
            && let (Some(n), Some(id)) = (count, src)
            && count != Some(crate::card::MOVE_X)
        {
            let def = self.objects[id].def;
            for _ in 0..n {
                let kinds: SmallVec<[CounterKind; 4]> = self.objects[id]
                    .counters
                    .iter()
                    .filter(|(_, n)| *n > 0)
                    .map(|(k, _)| *k)
                    .collect();
                let i = match kinds.len() {
                    0 => break,
                    1 => 0,
                    m => {
                        let labels = kinds
                            .iter()
                            .map(|k| format!("move a {}", crate::decision::counter_label(*k)))
                            .collect();
                        self.choose_mid_labeled(
                            ctx.controller,
                            DecisionKind::ChooseOption { def },
                            (0..m).map(Choice::Mode).collect(),
                            labels,
                        )
                    }
                };
                let k = kinds[i.min(kinds.len() - 1)];
                if self.put_moved_counters(dest, k, 1) {
                    self.remove_counters(id, k, 1);
                }
            }
            return;
        }
        let mut left = count.unwrap_or(u32::MAX);
        for (k, n) in counters {
            if kind.is_some_and(|x| x != k) {
                continue;
            }
            let m = n.min(left);
            if m == 0 {
                continue;
            }
            left -= m;
            if self.put_moved_counters(dest, k, m)
                && let Some(id) = src
            {
                self.remove_counters(id, k, m);
            }
        }
    }

    /// Put `n` moved counters of `kind` on each of `dest`; whether any
    /// took them. CR 122.5: a counter that can't be put where it is moved
    /// to isn't removed from where it was (The Ozolith onto Tatterkite).
    fn put_moved_counters(&mut self, dest: &[ObjId], kind: CounterKind, n: u32) -> bool {
        let mut took = false;
        for d in dest {
            let before = self.objects.get(*d).map_or(0, |o| o.counters(kind));
            self.add_counters(*d, kind, n);
            took |= self.objects.get(*d).map_or(0, |o| o.counters(kind)) > before;
        }
        took
    }

    /// Every player but `p` no longer knows which of `cards` is where in a
    /// library (`scry_order_top`).
    pub(in crate::engine) fn known_only_to(&mut self, p: PlayerId, cards: &[ObjId]) {
        for id in cards {
            if let Some(o) = self.objects.get_mut(*id) {
                o.revealed &= 1 << p.index().min(7);
            }
        }
    }

    /// `Effect::DigSplit`: the top `count` cards of a library, one to each
    /// pile in turn, then the rest.
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    fn dig_split(
        &mut self,
        ctx: &mut EffectCtx,
        count: crate::card::Num,
        of: crate::card::Recipient,
        reveal: bool,
        opponent: bool,
        piles: &[crate::card::SplitDest],
        rest: Option<crate::card::SplitDest>,
        alternate: bool,
    ) {
        use crate::card::SplitDest;
        let Some(Target::Player(owner)) = self.recipients(ctx, of).first().copied() else {
            return;
        };
        let n = self.eval_num(count, ctx) as usize;
        let mut left: Vec<ObjId> = self
            .player(owner)
            .library
            .iter()
            .rev()
            .take(n)
            .copied()
            .collect();
        let chooser = if opponent {
            self.opponent(ctx.controller)
        } else {
            ctx.controller
        };
        // "Then choose an opponent. They put one on the bottom of your
        // library." (Memories Returning): every other pick is theirs.
        // (Two players: the opponent is the one chosen.)
        let other = alternate.then(|| self.opponent(ctx.controller));
        let bits = 1u8 << ctx.controller.index().min(7);
        for id in &left {
            if reveal {
                self.reveal_in_library(*id);
            } else {
                self.objects[*id].revealed |= bits;
            }
        }
        // Another player who had seen them no longer knows which one stays
        // on top once others go to a hand or the bottom.
        let hides = |d: &SplitDest| matches!(d, SplitDest::Hand | SplitDest::Bottom);
        if !reveal && left.len() > 1 && piles.iter().chain(&rest).any(hides) {
            self.known_only_to(ctx.controller, &left);
        }
        // Cards kept on top go back last, so they end up on top.
        let mut on_top: Vec<ObjId> = Vec::new();
        let put = |s: &mut Self, id: ObjId, d: SplitDest, on_top: &mut Vec<ObjId>| match d {
            SplitDest::Hand => {
                let new = s.move_object(id, Zone::Hand, false);
                // Revealed (CR 701.20a), every player knows it there.
                if reveal {
                    s.keep_known(new);
                }
            }
            SplitDest::Graveyard => {
                s.move_object(id, Zone::Graveyard, false);
            }
            SplitDest::Bottom => {
                let new = s.move_object(id, Zone::Library, false);
                // The player who looked knows it there.
                if let Some(o) = s.objects.get_mut(new)
                    && o.zone == Zone::Library
                {
                    o.revealed |= bits;
                }
            }
            SplitDest::Exile | SplitDest::ExileMay => {
                s.move_object(id, Zone::Exile, false);
            }
            SplitDest::ExileWith(kind) => {
                let new = s.move_object(id, Zone::Exile, false);
                if let Some(n) = s.objects.get_mut(new)
                    && n.zone == Zone::Exile
                {
                    n.add_counters(kind, 1);
                }
            }
            SplitDest::Top => on_top.push(id),
        };
        for (i, d) in piles.iter().enumerate() {
            if left.is_empty() {
                break;
            }
            let chooser = match other {
                Some(q) if i % 2 == 1 => q,
                _ => chooser,
            };
            let k = if *d == SplitDest::ExileMay {
                // "You may exile one of those cards." (Psychic Surgery).
                let mut options: Vec<Choice> = left
                    .iter()
                    .map(|id| Choice::Target(Target::Object(*id)))
                    .collect();
                options.push(Choice::Done);
                let k = self.choose_mid(chooser, DecisionKind::ChooseCard, options);
                if k >= left.len() {
                    continue;
                }
                k
            } else if left.len() == 1 {
                0
            } else {
                let options: Vec<Choice> = left
                    .iter()
                    .map(|id| Choice::Target(Target::Object(*id)))
                    .collect();
                self.choose_mid(chooser, DecisionKind::ChooseCard, options)
            };
            let id = left.remove(k);
            put(self, id, *d, &mut on_top);
            // "... and exile one of them. You may play the exiled card this
            // turn." (Expressive Iteration): the card exiled is the one a
            // later sentence names.
            if matches!(d, SplitDest::Exile) {
                ctx.created = self.current_object(id);
            }
        }
        if let Some(d) = rest {
            if d == SplitDest::Bottom {
                left = self.order_for_bottom(ctx.controller, left);
            }
            for id in std::mem::take(&mut left) {
                put(self, id, d, &mut on_top);
            }
        }
        self.dig_split_restack(ctx.controller, owner, on_top, rest == Some(SplitDest::Top));
    }

    /// The end of `dig_split`: the kept cards (`on_top`, top first) back on
    /// top of `owner`'s library; with `in_any_order` ("Then put the rest on
    /// top of that library in any order", Psychic Surgery) `looker` orders
    /// them.
    fn dig_split_restack(
        &mut self,
        looker: PlayerId,
        owner: PlayerId,
        mut on_top: Vec<ObjId>,
        in_any_order: bool,
    ) {
        // The kept cards are still in the library: back to the top, over
        // anything left in place (a card already there stays, still known
        // to the player who looked).
        let kept = on_top.clone();
        // Already the top cards in that order: left in place, still known.
        let lib = &self.player(owner).library;
        if lib.len() >= kept.len() && lib.iter().rev().take(kept.len()).eq(kept.iter()) {
            on_top.clear();
        }
        for id in on_top.into_iter().rev() {
            if self
                .objects
                .get(id)
                .is_some_and(|o| o.zone == Zone::Library)
                && self.player(owner).library.last() != Some(&id)
            {
                self.move_object(id, Zone::Library, true);
            }
        }
        // "Then put the rest on top of that library in any order."
        // (Psychic Surgery): the looker orders them.
        if in_any_order && kept.len() >= 2 {
            let lib = &self.player(owner).library;
            let m = kept.len();
            if lib.len() >= m && lib[lib.len() - m..].iter().all(|id| kept.contains(id)) {
                self.scry_order_top(looker, owner, &kept, &[]);
            }
        }
    }

    /// Reveal a card where it is in a library (CR 701.20): every player
    /// knows it until it moves or the library is shuffled
    /// (`GameObject::revealed`, kept by `determinize`).
    pub(super) fn reveal_in_library(&mut self, id: ObjId) {
        let Some(o) = self.objects.get_mut(id) else {
            return;
        };
        o.revealed = u8::MAX;
        let def = o.def;
        self.emit(Event::Revealed { obj: id, def });
    }

    /// The cards the resolution exiled still in exile, but those chosen to
    /// be cast as it finishes (`CardSet::RestOfExiled`).
    fn rest_of_exiled(&self) -> Vec<ObjId> {
        self.this_way.as_ref().map_or_else(Vec::new, |log| {
            log.moved
                .iter()
                .filter(|m| m.is(crate::card::ThisWay::Exiled))
                .map(|m| m.new)
                .filter(|id| {
                    self.objects.get(*id).is_some_and(|o| o.zone == Zone::Exile)
                        && self
                            .exile_casts
                            .as_ref()
                            .is_none_or(|e| !e.pending.iter().any(|(_, c, _)| c == id))
                })
                .collect()
        })
    }

    /// The cards `what` leaves out as they are to be cast go `to` with the
    /// others if they aren't cast after all.
    fn note_if_uncast(&mut self, ctx: &EffectCtx, what: CardSet, to: CardDest) {
        use crate::state::IfUncast;
        let to = match to {
            CardDest::Hand => IfUncast::Hand,
            CardDest::Graveyard => IfUncast::Graveyard,
            CardDest::LibraryBottom => IfUncast::LibraryBottom,
            CardDest::Exile => IfUncast::Exile,
            CardDest::Battlefield { .. } => return,
        };
        let Some(e) = self.exile_casts.as_mut() else {
            return;
        };
        for (_, card, _) in &e.pending {
            let left_out = match what {
                CardSet::ItUnlessCast => ctx.created == Some(*card),
                CardSet::RestOfExiled => self.this_way.as_ref().is_some_and(|log| {
                    log.moved
                        .iter()
                        .any(|m| m.new == *card && m.is(crate::card::ThisWay::Exiled))
                }),
                _ => false,
            };
            if left_out {
                e.if_uncast.push((*card, to));
            }
        }
    }

    /// `Effect::PutCard`: move the resolution's card, or its revealed
    /// cards still in their library, to `to`.
    #[allow(clippy::too_many_lines)] // one arm per destination
    fn put_card(&mut self, ctx: &mut EffectCtx, what: CardSet, to: CardDest, random: bool) {
        let cards: Vec<ObjId> = match what {
            CardSet::It => ctx.created.into_iter().collect(),
            CardSet::Revealed => ctx.revealed.clone(),
            CardSet::OtherRevealed => ctx
                .revealed
                .iter()
                .copied()
                .filter(|id| Some(*id) != ctx.created)
                .collect(),
            CardSet::ItUnlessCast => ctx
                .created
                .filter(|id| {
                    self.exile_casts
                        .as_ref()
                        .is_none_or(|e| !e.pending.iter().any(|(_, c, _)| c == id))
                })
                .into_iter()
                .collect(),
            // "Then put the rest of the exiled cards into your hand."
            // (Portent of Calamity): those still in exile and not chosen
            // to be cast as the resolution finishes (CR 608.2g).
            CardSet::RestOfExiled => self.rest_of_exiled(),
            CardSet::OtherExiled => self.this_way.as_ref().map_or_else(Vec::new, |log| {
                log.moved
                    .iter()
                    .filter(|m| m.is(crate::card::ThisWay::Exiled))
                    .map(|m| m.new)
                    .filter(|id| {
                        Some(*id) != ctx.created
                            && self.objects.get(*id).is_some_and(|o| o.zone == Zone::Exile)
                    })
                    .collect()
            }),
            CardSet::LinkedCreatures => self
                .linked_exiles
                .iter()
                .filter(|l| l.is_of(ctx.source, ctx.lent))
                .map(|l| l.card)
                .filter(|id| {
                    self.objects.get(*id).is_some_and(|o| {
                        o.zone == Zone::Exile && self.pool.get(o.card).is_creature()
                    })
                })
                .collect(),
        };
        self.note_if_uncast(ctx, what, to);
        let mut cards = cards;
        if random {
            rand::seq::SliceRandom::shuffle(cards.as_mut_slice(), &mut self.rng);
        }
        if to == CardDest::LibraryBottom && cards.len() > 1 {
            // Those moved earlier in the resolution are new objects.
            cards.retain(|c| self.objects.contains_key(*c));
            // "in any order": their owner's choice (CR 401.4).
            if !random && let Some(owner) = self.objects.get(cards[0]).map(|o| o.owner) {
                cards = self.order_for_bottom(owner, cards);
            }
            // Nobody else knows which of them is where any more.
            for id in &cards {
                if let Some(o) = self.objects.get_mut(*id)
                    && o.zone == Zone::Library
                {
                    o.revealed = if random {
                        0
                    } else {
                        o.revealed & (1 << o.owner.index().min(7))
                    };
                }
            }
        }
        let mut last = None;
        // CR 303.4g, 614.17: a card that can't enter stays where it is.
        let mut stayed = false;
        if matches!(to, CardDest::Battlefield { .. }) {
            self.entering.extend(&cards);
        }
        for id in cards {
            let Some(o) = self.objects.get(id) else {
                continue;
            };
            // "it" may be a card the previous effect moved elsewhere
            // ("Draw a card and reveal it"); revealed cards move only from
            // their library.
            if !matches!(
                what,
                CardSet::It
                    | CardSet::ItUnlessCast
                    | CardSet::RestOfExiled
                    | CardSet::OtherExiled
                    | CardSet::LinkedCreatures
            ) && o.zone != Zone::Library
            {
                continue;
            }
            let (from, owner, seen) = (o.zone, o.owner, o.revealed);
            let new = match to {
                CardDest::Hand => {
                    if from == Zone::Hand {
                        continue;
                    }
                    let new = self.move_object(id, Zone::Hand, false);
                    // What players saw of it they still know in the hand.
                    if let Some(o) = self.objects.get_mut(new)
                        && o.zone == Zone::Hand
                    {
                        o.revealed = seen;
                    }
                    new
                }
                CardDest::Graveyard => {
                    if from == Zone::Graveyard {
                        continue;
                    }
                    if from == Zone::Hand {
                        // "If it isn't a land card, discard it" (CR 701.9).
                        self.discard_card(owner, id);
                        self.current_object(id).unwrap_or(id)
                    } else {
                        self.move_object(id, Zone::Graveyard, false)
                    }
                }
                CardDest::Battlefield { tapped } => {
                    if from == Zone::Battlefield {
                        continue;
                    }
                    // CR 303.4f: an Aura is attached to what its new
                    // controller chooses (Songbirds' Blessing); with
                    // nothing it could enchant, it stays put (CR 303.4g).
                    let Ok(host) = self.aura_host_for(id, ctx.controller) else {
                        stayed = true;
                        last = Some(id);
                        continue;
                    };
                    self.aura_hosted = true;
                    let new = self.put_onto_battlefield_with(
                        id,
                        ctx.controller,
                        super::replace::Enter {
                            tapped,
                            ..super::replace::Enter::default()
                        },
                    );
                    stayed |= new == id;
                    self.enchant_as_entered(new, host);
                    new
                }
                // "Put the exiled cards not cast this way on the bottom of
                // your library in a random order." (Collected Conjuring).
                CardDest::LibraryBottom
                    if matches!(what, CardSet::RestOfExiled | CardSet::OtherExiled) =>
                {
                    if from == Zone::Library {
                        continue;
                    }
                    self.move_object(id, Zone::Library, false)
                }
                CardDest::Exile => {
                    if from == Zone::Exile {
                        continue;
                    }
                    self.move_object(id, Zone::Exile, false)
                }
                CardDest::LibraryBottom => {
                    if from != Zone::Library {
                        continue;
                    }
                    let lib = &mut self.player_mut(owner).library;
                    lib.retain(|x| *x != id);
                    // Each later card goes under the ones before it.
                    lib.insert(0, id);
                    self.bump();
                    id
                }
            };
            last = Some(new);
        }
        if what == CardSet::It {
            ctx.created = last;
            if stayed {
                ctx.nothing_done();
            }
        }
        // The revealed cards stay listed when one moves ("Put that card
        // onto the battlefield and the rest on the bottom ... deals
        // damage to you equal to the number of cards revealed this way",
        // Madcap Experiment): a moved one is a new object, which only the
        // count follows; later moves skip it.
    }

    /// "If that creature was a Human" / "If it's a Human": whether the
    /// `n`th target matches, judged as it last existed if it has left
    /// (CR 608.2h).
    #[allow(clippy::too_many_lines)] // one arm per qualifier
    fn nth_target_matches(
        &self,
        ctx: &EffectCtx,
        n: u8,
        filter: &crate::card::ObjFilter,
        last_known: bool,
    ) -> bool {
        // What only the permanent's state on the battlefield answers
        // ("If it's an enchanted creature", "if it's attacking").
        fn live_state(f: &crate::card::ObjFilter) -> bool {
            f.attacking
                || f.blocking
                || f.tapped.is_some()
                || f.status.counter.is_some()
                || f.status.suspected.is_some()
                || f.status.enchanted.is_some()
                || f.status.equipped
                || f.status.modified
                || f.status.on.is_some()
                // "If the creature you control entered this turn", "if
                // that creature is a token".
                || f.status.entered_this_turn
                || f.status.token.is_some()
                // Every other state qualifier ("if it's face down", "that
                // attacked this turn"): judged by `status_ok`, not passed
                // for any target. Those judged above and below on the
                // characteristics aren't state.
                || {
                    let mut q = f.status;
                    q.toxic = false;
                    q.spent_colors = false;
                    q.bound = None;
                    q.mana_value_x = false;
                    q.protector = None;
                    q.warped = false;
                    q.underpaid = false;
                    q.any()
                }
        }
        // Converge: "if its mana value is less than or equal to the number
        // of colors of mana spent to cast this spell".
        // "If target attacking creature token is the chosen type" (A Killer
        // Among Us): the source's choice, as it last existed.
        let chosen_filled;
        // "Counter target spell if it shares a color with a creature you
        // control" (Jaded Response): the relation filled in as it resolves.
        let filter = if filter.chosen
            || filter.same.is_some_and(|s| {
                matches!(
                    s.of,
                    crate::card::SameOf::Host
                        | crate::card::SameOf::YouControl(_)
                        | crate::card::SameOf::YouControlOrGraveyard
                        | crate::card::SameOf::TopOfLibrary
                        | crate::card::SameOf::TriggeringOther
                )
            }) {
            chosen_filled = self.chosen_filter_chain(filter, ctx);
            &chosen_filled
        } else {
            filter
        };
        let filled;
        let filter = if filter.status.spent_colors
            || filter.status.bound.is_some()
            || filter.status.mana_value_x
        {
            let mut g = filter.clone();
            if g.status.spent_colors {
                GameState::fill_spent_colors(&mut g, self.spent_on(ctx.source).colors());
            }
            // "Counter target spell if its mana value is X." (Disrupting
            // Shoal): the spell's X.
            if g.status.mana_value_x {
                g.status.mana_value_x = false;
                g.mana_value = g.mana_value.map(|(cmp, n)| {
                    (
                        cmp,
                        u8::try_from(ctx.x).unwrap_or(u8::MAX).saturating_add(n),
                    )
                });
            }
            // "if its toughness is less than or equal to the number of
            // cards in your graveyard": the count as the effect happens.
            if let Some(b) = g.status.bound {
                let v = self.eval_threshold(b.n, ctx);
                GameState::fill_bound(&mut g, v);
            }
            filled = g;
            &filled
        } else {
            filter
        };
        // "If it's a Spider, ...": the triggering object (CR 608.2h).
        let id = if n == crate::card::IF_TRIGGER_OBJ {
            let Some(id) = ctx.trigger_obj else {
                return false;
            };
            id
        } else if n == crate::card::IF_TRIGGER_CARD {
            let Some(id) = self.triggering_card(ctx) else {
                return false;
            };
            id
        } else {
            let Some(Target::Object(id)) = ctx.targets.get(usize::from(n)).copied() else {
                return false;
            };
            id
        };
        // "If that creature was cast for its warp cost": the permanent
        // still on the battlefield, kept how it was cast. (A token that was
        // a copy of a warped spell wasn't cast, CR 707.10.)
        if filter.status.warped
            && !self.objects.get(id).is_some_and(|o| {
                o.zone == Zone::Battlefield
                    && o.alt == crate::state::AltCast::Warp
                    && o.kind != ObjKind::Token
            })
        {
            return false;
        }
        // "If the amount of mana spent to cast that spell was less than its
        // mana value" (Unravel): as it last existed.
        if filter.status.underpaid && !self.underpaid(id) {
            return false;
        }
        // "If an opponent protects it" (CR 310.8): a battle still on the
        // battlefield, its protector judged from the effect's controller.
        if let Some(who) = filter.status.protector {
            let Some(p) = self
                .objects
                .get(id)
                .filter(|o| o.zone == Zone::Battlefield)
                .and_then(|_| self.protector(id))
            else {
                return false;
            };
            let ok = match who {
                crate::card::Who::You => p == ctx.controller,
                crate::card::Who::Opponents => p != ctx.controller,
                crate::card::Who::Any => true,
            };
            if !ok {
                return false;
            }
        }
        // A declined "up to one" target (`Target::none()`) or one that
        // left with no last known information matches nothing.
        let controller = match (self.lki.get(&id), self.objects.get(id)) {
            (Some(l), _) if self.characteristics(id).is_none() => l.object.controller,
            (_, Some(o)) => o.controller,
            (Some(l), None) => l.object.controller,
            (None, None) => return false,
        };
        // "If that creature is a token" (CR 111.1), as it last existed if it
        // has left.
        if let Some(token) = filter.status.token {
            let kind = match (self.objects.get(id), self.lki.get(&id)) {
                (Some(o), _) => o.kind,
                (None, Some(l)) => l.object.kind,
                (None, None) => return false,
            };
            if (kind == crate::state::ObjKind::Token) != token {
                return false;
            }
        }
        // "If it was dealt damage this turn": also once it has left (CR
        // 608.2h).
        if filter.damaged && !self.was_dealt_damage(id) {
            return false;
        }
        // "If its mana value was 3 or less": as it last existed (CR
        // 608.2h). A copy's or a face-down permanent's isn't tracked; the
        // card's own is used.
        if let Some((cmp, k)) = filter.mana_value
            && !filter.status.mana_value_x
        {
            let obj = match self.objects.get(id) {
                // "Counter target spell if its mana value is ...": on the
                // stack. "Put target creature card from an opponent's
                // graveyard onto the battlefield ... if its mana value is
                // ..." (Agadeem Occultist): a card in a graveyard or exile.
                Some(o)
                    if matches!(
                        o.zone,
                        Zone::Battlefield | Zone::Stack | Zone::Graveyard | Zone::Exile
                    ) =>
                {
                    Some(o)
                }
                _ => self.lki.get(&id).map(|l| &l.object),
            };
            let Some(obj) = obj else {
                return false;
            };
            // CR 202.3e: a spell's X counts as chosen, also once the spell
            // has left the stack (CR 608.2h).
            let mut mv = self.mana_value(obj);
            let cost = &self.pool.get(obj.def).mana_cost;
            if obj.zone == Zone::Stack && obj.ability.is_none() && cost.has_x() {
                mv += cost.mana_value_x(self.x_of(id)) - cost.mana_value();
            }
            if !cmp.holds(mv, u32::from(k)) {
                return false;
            }
        }
        self.characteristics_or_lki(id).is_some_and(|c| {
            filter.matches(id, controller, &c, Some(ctx.source), Some(ctx.controller))
                // "If that creature has toxic" (CR 702.164), as it last
                // existed if it has left.
                && (!filter.status.toxic
                    || c.abilities.iter().any(|a| {
                        matches!(self.pool.ability(*a), crate::card::AbilityDef::Toxic(_))
                    }))
        }) && (!(live_state(filter)
            || filter.or.as_deref().is_some_and(live_state))
            // "If that creature is attacking", "If that creature has a
            // +1/+1 counter on it": its state while it is still on the
            // battlefield.
            || (self
                .objects
                .get(id)
                .is_some_and(|o| o.zone == Zone::Battlefield)
                && self.status_ok(filter, id))
            // "If it was tapped", "If it was attacking": as it last
            // existed on the battlefield (CR 608.2h).
            || ((filter.status.counter.is_none() || last_known)
                && filter.status.suspected.is_none()
                && self
                    .objects
                    .get(id)
                    .is_none_or(|o| o.zone != Zone::Battlefield)
                && self.lki.get(&id).is_some_and(|l| {
                    l.object.zone == Zone::Battlefield
                        && filter.tapped.is_none_or(|t| l.object.tapped == t)
                        && (!filter.attacking || l.attacking)
                        && (!filter.blocking || l.blocking)
                        && filter.status.token.is_none_or(|t| {
                            (l.object.kind == crate::state::ObjKind::Token) == t
                        })
                        && (!filter.status.entered_this_turn
                            || l.object.timestamp >= self.turn_started_at)
                        && self.lki_status_ok(filter, id, l)
                })))
    }

    /// The mana value of the card that this resolution put onto the
    /// battlefield from a graveyard as `id` (or that was `id` there), as it
    /// last existed in the graveyard: "that card's mana value" is read
    /// there, not from the permanent, which may be a copy of something else
    /// (Reanimate's ruling; CR 608.2h).
    fn returned_mana_value(&self, id: ObjId) -> Option<u32> {
        let m = self.this_way.as_ref()?.moved.iter().find(|m| {
            (m.new == id || m.old == id) && m.from == Zone::Graveyard && m.to == Zone::Battlefield
        })?;
        // What it enters as a copy of is chosen, and set, before it moves.
        let mut o = self.lki.get(&m.old)?.object.clone();
        o.def = o.card;
        o.except = None;
        Some(self.mana_value(&o))
    }

    /// What a creature put onto the battlefield attacking under `p`'s
    /// control attacks (CR 508.4): `default` (what its source attacks,
    /// else an opponent) or another opponent, planeswalker, or battle
    /// `p` could attack, `p`'s choice.
    pub(super) fn choose_entering_defender(&mut self, p: PlayerId, default: Target) -> Target {
        let mut options: Vec<Choice> = vec![Choice::Target(default)];
        let opponents: SmallVec<[PlayerId; 4]> =
            self.players_in_game().filter(|q| *q != p).collect();
        for q in opponents {
            let mut more: SmallVec<[Target; 4]> = smallvec::smallvec![Target::Player(q)];
            // One that "can't be attacked" too: that is about declaring
            // attackers (CR 508.4c).
            more.extend(
                self.permanents_of(q)
                    .filter(|id| {
                        self.characteristics(*id)
                            .is_some_and(|c| c.is_planeswalker())
                    })
                    .map(Target::Object),
            );
            more.extend(self.attackable_battles(q).map(Target::Object));
            for t in more {
                if t != default {
                    options.push(Choice::Target(t));
                }
            }
        }
        if options.len() == 1 {
            return default;
        }
        let k = self.choose_mid(p, DecisionKind::ChooseCard, options.clone());
        match options.get(k) {
            Some(Choice::Target(t)) => *t,
            _ => default,
        }
    }

    /// Whether `effect` is a fixed payment of mana and life ("pay
    /// {2}{U}{U}") its controller can make now.
    fn bare_pay_payable(&self, ctx: &EffectCtx, effect: &Effect) -> bool {
        let Effect::Pay {
            mana,
            life,
            life_count: None,
            any_times: false,
            ..
        } = effect
        else {
            return false;
        };
        let p = ctx.controller;
        !mana.has_x() && self.can_pay_beside(p, &mana.requirements(0), *life)
    }

    /// Apply a resolving object's effects in order. For a "both" mode
    /// (CR 700.2), the second mode's effects see their own targets.
    #[allow(clippy::too_many_lines)] // what spans several instructions
    pub(super) fn apply_effects(
        &mut self,
        ctx: &mut EffectCtx,
        effects: &[Effect],
        splits: &[(usize, usize)],
    ) {
        // "deals 2 damage to any target and 1 damage to another target"
        // (Arc Trail): damage instructions in a row are dealt at once, one
        // life gain for a lifelink source (CR 120.3f). Those of different
        // modes (or fused halves) are followed one after the other (CR
        // 700.2, 608.2c: Fiery Confluence).
        let next_mode = |i: usize| splits.iter().any(|(e, _)| *e == i);
        let mut run: Option<bool> = None;
        // "Return target creature card ... to the battlefield. That creature
        // is a black Zombie in addition to its other colors and types": the
        // second part applies as the permanent enters (CR 611.2e), so its
        // enters event waits for it (`GameState::held_enters`), unless the
        // card can be given it before it enters (`begin_enters_as`).
        let enters_as = |i: usize| {
            matches!(effects.get(i), Some(Effect::ReturnToBattlefield { .. }))
                && matches!(
                    effects.get(i + 1),
                    Some(Effect::Animate {
                        indefinite: true,
                        ..
                    })
                )
        };
        // Whether holding was on, and kept, before the first part.
        let mut held: Option<(bool, bool)> = None;
        let mut done: SmallVec<[usize; 2]> = SmallVec::new();
        for (i, effect) in effects.iter().enumerate() {
            // Carried out as the card entered.
            if done.contains(&i) {
                continue;
            }
            if !matches!(effect, Effect::LoseLife { .. }) {
                ctx.drew = None;
            }
            let mode_end = splits
                .iter()
                .map(|(e, _)| *e)
                .filter(|e| *e > i)
                .min()
                .unwrap_or(effects.len());
            let said = self.begin_enters_as(ctx, effects, i, mode_end);
            if held.is_none() && said.is_empty() && enters_as(i) {
                held = Some((self.held_enters.is_some(), self.held_keep));
                if !self.held_keep {
                    self.release_enters();
                }
                if self.held_enters.is_none() {
                    self.held_enters = Some(Vec::new());
                }
                self.held_keep = true;
            }
            if (!deals_damage(effect) || next_mode(i))
                && let Some(began) = run.take()
            {
                self.end_simultaneous_damage(began);
                self.damage_run = false;
                self.damage_ahead.clear();
            }
            if deals_damage(effect)
                && run.is_none()
                && !next_mode(i + 1)
                && effects.get(i + 1).is_some_and(deals_damage)
            {
                run = Some(self.begin_simultaneous_damage());
                self.new_damage();
                self.next_time_batch.clear();
                self.damage_run = true;
                // A later mode's targets are its own: each of its
                // instructions lists its damage by itself.
                if self.limited_shield_up() && splits.iter().all(|(e, _)| i < *e) {
                    let end = (i + 1..effects.len())
                        .find(|k| next_mode(*k) || !deals_damage(&effects[*k]))
                        .unwrap_or(effects.len());
                    self.announce_damage(ctx, &effects[i..end]);
                }
            }
            // A spree mode's third part sees the targets from its own
            // start (CR 702.172a).
            match splits.iter().rev().find(|(e, _)| i >= *e).copied() {
                Some((_, t)) => {
                    let mut second = EffectCtx {
                        targets: ctx.targets.get(t..).unwrap_or(&[]).to_vec(),
                        division: ctx.division.clone(),
                        legal: ctx.legal.get(t..).unwrap_or(&[]).to_vec(),
                        trigger_obj: ctx.trigger_obj,
                        trigger_player: ctx.trigger_player,
                        trigger_other: ctx.trigger_other,
                        trigger_amount: ctx.trigger_amount,
                        created: ctx.created,
                        revealed: std::mem::take(&mut ctx.revealed),
                        x: ctx.x,
                        did: ctx.did,
                        idle: ctx.idle,
                        drew_short: ctx.drew_short,
                        each_put: ctx.each_put,
                        chosen: ctx.chosen,
                        couldnt: ctx.couldnt,
                        created_tokens: std::mem::take(&mut ctx.created_tokens),
                        counts: ctx.counts,
                        ..EffectCtx::new(ctx.source, ctx.controller)
                    };
                    self.apply_effect(&mut second, effect);
                    ctx.created = second.created;
                    ctx.created_tokens = second.created_tokens;
                    ctx.revealed = second.revealed;
                    ctx.did = second.did;
                    ctx.idle = second.idle;
                    ctx.drew_short = second.drew_short;
                    ctx.each_put = second.each_put;
                    ctx.chosen = second.chosen;
                    // "Pay any amount of life, then look at that many
                    // cards" in an entwined Plunge into Darkness: the
                    // amount paid reaches the mode's next instruction.
                    ctx.trigger_amount = second.trigger_amount;
                    ctx.x = second.x;
                }
                // "Pay {2}{U}{U}. If you don't, you lose the game." (the
                // Pacts): paying is the player's choice, asked once it can
                // be paid (paying first, as unasked).
                _ if matches!(effects.get(i + 1), Some(Effect::Otherwise(_)))
                    && self.bare_pay_payable(ctx, effect) =>
                {
                    self.apply_effect(ctx, &Effect::YouMay(vec![effect.clone()]));
                }
                _ => self.apply_effect(ctx, effect),
            }
            done.extend(self.end_enters_as(said));
            if !enters_as(i)
                && let Some((holding, keep)) = held.take()
            {
                self.held_keep = keep;
                if !keep {
                    self.release_enters();
                }
                if !holding {
                    self.held_enters = None;
                }
            }
            // "You may cast any number of spells from your hand without
            // paying their mana costs. Exile this Saga, then return it":
            // "once you're done casting spells" (The Great Synthesis).
            if matches!(effect, Effect::CastFree { .. })
                && let rest @ [
                    Effect::Exile {
                        what: Recipient::Source,
                    },
                    Effect::ReturnToBattlefield {
                        what: Recipient::Source,
                        ..
                    },
                ] = &effects[i + 1..]
                && !ctx.source_left
                && let Some(e) = self.exile_casts.as_mut()
                && !e.pending.is_empty()
                && e.unfinished.is_none()
            {
                e.then_return = Some((ctx.source, ctx.controller, rest.to_vec()));
                break;
            }
        }
        if let Some(began) = run {
            self.end_simultaneous_damage(began);
            self.damage_run = false;
            self.damage_ahead.clear();
        }
    }

    /// CR 400.7k: where `exiled`, a card discarded into exile with madness,
    /// went as its madness trigger resolved and it wasn't cast. `None` for
    /// any other object.
    fn madness_uncast(&self, exiled: ObjId) -> Option<ObjId> {
        let l = self
            .lki
            .get(&exiled)
            .filter(|l| l.object.zone == Zone::Exile && l.object.alt == AltCast::Madness)?;
        l.moved_to.filter(|id| {
            self.objects
                .get(*id)
                .is_some_and(|o| o.zone == Zone::Graveyard)
        })
    }

    /// "This", the source of what is resolving: the object it was, or what
    /// it became by a move the ability can follow (CR 400.7e, 400.7j).
    /// Moved by anything else it is a new object, which the ability can't
    /// find (CR 400.7: blinked in response to its own ability).
    fn source_now(&self, ctx: &EffectCtx) -> Option<ObjId> {
        self.current_object(ctx.source).filter(|id| {
            *id == ctx.source
                || self.moved_this_way(*id)
                || !(ctx.source_left || self.left_graveyard_since(ctx.source))
        })
    }

    /// The source, if it is still on the battlefield (CR 400.7).
    fn source_permanent(&self, ctx: &EffectCtx) -> Option<ObjId> {
        self.source_now(ctx)
            .filter(|id| self.objects[*id].zone == Zone::Battlefield)
    }

    /// Whether the resolving spell or ability itself moved an object to
    /// become `id` ("exile this, then return it": CR 400.7 lets it find
    /// what it moved).
    fn moved_this_way(&self, id: ObjId) -> bool {
        self.this_way.as_ref().is_some_and(|l| {
            l.moved[l.paid.min(l.moved.len())..]
                .iter()
                .any(|m| m.new == id)
        })
    }

    /// The permanent that became the exiled object `id`, or that became it
    /// and has gone on since (a token, CR 111.7): "whenever a creature is
    /// exiled from the battlefield, ... its power" is as it last existed
    /// there (CR 603.10a, 608.2h).
    fn before_exile(&self, id: ObjId) -> Option<ObjId> {
        let exiled = match self.objects.get(id) {
            Some(o) => o.zone == Zone::Exile,
            None => self
                .lki
                .get(&id)
                .is_none_or(|l| l.object.zone == Zone::Exile),
        };
        if !exiled {
            return None;
        }
        self.lki
            .iter()
            .find(|(_, l)| l.moved_to == Some(id) && l.object.zone == Zone::Battlefield)
            .map(|(old, _)| *old)
    }

    /// What `Effect::Sacrifice` of `what` sacrifices, for `ctx.controller`.
    fn sacrificed_by(&mut self, ctx: &EffectCtx, what: Recipient) -> SmallVec<[Target; 2]> {
        let mut ts = self.recipients(ctx, what);
        // CR 701.21a: a player can sacrifice only a permanent they
        // control ("you may sacrifice Sunfire Torch").
        // (Kiki-Jiki's token under another player's control at
        // the end step stays.)
        // ("Sacrifice target creature" and the like are written
        // for its controller and stay.)
        if matches!(
            what,
            Recipient::Granter
                | Recipient::SameObject
                | Recipient::CreatedObject
                | Recipient::CreatedTokens
                // "Whenever this Equipment becomes unattached from a
                // permanent, sacrifice that permanent." (Grafted Wargear)
                | Recipient::TriggeringObject
                // "sacrifice the chosen creature" (Tyrannical Pitlord),
                // "sacrifice equipped creature" (Thirsting Axe), "sacrifice
                // this creature" once another player controls it.
                | Recipient::ChosenLinked
                | Recipient::Attached
                | Recipient::Source
        )
            // The Ring's "its controller sacrifices it" (CR
            // 701.54c) is written the same way.
            && self
                .objects
                .get(ctx.source)
                .is_none_or(|o| o.def != self.pool.desig().ring)
        {
            ts.retain(|t| match t {
                Target::Object(id) => self
                    .objects
                    .get(*id)
                    .is_none_or(|o| o.controller == ctx.controller),
                Target::Player(_) => true,
            });
        }
        ts
    }
}

/// The ways to divide `total` among `k` targets, each getting at least 1
/// (CR 601.2d), in lexicographic order. Past `MAX_SET_OPTIONS` ways only
/// the even split and those giving one target all but the minimum to the
/// others are offered.
pub(super) fn divisions(total: u32, k: usize) -> Vec<Vec<u32>> {
    fn rec(left: u32, k: usize, cur: &mut Vec<u32>, out: &mut Vec<Vec<u32>>, cap: usize) -> bool {
        if out.len() > cap {
            return false;
        }
        if k == 1 {
            cur.push(left);
            out.push(cur.clone());
            cur.pop();
            return true;
        }
        let k32 = u32::try_from(k).unwrap_or(u32::MAX);
        for n in 1..=left.saturating_sub(k32 - 1) {
            cur.push(n);
            let ok = rec(left - n, k - 1, cur, out, cap);
            cur.pop();
            if !ok {
                return false;
            }
        }
        true
    }
    let k32 = u32::try_from(k).unwrap_or(u32::MAX);
    if k == 0 || total < k32 {
        return Vec::new();
    }
    let mut out = Vec::new();
    if rec(
        total,
        k,
        &mut Vec::with_capacity(k),
        &mut out,
        super::MAX_SET_OPTIONS,
    ) {
        return out;
    }
    let mut out: Vec<Vec<u32>> = (0..k)
        .map(|j| {
            (0..k)
                .map(|i| if i == j { total - (k32 - 1) } else { 1 })
                .collect()
        })
        .collect();
    let even: Vec<u32> = (0..k32)
        .map(|i| total / k32 + u32::from(i < total % k32))
        .collect();
    if !out.contains(&even) {
        out.push(even);
    }
    out
}

/// Whether a card's mana value `mv` fits a free cast's filter: "with mana
/// value 3 or less", "with mana value 1 or 2" (Founding the Third Path).
/// The mana value isn't a characteristic `ObjFilter::matches` sees.
fn mv_fits(f: &crate::card::ObjFilter, mv: u32) -> bool {
    f.mana_value
        .is_none_or(|(cmp, n)| cmp.holds(mv, u32::from(n)))
        && f.status
            .mana_value_range
            .is_none_or(|(lo, hi)| mv == u32::from(lo) || mv == u32::from(hi))
        && f.status.stat_span.is_none_or(|(stat, lo, hi)| {
            stat != crate::card::Stat::ManaValue || (u32::from(lo)..=u32::from(hi)).contains(&mv)
        })
}

/// The most slots of `units` (each the permanents it may take) filled with
/// different permanents, none of `taken` (Kuhn's augmenting paths; a few
/// slots, so cheap).
fn max_matching(units: &[Vec<ObjId>], taken: &[ObjId]) -> usize {
    fn augment(
        u: usize,
        units: &[Vec<ObjId>],
        taken: &[ObjId],
        seen: &mut Vec<ObjId>,
        owner: &mut Vec<(ObjId, usize)>,
    ) -> bool {
        for id in &units[u] {
            if taken.contains(id) || seen.contains(id) {
                continue;
            }
            seen.push(*id);
            let held = owner.iter().position(|(o, _)| o == id);
            let free = match held {
                None => true,
                Some(k) => {
                    let v = owner[k].1;
                    augment(v, units, taken, seen, owner)
                }
            };
            if free {
                match owner.iter().position(|(o, _)| o == id) {
                    Some(k) => owner[k].1 = u,
                    None => owner.push((*id, u)),
                }
                return true;
            }
        }
        false
    }
    let mut owner: Vec<(ObjId, usize)> = Vec::new();
    let mut n = 0;
    for u in 0..units.len() {
        let mut seen = Vec::new();
        if augment(u, units, taken, &mut seen, &mut owner) {
            n += 1;
        }
    }
    n
}

/// Whether a dig filter or one of its `or` alternatives has "mana value X"
/// (Kamahl's Druidic Vow).
fn dig_any_x(f: &crate::card::ObjFilter) -> bool {
    f.status.mana_value_x || f.or.as_deref().is_some_and(dig_any_x)
}

/// A dig filter's "mana value X" filled in with `x`, in each `or`
/// alternative too.
fn dig_fill_mv_x(g: &mut crate::card::ObjFilter, x: usize) {
    if g.status.mana_value_x {
        g.status.mana_value_x = false;
        g.mana_value = g
            .mana_value
            .map(|(cmp, n)| (cmp, u8::try_from(x).unwrap_or(u8::MAX).saturating_add(n)));
    }
    if let Some(alt) = g.or.as_deref_mut() {
        dig_fill_mv_x(alt, x);
    }
}

/// Whether `e` is a plain damage instruction: those in a row are dealt at
/// once (`GameState::apply_effects`).
fn deals_damage(e: &Effect) -> bool {
    matches!(
        e,
        Effect::DealDamage { .. }
            | Effect::DealDamageDivided { .. }
            | Effect::DealDamageEvenly { .. }
    )
}
