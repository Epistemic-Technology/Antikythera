//! Priority actions, casting (CR 601), and resolution (CR 608). What may be
//! cast (`permissions`), what it costs (`ways`, `costs`), paying (`payment`)
//! and target legality (`targets`) are in the child modules.

use smallvec::SmallVec;

mod costs;
mod grants;
mod payment;
mod permissions;
mod resolution;
mod targets;
mod ways;
use costs::adjust_generic;
use payment::{CrewWay, Spend, cost_pick_choice, without};
pub(super) use payment::{Sources, pool_unit_index};
pub(super) use permissions::FreeUse;
pub(super) use targets::all_illegal;
use ways::CostBasis;

use crate::card::{
    AbilityDef, AbilityId, ActivatedKeyword, Affects, CardDest, CardSet, CardType, ChoiceKind,
    Cost, CounterKind, Effect, EffectCond, Keyword, KeywordSet, Layout, Modification, PtValue,
    Recipient, Replacement, Replaces, SacCost, SearchTo, Subtype, TargetSpec,
};
use crate::decision::{Choice, DecisionKind};
use crate::event::Event;
use crate::ids::{ObjId, PlayerId};
use crate::mana::Color;
use crate::state::{
    Affected, AltCast, CastInfo, Chosen, ContinuousEffect, Duration, GameObject, GameState,
    ObjKind, ReplacementEffect, StackAbility, Target, Zone,
};

/// The greatest X offered for a spell, an ability, suspend, or a face-up
/// cost. No rule bounds X (CR 107.3); the bound keeps an X that every
/// value would pay for from being tried without end (the search stops at
/// the first X that can't be paid).
const MAX_X_TRIED: u32 = 200;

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
        let sorcery_timing =
            p == self.active_player && self.step.is_main() && self.stack.is_empty();
        let ps = self.player(p);
        let sources = self.mana_sources_ref(p);
        let changers = self.cost_changers();
        let free_from_hand = (self.player_static_sources > 0 && self.may_cast_free(p))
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
            if def.is_land() {
                if sorcery_timing && self.may_play_another_land(p) {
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
            if let Some(c) = def.cast_only
                && !self.condition_now(self.pool.condition(c), p, *id)
            {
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
            if (sorcery_timing || def.is_instant() || self.has_flash(p, def, *id))
                && self.castable(p, def, *id, sorcery_timing, &sources, &changers)
                && self.undone_cast != Some((*id, self.version))
            {
                options.push(Choice::Cast(*id));
            }
            // "You may cast spells from your hand without paying their
            // mana costs." (Omniscience), with the usual timing.
            if free_from_hand
                && (sorcery_timing || def.is_instant() || self.has_flash(p, def, *id))
                && self.free_cast_permission(p, *id).is_some()
                && self.exile_castable(p, *id, AltCast::Free)
            {
                options.push(Choice::CastFree(*id));
            }
            // CR 118.9: an alternative cost a permanent gives the spells
            // its controller casts (Leyline of Mutation).
            if self.pool.alt_grants
                && !changers.is_empty()
                && self.granted_alt_castable(p, def, *id, sorcery_timing, &sources, &changers)
            {
                options.push(Choice::CastAlt(*id));
            }
            // Most cards have no other way to be cast from the hand.
            if !def.other_casts {
                continue;
            }
            // CR 702.74a: cast for the evoke cost instead, with the card's
            // usual timing (flash: Briarhorn).
            if def.evoke.is_some()
                && (sorcery_timing || self.has_flash(p, def, *id))
                && self.basis_payable(
                    &CostBasis {
                        evoked: true,
                        ..self.offer_basis(p, *id, def, AltCast::None)
                    },
                    &sources,
                    &changers,
                )
                && self.targets_available(p, def.unkicked_cast_targets(), Some(*id))
            {
                options.push(Choice::CastEvoke(*id));
            }
            // CR 118.9: an alternative cost of the card's own.
            if def.alt_cost.is_some()
                && self.alt_castable(p, def, *id, sorcery_timing, &sources, &changers)
            {
                options.push(Choice::CastAlt(*id));
            }
            // CR 702.109a: cast for the dash cost instead.
            if def.dash.is_some()
                && (sorcery_timing || self.has_flash(p, def, *id))
                && self.alt_payable(p, *id, def, AltCast::Dash, &sources, &changers)
                && self.targets_available(p, def.unkicked_cast_targets(), Some(*id))
            {
                options.push(Choice::CastDash(*id));
            }
            // CR 702.185a: cast for the warp cost instead.
            if def.warp.is_some()
                && self.warp_castable(p, def, *id, sorcery_timing, &sources, &changers)
            {
                options.push(Choice::CastWarp(*id));
            }
            // CR 702.190a: cast for the sneak cost during its controller's
            // declare blockers step, an unblocked attacker to return.
            if def.sneak.is_some() && self.sneak_castable(p, def, *id, &sources) {
                options.push(Choice::CastSneak(*id));
            }
            // CR 702.188a: cast for the web-slinging cost, a tapped
            // creature to return.
            if def.web_slinging.is_some()
                && self.web_slinging_castable(p, def, *id, sorcery_timing, &sources)
            {
                options.push(Choice::CastWebSlinging(*id));
            }
            // CR 702.176a: cast for the impending cost.
            if def.impending.is_some()
                && (sorcery_timing || self.has_flash(p, def, *id))
                && self.alt_payable(p, *id, def, AltCast::Impending, &sources, &changers)
                && self.targets_available(p, def.unkicked_cast_targets(), Some(*id))
            {
                options.push(Choice::CastImpending(*id));
            }
            // CR 702.103a: cast for the bestow cost, as an Aura spell.
            if let Some(face) = def.bestow_face
                && self.bestow_castable(p, def, face, *id, sorcery_timing, &sources, &changers)
            {
                options.push(Choice::CastBestow(*id));
            }
            // CR 702.140a: cast for the mutate cost, as a mutating
            // creature spell.
            if let Some(face) = def.mutate_face
                && self.mutate_castable(p, def, face, *id, sorcery_timing, &sources, &changers)
            {
                options.push(Choice::CastMutate(*id));
            }
            // CR 702.96a: cast for the overload cost, without targets.
            if let Some(face) = def.overload_face
                && self.overload_castable(p, def, face, *id, sorcery_timing, &sources, &changers)
            {
                options.push(Choice::CastOverload(*id));
            }
            // CR 702.113a: cast for the awaken cost.
            if let Some(face) = def.awaken_face
                && self.awaken_castable(p, def, face, *id, sorcery_timing, &sources, &changers)
            {
                options.push(Choice::CastAwaken(*id));
            }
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
        // "You may cast this card from exile." (Khan, Vengeful Heart; CR
        // 601.3): a face-up card its owner may cast, for its costs.
        if ps.exile_cast_cards > 0 {
            for id in &ps.exile {
                let o = &self.objects[*id];
                let def = self.pool.get(o.def);
                if def.exile_cast
                    && o.kind == crate::state::ObjKind::Card
                    && !o.exiled_face_down()
                    && !options.contains(&Choice::Cast(*id))
                    && self.castable(p, def, *id, sorcery_timing, &sources, &changers)
                {
                    options.push(Choice::Cast(*id));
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
        // CR 715.3d: a card on an adventure may be cast from exile (its
        // main face).
        if ps.adventures_in_exile > 0 {
            for id in &ps.exile {
                let o = &self.objects[*id];
                // CR 702.143a: a foretold card, on a later turn, for its
                // foretell cost.
                if o.alt == AltCast::Foretold {
                    let def = self.pool.get(o.def);
                    let later = !self
                        .exile_casts
                        .as_ref()
                        .is_some_and(|e| e.foretold_this_turn.contains(id));
                    let timing_ok =
                        sorcery_timing || def.is_instant() || self.has_flash(p, def, *id);
                    if timing_ok && later && self.exile_castable(p, *id, AltCast::Foretell) {
                        options.push(Choice::Cast(*id));
                    }
                    // A foretold modal double-faced card may be cast as
                    // either face, for that face's foretell cost (Dream
                    // Devourer's rulings; CR 712.11b).
                    if def.layout == Layout::ModalDfc
                        && let Some(&back) = def.faces.first()
                    {
                        let bd = self.pool.get(back);
                        let timing_ok =
                            sorcery_timing || bd.is_instant() || self.has_flash(p, bd, *id);
                        if timing_ok
                            && later
                            && self.exile_castable_as(p, *id, AltCast::Foretell, back)
                        {
                            options.push(Choice::CastFace { card: *id, face: 0 });
                        }
                    }
                    continue;
                }
                // CR 701.65a: an airbent card, for {2}, with its usual
                // timing; a land can't be played this way.
                if o.alt == AltCast::Airbent {
                    let def = self.pool.get(o.def);
                    let timing_ok =
                        sorcery_timing || def.is_instant() || self.has_flash(p, def, *id);
                    if timing_ok && !def.is_land() && self.exile_castable(p, *id, AltCast::Airbend)
                    {
                        options.push(Choice::Cast(*id));
                    }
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
                        && self.exile_castable(p, *id, AltCast::Free)
                    {
                        options.push(Choice::Cast(*id));
                    }
                    continue;
                }
                if !o.cast.adventure() {
                    continue;
                }
                let def = self.pool.get(o.def);
                // CR 715.3d: a land on an adventure is played, not cast.
                if def.is_land() {
                    if sorcery_timing && self.may_play_another_land(p) {
                        options.push(Choice::PlayLand(*id));
                    }
                    continue;
                }
                if self.castable(p, def, *id, sorcery_timing, &sources, &changers) {
                    options.push(Choice::Cast(*id));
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
                // "you may play it if you control a Kavu": judged now; "if
                // it's an instant or sorcery spell" is about the card.
                if let Some(c) = pe.cond
                    && !self.condition_for(self.pool.condition(c), p, pe.source, Some(pe.card))
                {
                    continue;
                }
                let def = self.pool.get(o.def);
                if def.layout == Layout::ModalDfc
                    && let Some(&back) = def.faces.first()
                    && pe.allows_face(Some(0))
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
                if def.is_land() {
                    if sorcery_timing
                        && self.may_play_another_land(p)
                        && !pe.cast_only
                        && !options.contains(&Choice::PlayLand(pe.card))
                    {
                        options.push(Choice::PlayLand(pe.card));
                    }
                    continue;
                }
                // "... without paying its mana cost", with its usual
                // timing; "pay life equal to its mana value rather than
                // pay its mana cost" (CR 119.4: with that much life).
                // "... by waterbending {X} rather than paying its mana
                // cost" (CR 118.9: only that way).
                // "You may cast Equipment spells this way without paying
                // their mana costs." (Nahiri, Forged in Fury).
                let free = pe.free || (pe.rider.free_equipment && def.is_equipment());
                if free || pe.rider.life || pe.rider.waterbend {
                    let alt = if free {
                        AltCast::Free
                    } else if pe.rider.waterbend {
                        AltCast::Waterbend
                    } else {
                        AltCast::PayLife
                    };
                    let mv = def.mana_cost.mana_value();
                    if pe.allows_face(None)
                        && (sorcery_timing || def.is_instant() || self.has_flash(p, def, pe.card))
                        && (alt != AltCast::PayLife
                            || self.payable_cost_life(p) >= i32::try_from(mv).unwrap_or(i32::MAX))
                        && self.exile_castable(p, pe.card, alt)
                        && !options.contains(&Choice::Cast(pe.card))
                    {
                        options.push(Choice::Cast(pe.card));
                    }
                    // "... without paying their mana costs" as an Adventure
                    // (CR 715.3): Stomp from Narset's exile.
                    if pe.free
                        && !def.faces.is_empty()
                        && matches!(def.layout, Layout::Adventure | Layout::Omen | Layout::Split)
                    {
                        for (i, f) in def.faces.iter().enumerate() {
                            let face = self.pool.get(*f);
                            if !pe.allows_face(Some(i))
                                || face.keywords.contains(Keyword::Aftermath)
                                || (def.layout == Layout::Split && i >= 2)
                            {
                                continue;
                            }
                            let choice = Choice::CastFace {
                                card: pe.card,
                                face: u8::try_from(i).unwrap_or(0),
                            };
                            if (sorcery_timing
                                || face.is_instant()
                                || self.has_flash(p, face, pe.card))
                                && self.exile_castable_as(p, pe.card, AltCast::Free, *f)
                                && !options.contains(&choice)
                            {
                                options.push(choice);
                            }
                        }
                    }
                    continue;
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
                if self.castable(p, def, pe.card, sorcery_timing, &sources, &changers)
                    && !pe.adventure
                    && pe.allows_face(None)
                    && !options.contains(&Choice::Cast(pe.card))
                {
                    options.push(Choice::Cast(pe.card));
                }
                // CR 118.9: for an alternative cost a permanent gives it
                // ("Once each turn, you may pay {0} rather than pay the
                // mana cost for a spell you cast from exile.").
                if self.pool.alt_grants
                    && !changers.is_empty()
                    && !pe.adventure
                    && pe.allows_face(None)
                    && o.zone == Zone::Exile
                    && !options.contains(&Choice::CastAlt(pe.card))
                    && self.granted_alt_castable(
                        p,
                        def,
                        pe.card,
                        sorcery_timing,
                        &sources,
                        &changers,
                    )
                {
                    options.push(Choice::CastAlt(pe.card));
                }
                // CR 702.96a, 118.9a: the card's own overload cost. A
                // permission to play it that waives no cost leaves the
                // player this alternative one (Mizzium Mortars exiled by
                // Chandra, Pyromaster).
                if let Some(face) = def.overload_face
                    && !pe.adventure
                    && pe.allows_face(None)
                    && o.zone == Zone::Exile
                    && !options.contains(&Choice::CastOverload(pe.card))
                    && self.overload_castable(
                        p,
                        def,
                        face,
                        pe.card,
                        sorcery_timing,
                        &sources,
                        &changers,
                    )
                {
                    options.push(Choice::CastOverload(pe.card));
                }
            }
        }
        // CR 607.2a, 601.3: cards exiled with a permanent whose ability
        // lets its controller play them ("You may cast spells from among
        // cards exiled with this creature").
        if !self.linked_exiles.is_empty() || self.counter_play_sources > 0 {
            for (card, land_ok, spell_ok, flash) in self.exiled_permissions(p) {
                let def = self.pool.get(self.objects[card].def);
                if def.is_land() {
                    if land_ok
                        && sorcery_timing
                        && self.may_play_another_land(p)
                        && !options.contains(&Choice::PlayLand(card))
                    {
                        options.push(Choice::PlayLand(card));
                    }
                } else if spell_ok && !options.contains(&Choice::Cast(card)) {
                    // "If you cast a spell this way, pay life equal to its
                    // mana value rather than pay its mana cost." (CR 118.9,
                    // 119.4: with that much life).
                    let more = self.linked_permission(p, card);
                    // "... by removing three counters from among creatures
                    // you control" (CR 601.2b): payable only with them.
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
                    let ok = counters_ok
                        && if more.free {
                            // "... without paying its mana cost" (CR 118.9).
                            (sorcery_timing
                                || flash
                                || def.is_instant()
                                || self.has_flash(p, def, card))
                                && self.exile_castable(p, card, AltCast::Free)
                        } else if more.life {
                            let mv = def.mana_cost.mana_value();
                            (sorcery_timing
                                || flash
                                || def.is_instant()
                                || self.has_flash(p, def, card))
                                && self.payable_cost_life(p)
                                    >= i32::try_from(mv).unwrap_or(i32::MAX)
                                && self.exile_castable(p, card, AltCast::PayLife)
                        } else {
                            self.castable(
                                p,
                                def,
                                card,
                                sorcery_timing || flash,
                                &sources,
                                &changers,
                            )
                        };
                    if ok {
                        options.push(Choice::Cast(card));
                    }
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
                if self.pool.get(self.objects[*id].def).is_land()
                    && !options.contains(&Choice::PlayLand(*id))
                {
                    options.push(Choice::PlayLand(*id));
                }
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
                    && !options.contains(&Choice::PlayLand(*id))
                {
                    options.push(Choice::PlayLand(*id));
                }
            }
        }
        // CR 702.170a: "You may plot nonland cards from the top of your
        // library." (Fblthp), as a sorcery.
        if self.player_static_sources > 0
            && sorcery_timing
            && let Some(&top) = ps.library.last()
            && let Some(cost) = self.top_plot_cost(p, top)
            && self.payable(
                p,
                &sources,
                &ps.mana_pool,
                &cost.requirements(0),
                ps.life,
                None,
            )
        {
            options.push(Choice::Plot(top));
        }
        // CR 601.3, 305.1: the top card of the library, by a permanent's
        // permission ("You may cast creature spells from the top of your
        // library").
        if (self.top_play_sources > 0 || !self.top_grants.is_empty())
            && let Some(&top) = ps.library.last()
        {
            let perms = self.top_permissions(p, top);
            if !perms.is_empty() {
                let def = self.pool.get(self.objects[top].def);
                if def.is_land() {
                    if sorcery_timing && self.may_play_another_land(p) {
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
            // CR 715.3, 709.3: its Adventure, Omen, or other half, when a
            // permission covers the spell that face would be.
            let def = self.pool.get(self.objects[top].def);
            if !def.faces.is_empty()
                && matches!(def.layout, Layout::Adventure | Layout::Omen | Layout::Split)
            {
                for (i, f) in def.faces.iter().enumerate() {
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
                }
            }
        }
        // "Once during each of your turns, you may cast a spell from your
        // hand or the top of your library without paying its mana cost."
        // (One with the Multiverse), with the usual timing.
        if free_from_hand
            && let Some(&top) = ps.library.last()
            && !self.pool.get(self.objects[top].def).is_land()
            && (sorcery_timing || {
                let def = self.pool.get(self.objects[top].def);
                def.is_instant() || self.has_flash(p, def, top)
            })
            && self.free_cast_permission(p, top).is_some()
            && self.exile_castable(p, top, AltCast::Free)
        {
            options.push(Choice::CastFree(top));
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
            } else if def.flashback.is_none() && castable_as(def) {
                options.push(Choice::Cast(*id));
            }
        }
        // "Creature cards in your graveyard gain \"You may cast this card
        // from your graveyard\" until end of turn.": for its costs, with its
        // usual timing (CR 601.3).
        for id in &self.granted_graveyard_cast {
            let Some(o) = self.objects.get(*id) else {
                continue;
            };
            if o.zone != Zone::Graveyard || o.owner != p || options.contains(&Choice::Cast(*id)) {
                continue;
            }
            let def = self.pool.get(o.def);
            if !def.is_land() && self.castable(p, def, *id, sorcery_timing, &sources, &changers) {
                options.push(Choice::Cast(*id));
            }
        }
        // CR 702.180a: a card given harmonize, its harmonize cost its mana
        // cost.
        for id in &self.granted_harmonize {
            let Some(o) = self.objects.get(*id) else {
                continue;
            };
            let def = self.pool.get(o.def);
            if o.zone == Zone::Graveyard && o.owner == p && def.harmonize.is_none() {
                self.harmonize_options(
                    p,
                    def,
                    *id,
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
                        def,
                        *id,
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
                if def.flashback.is_none() {
                    // A land's mayhem: "You may play this card from your
                    // graveyard if you discarded it this turn. Timing rules
                    // still apply." (CR 305.1).
                    if def.mayhem.is_some() && def.is_land() {
                        if sorcery_timing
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
                let instant_speed = def.is_instant() || self.has_flash(p, def, *id);
                if !(instant_speed || sorcery_timing) {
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
                    self.cost_option_payable(p, fb, *id, &sources, req, false)
                } else {
                    self.additional_payable(p, fb, *id)
                }) {
                    continue;
                }
                let targets_ok = match def.modes() {
                    Some(modes) => modes
                        .iter()
                        .any(|m| self.targets_available(p, &m.targets, Some(*id))),
                    None => self.spell_targets_available(p, def, *id),
                };
                if targets_ok {
                    options.push(Choice::Cast(*id));
                }
            }
        }
        self.activation_options(p, sorcery_timing, &sources, &mut options);
        if !self.player_rules.is_empty() {
            self.forbid_by_player_rules(p, &mut options);
        }
        // "... they can't play cards from their hand" (Memory Vessel).
        if !self.rules.is_empty() && self.rule_in_force(crate::card::RuleKind::NoPlayFromHand) {
            let objects = &self.objects;
            let in_hand = |id: &ObjId| objects.get(*id).is_some_and(|o| o.zone == Zone::Hand);
            options.retain(|c| match c {
                Choice::PlayLand(id)
                | Choice::Cast(id)
                | Choice::CastEvoke(id)
                | Choice::CastDash(id)
                | Choice::CastFree(id)
                | Choice::CastPermitted(id)
                | Choice::CastWarp(id)
                | Choice::CastSneak(id)
                | Choice::CastWebSlinging(id)
                | Choice::CastImpending(id)
                | Choice::CastHarmonize { card: id, .. }
                | Choice::CastAlt(id)
                | Choice::CastFaceDown(id)
                | Choice::CastBestow(id)
                | Choice::CastMutate(id) => !in_hand(id),
                Choice::CastFace { card, .. } => !in_hand(card),
                _ => true,
            });
        }
        // "Spells with the chosen name can't be cast." (CR 201.3); "lands
        // with the chosen name can't be played" (Conjurer's Ban).
        if self.player_static_sources > 0
            || !self.name_rules.is_empty()
            || !self.hand_only_casts.is_empty()
            || !self.cast_bans.is_empty()
        {
            let banned = |def: crate::card::CardRef| {
                self.name_cant_be_cast(def, p) || self.spell_cant_be_cast(def, p)
            };
            let lands_banned = self.lands_banned(p);
            let unplayable = |def: crate::card::CardRef| {
                lands_banned || !self.name_rules.is_empty() && self.name_cant_be_played(def, p)
            };
            options.retain(|c| match c {
                Choice::PlayLand(id) => !self.objects.get(*id).is_some_and(|o| unplayable(o.def)),
                Choice::CastFace { card, face } if self.land_face(*card, *face).is_some() => {
                    !self.objects.get(*card).is_some_and(|o| {
                        self.pool
                            .get(o.def)
                            .faces
                            .get(usize::from(*face))
                            .is_some_and(|f| unplayable(*f))
                    })
                }
                // CR 715.3a-b, 712.11c: judged as the face being cast.
                Choice::CastFace { card, face } => !self.objects.get(*card).is_some_and(|o| {
                    self.cast_from_hand_only(*card, p)
                        || self
                            .pool
                            .get(o.def)
                            .faces
                            .get(usize::from(*face))
                            .is_some_and(|f| banned(*f) || self.cast_from_banned_as(*card, *f))
                }),
                Choice::Cast(id)
                | Choice::CastEvoke(id)
                | Choice::CastDash(id)
                | Choice::CastFree(id)
                | Choice::CastPermitted(id)
                | Choice::CastWarp(id)
                | Choice::CastSneak(id)
                | Choice::CastAlt(id)
                | Choice::CastBestow(id)
                | Choice::CastMutate(id)
                | Choice::CastOverload(id)
                | Choice::CastAwaken(id)
                | Choice::CastWebSlinging(id)
                | Choice::CastImpending(id)
                | Choice::CastHarmonize { card: id, .. } => {
                    !self.objects.get(*id).is_some_and(|o| banned(o.def))
                        && !self.cast_from_banned(*id)
                        && !self.cast_from_hand_only(*id, p)
                }
                // CR 702.146a: cast transformed, as its back face.
                Choice::CastDisturb(id) => !self.objects.get(*id).is_some_and(|o| {
                    self.cast_from_hand_only(*id, p)
                        || self
                            .pool
                            .get(o.def)
                            .faces
                            .get(1)
                            .copied()
                            .is_some_and(|f| banned(f) || self.cast_from_banned_as(*id, f))
                }),
                _ => true,
            });
        }
        // "Your opponents can't cast spells from anywhere other than their
        // hands.", "You can't play lands or cast spells from your hand."
        // (CR 601.3, 305.1).
        if self.player_static_sources > 0 {
            let (hand, other) = self.play_from_bans(p);
            if hand || other {
                let objects = &self.objects;
                let banned = |id: &ObjId| {
                    objects
                        .get(*id)
                        .is_some_and(|o| if o.zone == Zone::Hand { hand } else { other })
                };
                options.retain(|c| match c {
                    Choice::PlayLand(id) => {
                        !(hand && objects.get(*id).is_some_and(|o| o.zone == Zone::Hand))
                    }
                    Choice::CastFace { card, face } if self.land_face(*card, *face).is_some() => {
                        !(hand && objects.get(*card).is_some_and(|o| o.zone == Zone::Hand))
                    }
                    Choice::Cast(id)
                    | Choice::CastEvoke(id)
                    | Choice::CastDash(id)
                    | Choice::CastFree(id)
                    | Choice::CastPermitted(id)
                    | Choice::CastWarp(id)
                    | Choice::CastSneak(id)
                    | Choice::CastWebSlinging(id)
                    | Choice::CastImpending(id)
                    | Choice::CastHarmonize { card: id, .. }
                    | Choice::CastAlt(id)
                    | Choice::CastFaceDown(id)
                    | Choice::CastBestow(id)
                    | Choice::CastMutate(id)
                    | Choice::CastOverload(id)
                    | Choice::CastAwaken(id)
                    | Choice::CastDisturb(id) => !banned(id),
                    Choice::CastFace { card, .. } => !banned(card),
                    _ => true,
                });
            }
        }
        // "Your opponents can't cast spells during your turn.", "Each
        // player can't cast more than one spell each turn." (CR 101.2).
        if self.cast_forbidden(p) {
            options.retain(|c| match c {
                Choice::CastFace { card, face } => self.land_face(*card, *face).is_some(),
                Choice::Cast(_)
                | Choice::CastEvoke(_)
                | Choice::CastDash(_)
                | Choice::CastFree(_)
                | Choice::CastPermitted(_)
                | Choice::CastWarp(_)
                | Choice::CastSneak(_)
                | Choice::CastImpending(_)
                | Choice::CastWebSlinging(_)
                | Choice::CastHarmonize { .. }
                | Choice::CastAlt(_)
                | Choice::CastBestow(_)
                | Choice::CastMutate(_)
                | Choice::CastOverload(_)
                | Choice::CastAwaken(_)
                | Choice::CastDisturb(_)
                | Choice::CastFaceDown(_) => false,
                _ => true,
            });
        }
        // CR 702.61a: with a split second spell on the stack, no spells
        // are cast and no abilities other than mana abilities activated;
        // special actions remain (CR 702.61b).
        if !self.stack.is_empty()
            && self.stack.iter().any(|s| {
                self.objects.get(*s).is_some_and(|o| {
                    self.pool
                        .get(o.def)
                        .keywords
                        .contains(crate::card::Keyword::SplitSecond)
                        // "Instant and sorcery spells you control have
                        // split second."
                        || (((self.pool.stack_grants && self.cost_change_sources > 0)
                            || !self.spell_gains.is_empty())
                            && self
                                .stack_spell_keywords(*s)
                                .contains(crate::card::Keyword::SplitSecond))
                })
            })
        {
            options.retain(|c| {
                matches!(
                    c,
                    Choice::TurnFaceUp(_)
                        | Choice::Unlock { .. }
                        | Choice::IgnoreSearchBan(_)
                        | Choice::Suspend(_)
                        | Choice::Foretell(_)
                        | Choice::Plot(_)
                )
            });
        }
        // "Your opponents can't play land cards from graveyards." (Tomik,
        // Distinguished Advokist).
        if self.player_static_sources > 0
            && options.iter().any(|c| {
                matches!(c, Choice::PlayLand(id)
                    if self.objects.get(*id).is_some_and(|o| o.zone == Zone::Graveyard))
            })
            && self.player_statics().any(|(who, k)| {
                who != p && k == crate::card::PlayerStaticKind::OpponentsNoGraveyardLands
            })
        {
            options.retain(|c| {
                !matches!(c, Choice::PlayLand(id)
                    if self.objects.get(*id).is_some_and(|o| o.zone == Zone::Graveyard))
            });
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
        self.eval_num_trigger_amount(n, source, controller, trigger_obj, 0)
    }

    /// `eval_num_triggered` with the triggering event's amount ("target
    /// creature card with mana value X or less, where X is the amount of
    /// damage this creature dealt to that player", Venerable Warsinger).
    pub(crate) fn eval_num_trigger_amount(
        &self,
        n: crate::card::Num,
        source: ObjId,
        controller: PlayerId,
        trigger_obj: Option<ObjId>,
        trigger_amount: u32,
    ) -> u32 {
        let ctx = EffectCtx {
            source,
            controller,
            targets: Vec::new(),
            division: Vec::new(),
            legal: Vec::new(),
            trigger_obj,
            trigger_player: None,
            trigger_other: None,
            trigger_amount,
            created: None,
            revealed: Vec::new(),
            x: 0,
            did: true,
            chosen: Chosen::None,
            couldnt: 0,
            created_tokens: SmallVec::new(),
            counts: None,
            echo_free: false,
            source_left: false,
        };
        self.eval_num(n, &ctx)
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
        let ctx = EffectCtx {
            source,
            controller,
            targets: Vec::new(),
            division: Vec::new(),
            legal: Vec::new(),
            trigger_obj: None,
            trigger_player: None,
            trigger_other: None,
            trigger_amount: 0,
            created: None,
            revealed: Vec::new(),
            x: 0,
            did: true,
            chosen: Chosen::None,
            couldnt: 0,
            created_tokens: SmallVec::new(),
            counts: None,
            echo_free: false,
            source_left: false,
        };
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
    /// card granted it ("Each Angel you control gains '{T}: Destroy target
    /// creature with power less than this creature's power'", Firja's
    /// Retribution), judged as its targets are chosen.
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

    /// The definition whose counts `n` indexes, when it is a count of
    /// "other" permanents ("for each other attacking creature"): such a
    /// count in "each attacking creature gets +1/+0 for each other
    /// attacking creature" (Run) or "it gets +1/+1 for each other creature
    /// you control" (Sigil of Valor) excludes each recipient, not the
    /// spell or the Equipment.
    fn other_relative_count(
        &self,
        n: crate::card::Num,
        ctx: &EffectCtx,
    ) -> Option<crate::card::CardRef> {
        use crate::card::CountExpr;
        fn other(e: &CountExpr) -> bool {
            match e {
                CountExpr::Permanents(f) => f.relation == crate::card::Relation::Other,
                CountExpr::Times(_, inner) | CountExpr::Plus(_, inner) => other(inner),
                _ => false,
            }
        }
        let crate::card::Num::Count(i) = n else {
            return None;
        };
        let def = ctx.counts.or_else(|| {
            self.objects
                .get(ctx.source)
                .map(|o| o.def)
                .or_else(|| self.lki.get(&ctx.source).map(|l| l.object.def))
        })?;
        self.pool
            .get(def)
            .counts
            .get(i as usize)
            .is_some_and(other)
            .then_some(def)
    }

    /// Whether `n` is the per-recipient `CountExpr::PowerOverBase`.
    fn is_power_over_base(&self, n: crate::card::Num, ctx: &EffectCtx) -> bool {
        let crate::card::Num::Count(i) = n else {
            return false;
        };
        let def = ctx.counts.or_else(|| {
            self.objects
                .get(ctx.source)
                .map(|o| o.def)
                .or_else(|| self.lki.get(&ctx.source).map(|l| l.object.def))
        });
        def.and_then(|d| self.pool.get(d).counts.get(i as usize))
            .is_some_and(|e| matches!(e, crate::card::CountExpr::PowerOverBase))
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
        let ctx = EffectCtx {
            source: spell,
            controller: player,
            targets: Vec::new(),
            division: Vec::new(),
            legal: Vec::new(),
            trigger_obj: None,
            trigger_player: None,
            trigger_other: None,
            trigger_amount: 0,
            created: None,
            revealed: Vec::new(),
            x: 0,
            did: true,
            chosen: Chosen::None,
            couldnt: 0,
            created_tokens: SmallVec::new(),
            counts: None,
            echo_free: false,
            source_left: false,
        };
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
            CountExpr::ExiledWith(f) => self.count_exiled_with(ctx.source, f.as_ref(), you),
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
                // filter's other qualities judge each crew member, as it
                // is or last existed.
                let mut g = crate::card::ObjFilter::clone(f);
                g.combat_with = None;
                let any = g == crate::card::ObjFilter::default();
                self.crewed
                    .iter()
                    .filter(|(v, c)| {
                        *v == ctx.source
                            && (any || {
                                let controller = self
                                    .objects
                                    .get(*c)
                                    .map(|o| o.controller)
                                    .or_else(|| self.lki.get(c).map(|l| l.object.controller));
                                controller.is_some_and(|p| {
                                    self.characteristics_or_lki(*c).is_some_and(|ch| {
                                        g.matches(
                                            *c,
                                            p,
                                            &ch,
                                            Some(ctx.source),
                                            Some(ctx.controller),
                                        )
                                    })
                                })
                            })
                    })
                    .count()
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
                self.battlefield
                    .iter()
                    .filter(|id| {
                        let o = &self.objects[**id];
                        let side = if f.status.that_owns {
                            o.owner
                        } else {
                            o.controller
                        };
                        that.is_none_or(|p| side == p)
                            && (!all_targets || players.contains(&o.controller))
                            && (!f.status.you_own || o.owner == you)
                            && (!f.status.not_own || o.owner != you)
                            && match was {
                                Some(w) => w.contains(*id),
                                None => host.is_none_or(|h| h.is_some() && o.attached_to == h),
                            }
                            && (!to_you || o.attached_player() == Some(you))
                            && self.characteristics(**id).is_some_and(|c| {
                                f.matches(**id, o.controller, &c, Some(ctx.source), Some(you))
                            })
                            && self.status_ok(f, **id)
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
            CountExpr::TriggerYourAuras => ctx.trigger_obj.map_or(0, |t| {
                let aura = crate::card::Subtype::AURA;
                self.battlefield
                    .iter()
                    .filter(|id| {
                        let o = &self.objects[**id];
                        o.attached_to == Some(t)
                            && o.controller == you
                            && self
                                .characteristics(**id)
                                .is_some_and(|c| c.has_subtype(aura))
                    })
                    .count()
                    + self
                        .lki
                        .values()
                        .filter(|l| {
                            l.object.attached_to == Some(t)
                                && l.object.controller == you
                                && l.characteristics.has_subtype(aura)
                        })
                        .count()
            }),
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
            CountExpr::CardsInHand => self.player(you).hand.len(),
            CountExpr::CardsInLibrary => self.player(you).library.len(),
            CountExpr::OpponentMostCards => self
                .players_in_game()
                .filter(|p| *p != you)
                .map(|p| self.player(p).hand.len())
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
                let mut seen: Vec<&crate::mana::ManaCost> = Vec::new();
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
                        let cost = self.mana_cost_of(o);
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
            CountExpr::ItsBushido => {
                return self
                    .characteristics(ctx.source)
                    .map_or(0, |c| self.pool.bushido_points(c.abilities.iter().copied()));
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
                let Some(me) = self.characteristics(it) else {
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
                if self.pool.is_face_down(me.def) {
                    return 0;
                }
                let f = &*self.chosen_filter(f, ctx);
                self.battlefield
                    .iter()
                    .filter(|id| {
                        **id != it
                            && self.characteristics(**id).is_some_and(|c| {
                                c.name == me.name
                                    && !self.pool.is_face_down(c.def)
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
            // filtered entered count less the triggering permanent, only
            // while it still matches the filter (it may have stopped being
            // a Zombie).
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
                // As `turn_count` judges each entered permanent: as it is
                // now, or as it last existed.
                let counted = self.entered_this_turn.iter().any(|&(controller, id)| {
                    id == t
                        && match self.objects.get(id) {
                            Some(_) => self.characteristics(id),
                            None => self.lki.get(&id).map(|l| l.characteristics),
                        }
                        .is_some_and(|ch| {
                            f.matches(id, controller, &ch, Some(ctx.source), Some(you))
                        })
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
            CountExpr::SourcePower => {
                return self
                    .characteristics_or_lki(ctx.source)
                    .map_or(0, |c| u32::try_from(c.power().max(0)).unwrap_or(0));
            }
            CountExpr::TargetStat { n, toughness } => {
                return match ctx.targets.get(*n) {
                    Some(Target::Object(id)) => self.characteristics_or_lki(*id).map_or(0, |c| {
                        let v = if *toughness { c.toughness() } else { c.power() };
                        u32::try_from(v.max(0)).unwrap_or(0)
                    }),
                    _ => 0,
                };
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
                            let c = self.base_characteristics(o);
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
                log.moved
                    .iter()
                    .filter(|m| {
                        m.is(*verb)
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
                        u32::try_from(self.player(h.controller).hand.len()).unwrap_or(0)
                    });
            }
            CountExpr::ChosenHand { .. } if ctx.chosen.player().is_some() => {
                return ctx
                    .chosen
                    .player()
                    .map_or(0, |p| u32::try_from(self.player(p).hand.len()).unwrap_or(0));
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
                    .map_or(0, |p| u32::try_from(self.player(p).hand.len()).unwrap_or(0));
            }
            CountExpr::Their(what) => {
                let Some(p) = self.acting() else {
                    return 0;
                };
                let ps = self.player(p);
                match what {
                    crate::card::PlayerCount::Hand => ps.hand.len(),
                    crate::card::PlayerCount::Library => ps.library.len(),
                    crate::card::PlayerCount::Graveyard => self.cards_in_graveyard(p),
                    crate::card::PlayerCount::Life => {
                        return u32::try_from(ps.life.max(0)).unwrap_or(0);
                    }
                    crate::card::PlayerCount::LifeLostThisTurn => {
                        return self.tallied(crate::card::TurnEvent::LifeLost, p);
                    }
                    crate::card::PlayerCount::Poison => return ps.poison,
                    crate::card::PlayerCount::Drawn => {
                        return self.tallied(crate::card::TurnEvent::Drew, p);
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
            CountExpr::CardManaValue => {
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
                    .filter(|l| l.source == ctx.source)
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
                    .filter_map(|t| {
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
                let Some(Target::Object(id)) = ctx.targets.get(*n) else {
                    return 0;
                };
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
                let f = &*self.chosen_filter(f, ctx);
                // "the greatest power among creatures they control" after
                // "target player" (`they 1 control`, Inscription of
                // Abundance): that player's.
                let Some(that) = self.that_player_in(f, ctx) else {
                    return 0;
                };
                let best = self
                    .battlefield
                    .iter()
                    .filter_map(|id| {
                        let o = &self.objects[*id];
                        if that.is_some_and(|p| o.controller != p) {
                            return None;
                        }
                        let c = self.characteristics(*id)?;
                        (f.matches(*id, o.controller, &c, Some(ctx.source), Some(you))
                            && self.status_ok(f, *id))
                        .then(|| c.power())
                    })
                    .max()
                    .unwrap_or(0);
                return u32::try_from(best.max(0)).unwrap_or(0);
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
                let mut names: SmallVec<[&str; 8]> = SmallVec::new();
                for id in &self.battlefield {
                    let o = &self.objects[*id];
                    if let Some(c) = self.characteristics(*id)
                        && f.matches(*id, o.controller, &c, Some(ctx.source), Some(you))
                        && self.status_ok(f, *id)
                    {
                        let name = self.name_of(*id);
                        if !name.is_empty() && !names.contains(&name) {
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
                let mut names: SmallVec<[(&str, usize); 8]> = SmallVec::new();
                for id in &self.battlefield {
                    let o = &self.objects[*id];
                    if let Some(c) = self.characteristics(*id)
                        && f.matches(*id, o.controller, &c, Some(ctx.source), Some(you))
                        && self.status_ok(f, *id)
                    {
                        let name = self.name_of(*id);
                        if name.is_empty() {
                            continue;
                        }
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
                    _ => self.chosen_color_of(ctx.source),
                };
                return c.map_or(0, |c| {
                    self.devotion(you, crate::mana::ColorSet::default().with(c))
                });
            }
            CountExpr::UnspentMana(c) => return self.unspent_mana_of(you, *c),
            CountExpr::TargetLibrary(n) => match ctx.targets.get(*n) {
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
                let chosen = match self.objects.get(ctx.source).map(|o| o.chosen) {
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
            CountExpr::TargetSpent(n) => match ctx.targets.get(*n) {
                Some(Target::Object(id)) => {
                    self.spent_on(*id).count(crate::card::SpentKind::Total) as usize
                }
                _ => 0,
            },
            CountExpr::TargetColors(n) => match ctx.targets.get(*n) {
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
                    .map(|o| o.def)
                    .or_else(|| self.lki.get(&spell).map(|l| l.object.def));
                let casts = &self.cast_this_turn;
                // Its own cast: that spell's, else the latest of that card
                // by you.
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
            CountExpr::SourceToughness => {
                return self
                    .characteristics_or_lki(ctx.source)
                    .map_or(0, |c| u32::try_from(c.toughness().max(0)).unwrap_or(0));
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
                return ctx.trigger_obj.map_or(0, |id| self.stat_value(id, *stat));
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
            // CR 608.2h: the moved object as it last existed.
            CountExpr::MovedStat {
                verb,
                stat,
                total: true,
                ..
            } => {
                return self.this_way.as_ref().map_or(0, |log| {
                    log.moved
                        .iter()
                        .filter(|m| m.is(*verb))
                        .map(|m| self.stat_value(m.old, *stat))
                        .sum()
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
                        .map(|m| self.stat_value(m.old, *stat))
                        .max()
                        .unwrap_or(0)
                });
            }
            CountExpr::MovedStat { verb, stat, .. } => {
                return self.this_way.as_ref().map_or(0, |log| {
                    log.moved.iter().find(|m| m.is(*verb)).map_or(0, |m| {
                        // Station's "the tapped creature's power" (the only
                        // tapped stat): Tapestry Warden's creatures station
                        // using their toughness (CR 702.184a).
                        let stat = if *verb == crate::card::ThisWay::Tapped
                            && *stat == crate::card::Stat::Power
                            && self
                                .characteristics_or_lki(m.old)
                                .is_some_and(|c| c.has(Keyword::StationsToughness))
                        {
                            crate::card::Stat::Toughness
                        } else {
                            *stat
                        };
                        self.stat_value(m.old, stat)
                    })
                });
            }
            CountExpr::TargetHand(n) => match ctx.targets.get(*n) {
                Some(Target::Player(p)) => self.player(*p).hand.len(),
                _ => 0,
            },
            CountExpr::TargetPoison(n) => match ctx.targets.get(*n) {
                Some(Target::Player(p)) => return self.player(*p).poison,
                _ => 0,
            },
            CountExpr::TargetExile(n) => match ctx.targets.get(*n) {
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
            CountExpr::Sum(a, b) => {
                return self
                    .eval_count(a, ctx)
                    .saturating_add(self.eval_count(b, ctx));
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
                let p = ctx
                    .trigger_obj
                    .and_then(|a| self.combat.as_ref()?.attacker(a).map(|at| at.attacking))
                    .and_then(|t| match t {
                        Target::Player(p) => Some(p),
                        Target::Object(o) => self.objects.get(o).map(|o| o.controller),
                    })
                    .unwrap_or_else(|| self.opponent(ctx.controller));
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
                    .map_or(0, |log| if *excess { log.excess } else { log.damage });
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
                .filter(|p| *p != you && self.player(*p).hand.len() <= *n as usize)
                .count(),
            CountExpr::OpponentsMoreCards => {
                let mine = self.player(you).hand.len();
                self.players_in_game()
                    .filter(|p| *p != you && self.player(*p).hand.len() > mine)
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
                return self
                    .eval_count(a, ctx)
                    .saturating_sub(self.eval_count(b, ctx));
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
                .map(|p| self.player(p).hand.len())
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
                let p = match ctx.targets.get(*n) {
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
                    self.player(p).hand.len()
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

    /// An object's power, toughness, or mana value, as it last existed if
    /// it has left its zone (CR 608.2h); a negative value counts as 0.
    fn stat_value(&self, id: ObjId, stat: crate::card::Stat) -> u32 {
        use crate::card::Stat;
        match stat {
            Stat::Power | Stat::Toughness => self.characteristics_or_lki(id).map_or(0, |c| {
                let v = if stat == Stat::Power {
                    c.power()
                } else {
                    c.toughness()
                };
                u32::try_from(v.max(0)).unwrap_or(0)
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
                    self.mana_value(o) + self.x_of(id) * u32::try_from(xs).unwrap_or(0)
                })
            }
        }
    }

    /// The kind of counter the controller removes from `id` ("remove a
    /// counter from ..."): asked when it has more than one kind.
    fn choose_counter_kind(&mut self, ctx: &EffectCtx, id: ObjId) -> Option<CounterKind> {
        let kinds: SmallVec<[CounterKind; 4]> = self.objects[id]
            .counters
            .iter()
            .filter(|(_, n)| *n > 0)
            .map(|(k, _)| *k)
            .collect();
        if kinds.len() <= 1 {
            return kinds.first().copied();
        }
        let def = self
            .objects
            .get(ctx.source)
            .or_else(|| self.lki.get(&ctx.source).map(|l| &l.object))
            .map(|o| o.def)?;
        let options: Vec<Choice> = (0..kinds.len()).map(Choice::Mode).collect();
        let labels = kinds
            .iter()
            .map(|k| format!("remove a {}", crate::decision::counter_label(*k)))
            .collect();
        let i = self.choose_mid_labeled(
            ctx.controller,
            DecisionKind::ChooseOption { def },
            options,
            labels,
        );
        kinds.get(i).copied()
    }

    /// What `Effect::ChooseAct` may act on, for its controller.
    #[allow(clippy::too_many_lines)] // one arm per act
    fn act_candidates(
        &self,
        ctx: &EffectCtx,
        act: crate::card::ChooseAct,
        filter: &crate::card::ObjFilter,
    ) -> Vec<ObjId> {
        use crate::card::ChooseAct;
        let p = ctx.controller;
        // "Then return a creature card with lesser mana value than the
        // creature that died from your graveyard to your hand." (Death's
        // Oasis): compared with the triggering object as it last existed
        // (read before `with_same_of` fills the filter in).
        let lesser_mv = matches!(
            filter.same,
            Some(crate::card::Same {
                of: crate::card::SameOf::Triggering,
                what: crate::card::SameWhat::LesserManaValue,
            })
        )
        .then(|| {
            ctx.trigger_obj.and_then(|t| {
                self.objects
                    .get(t)
                    .or_else(|| self.lki.get(&t).map(|l| &l.object))
                    .map(|o| self.mana_value(o))
            })
        });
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
                    // with that creature" (Reins of the Vinesteed): the
                    // triggering object, as it last existed (CR 608.2h).
                    && matches!(
                        s.what,
                        crate::card::SameWhat::Color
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
            let v = self.eval_num(b.n, ctx);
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
                && lesser_mv.is_none_or(|mv| mv.is_some_and(|mv| self.mana_value(o) < mv))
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
            || act == ChooseAct::Choose;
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
                // (Saw): not what the source is attached to.
                .filter(|id| {
                    !filter.not_attached
                        || self.objects.get(ctx.source).and_then(|o| o.attached_to) != Some(*id)
                })
                .filter(|id| {
                    (act != ChooseAct::Tap || !self.objects[*id].tapped)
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
                        && self.status_ok(filter, *id)
                        && (!filter.status.tapped_this_way || self.tapped_this_way(*id))
                        // "a creature that saddled it this turn".
                        && self.combat_with_ok(filter.combat_with, Some(ctx.source), *id)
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
                .filter(|id| card_ok(*id))
                // "If you sacrificed a permanent this way, you may return
                // another permanent card from your graveyard" (Deadly
                // Brew): other than what the resolution took off the
                // battlefield (a cost's sacrifice may come back: Blood
                // for Bones).
                .filter(|id| {
                    filter.relation != crate::card::Relation::Other
                        || !self.this_way.as_ref().is_some_and(|l| {
                            l.moved[l.paid.min(l.moved.len())..]
                                .iter()
                                .any(|m| m.new == *id && m.from == Zone::Battlefield)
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
                                &self.base_characteristics(o),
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
                    .collect()
            }
            // CR 404.2: the most recent matching cards first.
            ChooseAct::ExileTopOfGraveyard => self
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
                    let c = self.base_characteristics(o);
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
                    let c = self.base_characteristics(o);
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
                                    &self.base_characteristics(o),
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
                .exiled_with(ctx.source)
                .filter(|id| {
                    let o = &self.objects[*id];
                    let c = self.zone_characteristics(*id, o);
                    filter.matches(*id, o.owner, &c, None, Some(p))
                        && filter
                            .mana_value
                            .is_none_or(|(cmp, n)| cmp.holds(self.mana_value(o), u32::from(n)))
                })
                .collect(),
            // "from among the milled cards": those still in the graveyard.
            ChooseAct::MilledToHand
            | ChooseAct::MilledToBattlefield
            | ChooseAct::MilledToTop
            | ChooseAct::DiscardedToBattlefield
            | ChooseAct::DiscardedToExile => {
                let kind = if matches!(
                    act,
                    ChooseAct::DiscardedToBattlefield | ChooseAct::DiscardedToExile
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
                let (kind, zone) = if exiled {
                    (crate::card::ThisWay::Exiled, Zone::Exile)
                } else {
                    (kind, Zone::Graveyard)
                };
                self.this_way.as_ref().map_or_else(Vec::new, |log| {
                    log.moved
                        .iter()
                        .filter(|m| m.is(kind))
                        .map(|m| m.new)
                        .filter(|id| {
                            self.objects.get(*id).is_some_and(|o| o.zone == zone) && card_ok(*id)
                        })
                        .collect()
                })
            }
        }
    }

    /// The card a resolving spell or ability comes from, for decisions
    /// that name it.
    /// The card whose `except` block a source's "copy ... except" effect
    /// reads: the face it shows if that is one of its card's faces (a
    /// transformed Fable of the Mirror-Breaker is Reflection of
    /// Kiki-Jiki, CR 712.8e), else its card (what it is a copy of has
    /// other exceptions or none).
    fn except_card(&self, source: ObjId) -> Option<crate::card::CardRef> {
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

    /// A vote (CR 701.38a): starting with the controller and in turn
    /// order, each player votes for one of `choices`, with the extra votes
    /// their permanents give them at the same time (CR 701.38d). Returns
    /// the votes for each choice.
    fn vote(
        &mut self,
        ctx: &EffectCtx,
        kind: DecisionKind,
        choices: &[Choice],
        labels: &[String],
    ) -> Vec<u32> {
        let mut tally = vec![0u32; choices.len()];
        let players: SmallVec<[PlayerId; 4]> = self.players_in_game().collect();
        let start = players
            .iter()
            .position(|p| *p == ctx.controller)
            .unwrap_or(0);
        for k in 0..players.len() {
            let p = players[(start + k) % players.len()];
            let (extra, optional) = self.extra_votes(p);
            for _ in 0..=extra {
                let i = self.choose_mid_labeled(p, kind, choices.to_vec(), labels.to_vec());
                tally[i] += 1;
            }
            // "you may vote an additional time": or not.
            for _ in 0..optional {
                let mut options = choices.to_vec();
                options.push(Choice::Decline);
                let i = self.choose_mid_labeled(p, kind, options, labels.to_vec());
                if let Some(n) = tally.get_mut(i) {
                    *n += 1;
                }
            }
        }
        tally
    }

    /// The additional votes `p`'s permanents give them (CR 701.38d): those
    /// they get, and those they may cast.
    fn extra_votes(&self, p: PlayerId) -> (u32, u32) {
        let (mut get, mut may) = (0, 0);
        for id in self.permanents_of(p) {
            let Some(c) = self.characteristics(id) else {
                continue;
            };
            for a in &c.abilities {
                if let AbilityDef::ExtraVote { optional } = self.pool.ability(*a) {
                    if *optional {
                        may += 1;
                    } else {
                        get += 1;
                    }
                }
            }
        }
        (get, may)
    }

    /// `Effect::PermanentPilesSacrifice` (Liliana of the Veil): `me`
    /// separates every permanent `p` controls into two piles (CR 700.3;
    /// `choose "X"` puts one in the first pile, `choose done` leaves the
    /// rest in the second), then `p` picks a pile (`choose "1"` or `"2"`)
    /// and sacrifices everything in it at once (CR 701.21a: only their own
    /// permanents, which these all are).
    #[cold]
    #[inline(never)]
    fn permanent_piles_sacrifice(&mut self, me: PlayerId, p: PlayerId, def: crate::card::CardRef) {
        if self.player(p).lost.is_some() {
            return;
        }
        let mut second: Vec<ObjId> = self.permanents_of(p).collect();
        let mut first: Vec<ObjId> = Vec::new();
        while !second.is_empty() {
            let mut options: Vec<Choice> = second
                .iter()
                .map(|id| Choice::Target(Target::Object(*id)))
                .collect();
            options.push(Choice::Done);
            let k = self.choose_mid(me, DecisionKind::ChooseCard, options);
            match second.get(k).copied() {
                Some(id) => {
                    second.remove(k);
                    first.push(id);
                }
                None => break,
            }
        }
        // CR 700.3: the chooser sees both piles; the separator decides
        // which is "1" (the one built) and which "2" (the rest).
        // No permanents at all: two empty piles, nothing to sacrifice.
        if first.is_empty() && second.is_empty() {
            return;
        }
        let k = self.choose_mid(
            p,
            DecisionKind::ChooseOption { def },
            vec![Choice::Mode(0), Choice::Mode(1)],
        );
        let chosen = if k == 0 { first } else { second };
        let together = self.begin_together(chosen.len());
        for id in chosen {
            if self
                .objects
                .get(id)
                .is_some_and(|o| o.zone == Zone::Battlefield && o.controller == p)
            {
                self.sacrifice(id);
            }
        }
        self.end_together(together);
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

    /// `Effect::SacrificeAllBut` (Choice of Damnations): `p` keeps `keep`
    /// of their permanents, chosen one at a time, and sacrifices the rest
    /// at once.
    #[cold]
    #[inline(never)]
    fn sacrifice_all_but(&mut self, p: PlayerId, keep: usize) {
        if self.player(p).lost.is_some() {
            return;
        }
        let mut rest: Vec<ObjId> = self.permanents_of(p).collect();
        let mut kept = 0;
        while kept < keep && !rest.is_empty() {
            if rest.len() <= keep - kept {
                return;
            }
            let options: Vec<Choice> = rest
                .iter()
                .map(|id| Choice::Target(Target::Object(*id)))
                .collect();
            let k = self.choose_mid(p, DecisionKind::ChooseCard, options);
            if k < rest.len() {
                rest.remove(k);
            }
            kept += 1;
        }
        let together = self.begin_together(rest.len());
        for id in rest {
            if self
                .objects
                .get(id)
                .is_some_and(|o| o.zone == Zone::Battlefield && o.controller == p)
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
        let revealed: Vec<ObjId> = self
            .player(p)
            .library
            .iter()
            .rev()
            .take(n)
            .copied()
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
        let (p, name) = (obj.controller, self.pool.get(obj.def).name.clone());
        let n = rand::Rng::random_range(&mut self.rng, 1..=3u32);
        self.mill(p, n);
        let mut exiled: Vec<ObjId> = Vec::new();
        let mut hit = None;
        while let Some(top) = self.player(p).library.last().copied() {
            let new = self.move_object(top, Zone::Exile, true);
            let d = self.pool.get(self.objects[new].def);
            if !d.is_land() && d.name != name {
                hit = Some((new, top));
                break;
            }
            exiled.push(new);
        }
        // The decision names the card as it was in the library, which
        // existed before the resolution began (a split card or an
        // Adventure asks for its face as `offer_exile_cast_by` does).
        if let Some((h, shown)) = hit
            && !(if self.effect_cast_faces(h).as_slice() == [self.objects[h].def] {
                self.offer_exile_cast_shown(h, AltCast::Free, p, shown)
            } else {
                self.offer_exile_cast_by(h, AltCast::Free, p)
            })
        {
            exiled.push(h);
        }
        rand::seq::SliceRandom::shuffle(exiled.as_mut_slice(), &mut self.rng);
        for id in exiled {
            if self.objects.get(id).is_some_and(|o| o.zone == Zone::Exile) {
                self.move_object(id, Zone::Library, false);
            }
        }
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

    /// `Effect::ChooseAct`: the controller chooses `n` candidates (up to
    /// `n` with `up_to`) and each is acted on; returns how many were.
    /// Without `up_to`, nothing happens unless all `n` can be chosen.
    #[allow(clippy::too_many_lines)] // one arm per act
    fn choose_act(
        &mut self,
        ctx: &mut EffectCtx,
        act: crate::card::ChooseAct,
        filter: &crate::card::ObjFilter,
        n: usize,
        up_to: bool,
    ) -> usize {
        use crate::card::ChooseAct;
        let mut cands = self.act_candidates(ctx, act, filter);
        // "Return a creature card exiled with this land ...": with none,
        // "it" is nothing, not an earlier object.
        if matches!(
            act,
            ChooseAct::ExiledWith
                | ChooseAct::ExiledWithRandom
                | ChooseAct::FromBatch
                | ChooseAct::FromGraveyard
        ) {
            ctx.created = None;
        }
        // "put all Elf cards from among them into your hand": every
        // candidate, none chosen.
        let n = if n == u32::MAX as usize && !up_to {
            cands.len()
        } else {
            n
        };
        if n == 0 || (!up_to && cands.len() < n) {
            // "Choose up to that many creatures ... Put a stun counter on
            // each of them." with none to choose (Suppression Ray, no
            // {E} paid): "them" is nothing, not an earlier group.
            if act == ChooseAct::Choose
                && let Some(log) = self.this_way.as_mut()
            {
                log.group.clear();
                log.chosen.clear();
            }
            return 0;
        }
        // Tasigur: an opponent chooses from the controller's graveyard.
        let p = if act == ChooseAct::ReturnFromGraveyardOpponentChooses {
            self.opponent(ctx.controller)
        } else {
            ctx.controller
        };
        let mut done = 0;
        let mut picked: Vec<(PlayerId, ObjId)> = Vec::new();
        // "with total mana value 4 or less": what is left of the bound.
        let mut budget = match act {
            ChooseAct::GraveyardToBattlefield {
                total_mv: Some(t), ..
            } => Some(u32::from(t)),
            _ => None,
        };
        while done < n && !cands.is_empty() {
            if let Some(b) = budget {
                cands.retain(|id| self.mana_value(&self.objects[*id]) <= b);
                if cands.is_empty() {
                    break;
                }
            }
            let id = if matches!(
                act,
                ChooseAct::ReturnRandomFromGraveyard
                    | ChooseAct::RandomGraveyardToBattlefield
                    | ChooseAct::ExileRandomFromGraveyard
                    | ChooseAct::ExiledWithRandom
            ) {
                // "at random": from the game's random number generator.
                cands[rand::Rng::random_range(&mut self.rng, 0..cands.len())]
            } else if act == ChooseAct::ExileTopOfGraveyard || (!up_to && cands.len() == n - done) {
                cands[0]
            } else {
                let mut options: Vec<Choice> = cands
                    .iter()
                    .map(|id| match self.objects[*id].zone {
                        Zone::Battlefield => Choice::Sacrifice(*id),
                        _ => Choice::Discard {
                            card: *id,
                            def: self.objects[*id].def,
                        },
                    })
                    .collect();
                if up_to {
                    options.push(Choice::Done);
                }
                let k = self.choose_mid(p, DecisionKind::ChooseCard, options.clone());
                match options[k] {
                    Choice::Sacrifice(id) | Choice::Discard { card: id, .. } => id,
                    _ => break,
                }
            };
            cands.retain(|c| *c != id);
            if let Some(b) = budget.as_mut() {
                *b = b.saturating_sub(self.mana_value(&self.objects[id]));
            }
            // "with different mana values": none sharing the one taken.
            if filter.status.different_mana_values {
                let mv = self.mana_value(&self.objects[id]);
                cands.retain(|c| self.mana_value(&self.objects[*c]) != mv);
            }
            match act {
                ChooseAct::FromBatch | ChooseAct::FromGraveyard => ctx.created = Some(id),
                ChooseAct::Choose | ChooseAct::ExiledWith | ChooseAct::ExiledWithRandom => {
                    ctx.created = Some(id);
                    picked.push((self.objects[id].controller, id));
                    // "When the chosen creature leaves the battlefield"
                    // (Zenos yae Galvus): the source remembers it.
                    if act == ChooseAct::Choose
                        && let Some(src) = self.objects.get(ctx.source)
                        && src.zone == Zone::Battlefield
                        && self.pool.get(src.def).abilities.iter().any(|a| {
                            matches!(a, AbilityDef::Triggered(t)
                                if t.trigger == crate::card::TriggerSpec::ChosenLeaves)
                        })
                    {
                        self.chosen_links.push((ctx.source, id));
                    }
                }
                ChooseAct::Tap => {
                    self.tap_by(id, ctx.controller);
                    // "for each creature tapped this way" (Orphans of the
                    // Wheat, CR 608.2c).
                    self.note_tapped_for_cost(id);
                    // "If you do, put a +1/+1 counter on each of those
                    // Vampires." (Urge to Feed): the permanents tapped.
                    picked.push((self.objects[id].controller, id));
                }
                ChooseAct::Enlist => {
                    self.tap(id);
                    // "Whenever this creature enlists a creature" (CR
                    // 702.154c).
                    self.emit(Event::Acted {
                        player: ctx.controller,
                        obj: Some(ctx.source),
                        action: crate::card::KeywordAction::Enlists,
                        n: 1,
                    });
                    let power = self.characteristics(id).map_or(0, |c| i32::from(c.power));
                    if self
                        .objects
                        .get(ctx.source)
                        .is_some_and(|o| o.zone == Zone::Battlefield)
                    {
                        let pump = Modification::ModifyPt {
                            power,
                            toughness: 0,
                        };
                        self.effect_on(
                            ctx,
                            ctx.source,
                            smallvec::smallvec![pump],
                            Duration::UntilEndOfTurn,
                        );
                    }
                }
                ChooseAct::Untap => self.untap(id),
                ChooseAct::RemoveCounter(k) => {
                    let kind = if k == CounterKind::Any {
                        self.choose_counter_kind(ctx, id)
                    } else {
                        Some(k)
                    };
                    if let Some(kind) = kind {
                        self.remove_counters(id, kind, 1);
                        // "for each lore counter removed this way".
                        ctx.x += 1;
                    }
                }
                ChooseAct::Transform => self.transform_by_effect(id),
                ChooseAct::Sacrifice => self.sacrifice(id),
                ChooseAct::Destroy => {
                    self.destroy(id);
                }
                ChooseAct::UnattachFromYours => {
                    if let Some(from) = self.objects[id].attached_to.take() {
                        self.cbump();
                        self.emit(Event::Unattached { obj: id, from });
                        ctx.created = Some(from);
                    }
                }
                // "attach one of them to a Samurai you control": the host
                // chosen now, among the group (nothing with none).
                ChooseAct::AttachThisWayTo(g) => {
                    let mut hosts = SmallVec::<[Target; 2]>::new();
                    self.group_into(ctx, g, &mut hosts);
                    let options: Vec<Choice> = hosts
                        .into_iter()
                        .filter(|t| *t != Target::Object(id))
                        .map(Choice::Target)
                        .collect();
                    if !options.is_empty() {
                        let k = if options.len() == 1 {
                            0
                        } else {
                            self.choose_mid(p, DecisionKind::ChooseCard, options.clone())
                        };
                        if let Choice::Target(Target::Object(host)) = options[k] {
                            self.attach(id, host);
                        }
                    }
                }
                ChooseAct::AttachToCreated => {
                    if let Some(host) = ctx.created
                        && self
                            .objects
                            .get(host)
                            .is_some_and(|o| o.zone == Zone::Battlefield)
                        && host != id
                    {
                        self.attach(id, host);
                    }
                }
                ChooseAct::Discard => self.discard_card(p, id),
                // CR 701.20a: revealed where it is, for "cards revealed
                // this way".
                ChooseAct::RevealFromHand => {
                    self.reveal_in_library(id);
                    ctx.revealed.push(id);
                }
                ChooseAct::HandToBottom => {
                    self.move_object(id, Zone::Library, false);
                }
                ChooseAct::GraveyardToTop | ChooseAct::MilledToTop | ChooseAct::PermanentToTop => {
                    ctx.created = Some(self.move_object(id, Zone::Library, true));
                }
                ChooseAct::GraveyardToBottom | ChooseAct::GraveyardShuffle => {
                    ctx.created = Some(self.move_object(id, Zone::Library, false));
                }
                ChooseAct::ExileToGraveyard | ChooseAct::ExileFaceUpToGraveyard => {
                    ctx.created = Some(self.move_object(id, Zone::Graveyard, false));
                }
                ChooseAct::ExileFromGraveyard
                | ChooseAct::ExileRandomFromGraveyard
                | ChooseAct::ExileFromAnyGraveyard
                | ChooseAct::ExileFromHand
                | ChooseAct::ExileTopOfGraveyard
                | ChooseAct::ExileWithThisSpell
                | ChooseAct::DiscardedToExile => {
                    ctx.created = Some(self.move_object(id, Zone::Exile, false));
                }
                ChooseAct::Exile => {
                    ctx.created = Some(self.move_object(id, Zone::Exile, true));
                }
                ChooseAct::ExileUntil { .. } => {
                    // CR 610.3a: the source has already left: nothing is
                    // exiled.
                    if self
                        .objects
                        .get(ctx.source)
                        .is_some_and(|o| o.zone == Zone::Battlefield)
                    {
                        let new = self.move_object(id, Zone::Exile, true);
                        ctx.created = Some(new);
                        if self.objects.get(new).is_some_and(|o| o.zone == Zone::Exile) {
                            self.link_exile(ctx.source, new, true);
                        }
                    }
                }
                ChooseAct::Bounce
                | ChooseAct::ExileToHand
                | ChooseAct::ReturnFromGraveyard
                | ChooseAct::ReturnFromGraveyardOpponentChooses
                | ChooseAct::ReturnRandomFromGraveyard
                | ChooseAct::MilledToHand => {
                    ctx.created = Some(self.move_object(id, Zone::Hand, false));
                }
                // CR 110.2a: "under your control".
                ChooseAct::DiscardedToBattlefield => {
                    ctx.created = Some(self.put_onto_battlefield_with(
                        id,
                        ctx.controller,
                        super::replace::Enter {
                            tapped: true,
                            ..super::replace::Enter::default()
                        },
                    ));
                }
                ChooseAct::MilledToBattlefield
                | ChooseAct::GraveyardToBattlefield { .. }
                | ChooseAct::RandomGraveyardToBattlefield
                | ChooseAct::AnyGraveyardToBattlefield
                | ChooseAct::AnyGraveyardToBattlefieldTapped
                | ChooseAct::HandToBattlefield { .. }
                | ChooseAct::ThisWayHandToBattlefield
                | ChooseAct::ThisWayToBattlefield { .. }
                | ChooseAct::ExiledThisWayToBattlefield
                | ChooseAct::OwnedExileToBattlefield => {
                    let (tapped, counter, many) = match act {
                        ChooseAct::GraveyardToBattlefield {
                            tapped, counter, ..
                        } => (tapped, counter, 1),
                        ChooseAct::HandToBattlefield {
                            tapped,
                            counter,
                            counters,
                            ..
                        } => (tapped, counter, u32::from(counters.max(1))),
                        ChooseAct::AnyGraveyardToBattlefieldTapped => (true, None, 1),
                        _ => (false, None, 1),
                    };
                    // "under your control": a card from another graveyard.
                    // A milled card is put by the controller, so under their
                    // control (CR 110.2a; Gyruda's from any player's mill).
                    let controller = match act {
                        ChooseAct::ThisWayToBattlefield { .. }
                        | ChooseAct::MilledToBattlefield
                        | ChooseAct::ExiledThisWayToBattlefield
                        | ChooseAct::OwnedExileToBattlefield
                        | ChooseAct::AnyGraveyardToBattlefield
                        | ChooseAct::AnyGraveyardToBattlefieldTapped => p,
                        _ => self.objects[id].owner,
                    };
                    let new = self.put_onto_battlefield_with(
                        id,
                        controller,
                        super::replace::Enter {
                            tapped,
                            counters: counter.map(|k| (k, many)),
                            ..super::replace::Enter::default()
                        },
                    );
                    ctx.created = Some(new);
                    // "Put any number of ... onto the battlefield. They gain
                    // haste": the cards put, as a group (`ThoseObjects`).
                    picked.push((controller, new));
                }
                // An illegal target by now: nothing to attach to (CR
                // 608.2b).
                ChooseAct::AttachToTarget(n) => {
                    let n = usize::from(n);
                    if let Some(Target::Object(host)) = ctx.targets.get(n).copied()
                        && ctx.legal.get(n).copied().unwrap_or(true)
                        && self
                            .objects
                            .get(host)
                            .is_some_and(|o| o.zone == Zone::Battlefield)
                    {
                        self.attach(id, host);
                        // "You may attach an Equipment you control to that
                        // creature. If you do, unattach it at the beginning
                        // of the next end step." (Unexpected Request).
                        ctx.created = Some(id);
                    }
                }
            }
            done += 1;
        }
        if matches!(
            act,
            ChooseAct::HandToBattlefield { .. }
                | ChooseAct::ThisWayToBattlefield { .. }
                | ChooseAct::ExiledThisWayToBattlefield
                | ChooseAct::ThisWayHandToBattlefield
                | ChooseAct::MilledToBattlefield
                | ChooseAct::Choose
                | ChooseAct::Tap
        ) && let Some(log) = self.this_way.as_mut()
        {
            log.group = picked.iter().map(|(_, id)| *id).collect();
        }
        // "Choose up to one creature. Destroy the rest." (Duneblast).
        if matches!(
            act,
            ChooseAct::Choose | ChooseAct::ExiledWith | ChooseAct::ExiledWithRandom
        ) && let Some(log) = self.this_way.as_mut()
        {
            log.chosen = picked;
            log.unchosen = cands;
        }
        // "You shuffle up to four cards from your graveyard into your
        // library." (CR 701.24a: shuffled even if none was chosen).
        if act == ChooseAct::GraveyardShuffle {
            self.shuffle_library(p);
        }
        // "exile this spell and four cards named ~ from your graveyard":
        // the spell too, from the stack.
        if act == ChooseAct::ExileWithThisSpell
            && done == n
            && self
                .objects
                .get(ctx.source)
                .is_some_and(|o| o.zone == Zone::Stack)
        {
            self.move_object(ctx.source, Zone::Exile, true);
        }
        done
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
        let def = self.objects[of].def;
        for (d, k) in self.tokens_to_create(p, def, 1) {
            for _ in 0..k {
                let new = if d == def {
                    self.create_token_copy(of, p, None, false)
                } else {
                    self.create_token(d, p)
                };
                if self.objects.contains_key(new) {
                    ctx.created = Some(new);
                }
            }
        }
    }

    /// Fabricate N (CR 702.123a): N +1/+1 counters on the source if its
    /// controller wants them and it is still on the battlefield, otherwise
    /// N Servos.
    fn fabricate(&mut self, ctx: &mut EffectCtx, n: u32, token: crate::card::CardRef) {
        let p = ctx.controller;
        let here = self
            .objects
            .get(ctx.source)
            .filter(|o| o.zone == Zone::Battlefield)
            .map(|o| o.def);
        if let Some(def) = here
            && self.choose_mid(
                p,
                DecisionKind::YouMay { def },
                vec![Choice::Accept, Choice::Decline],
            ) == 0
        {
            self.add_counters(ctx.source, CounterKind::PlusOnePlusOne, n);
            return;
        }
        for (d, k) in self.tokens_to_create(p, token, n) {
            for _ in 0..k {
                let new = self.create_token(d, p);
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
            Effect::Waterbend(mana) => {
                let p = ctx.controller;
                let req = mana.requirements(0);
                let mut sources = self.mana_sources(p);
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
                self.player(ctx.controller).hand.len() >= n.max(1)
            }
            Effect::HandToLibrary {
                who: crate::card::Recipient::You,
                ..
            }
            | Effect::DiscardRandom {
                who: crate::card::Recipient::You,
                ..
            } => !self.player(ctx.controller).hand.is_empty(),
            Effect::Behold(b) => {
                self.behold_candidates(ctx.controller, b, ctx.source).len() >= b.n as usize
            }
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

    /// An ability of a card in a graveyard ("return this card from your
    /// graveyard to your hand") whose card has since left it: the card is
    /// a new object elsewhere (CR 400.7) and the ability can't find it.
    fn source_left_graveyard(&self, ctx: &EffectCtx) -> bool {
        !self.objects.contains_key(ctx.source)
            && self
                .lki
                .get(&ctx.source)
                .is_some_and(|l| l.object.zone == Zone::Graveyard)
    }

    /// "Whenever another creature you control dies, exile this, then
    /// return her ..." (Liliana, Heretical Healer): an ability triggered
    /// by something else whose source has left the battlefield since.
    /// The source is a new object the ability can't find (CR 400.7).
    fn source_left_with_trigger(&self, ctx: &EffectCtx) -> bool {
        // A batch trigger ("whenever one or more other Cats you control
        // die", Ajani, Nacatl Pariah) may name no one object.
        // "When this enters, ... exile it" is about the source, but it
        // left after the ability triggered (Archfiend's Vessel's ruling);
        // "when this dies, exile it" follows it to the graveyard.
        let on_entering = || {
            self.stack
                .last()
                .and_then(|s| self.objects.get(*s)?.ability)
                .is_some_and(|a| {
                    a.source == ctx.source
                        && matches!(self.pool.ability(a.ability), AbilityDef::Triggered(t)
                            if matches!(t.trigger, crate::card::TriggerSpec::Enters(_)))
                })
        };
        !self.objects.contains_key(ctx.source)
            && (ctx.trigger_obj != Some(ctx.source) || on_entering())
            && self
                .lki
                .get(&ctx.source)
                .is_some_and(|l| l.object.zone == Zone::Battlefield)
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
        for _ in 0..n {
            let options: Vec<Choice> = self
                .player(p)
                .hand
                .iter()
                .filter(|id| !picks.contains(id))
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

    /// `Effect::UnlessPaysCost` (CR 702.21a, 118.3): `p` may pay one of
    /// `alts` in full; whether they did. Only alternatives `p` can pay in
    /// full are offered: first whether to pay (`PayOrCounter`), then,
    /// with several, which (`ChooseOption`, `Mode(i)` the `i`th).
    #[cold]
    #[allow(clippy::too_many_lines, clippy::many_single_char_names)] // one step per cost part
    fn pay_unless_cost(
        &mut self,
        ctx: &EffectCtx,
        p: PlayerId,
        alts: &[crate::card::UnlessCost],
    ) -> bool {
        let src = ctx.source;
        let life_of = |s: &Self, a: &crate::card::UnlessCost| {
            a.cost.life + a.life_count.map_or(0, |n| s.eval_num(n, ctx))
        };
        // "an amount of {E} equal to its mana value" (CR 107.14).
        let energy_of = |s: &Self, a: &crate::card::UnlessCost| {
            a.cost
                .energy
                .saturating_add(a.energy_count.map_or(0, |n| s.eval_num(n, ctx)))
        };
        let sources_of = |s: &Self, a: &crate::card::UnlessCost| {
            let mut sources = s.mana_sources(p);
            if a.cost.waterbend {
                let req = a.cost.mana.requirements(0);
                sources.extend(s.waterbend_sources(p, req.generic, None));
            }
            sources
        };
        // "unless you pay its mana cost" (Disruption Aura's granted
        // trigger): the source's mana cost, X 0 (CR 107.3).
        let req_of = |s: &Self, a: &crate::card::UnlessCost| {
            let mut req = a.cost.mana.requirements(0);
            if a.cost.own_mana
                && let Some(o) = s.objects.get(src)
            {
                req.add(&s.pool.get(o.def).mana_cost.requirements(0));
            }
            req
        };
        let payable: Vec<usize> = alts
            .iter()
            .enumerate()
            .filter(|(_, a)| {
                let life = life_of(self, a);
                let ps = self.player(p);
                let req = req_of(self, a);
                (life == 0 || i64::from(ps.life) >= i64::from(life))
                    && ps.energy >= energy_of(self, a)
                    && self.additional_payable(p, &a.cost, src)
                    && self.payable(p, &sources_of(self, a), &ps.mana_pool, &req, ps.life, None)
            })
            .map(|(i, _)| i)
            .collect();
        if payable.is_empty() {
            return false;
        }
        let def = self.source_def(ctx);
        let k = self.choose_mid(
            p,
            DecisionKind::PayOrCounter { def },
            vec![Choice::Accept, Choice::Decline],
        );
        if k != 0 {
            return false;
        }
        let i = if payable.len() == 1 {
            payable[0]
        } else {
            let options: Vec<Choice> = payable.iter().map(|i| Choice::Mode(*i)).collect();
            let labels = payable
                .iter()
                .map(|i| match alts[*i].text.as_str() {
                    "" => String::new(),
                    t => format!("pay {t}"),
                })
                .collect();
            let k = self.choose_mid_labeled(p, DecisionKind::ChooseOption { def }, options, labels);
            payable.get(k).copied().unwrap_or(payable[0])
        };
        let a = &alts[i];
        let c = &a.cost;
        let life = life_of(self, a);
        let energy = energy_of(self, a);
        let sources = sources_of(self, a);
        let req = req_of(self, a);
        self.pay_from(p, &req, &sources, None);
        // CR 701.67c: paying a waterbend cost ("Ward—Waterbend {4}").
        if c.waterbend {
            self.note_bend(p, crate::card::KeywordAction::Waterbend);
        }
        if life > 0 {
            self.pay_life(p, i32::try_from(life).unwrap_or(i32::MAX));
        }
        self.add_poison_by(p, a.poison, Some(p));
        // CR 701.9: the payer chooses what to discard, or it is chosen at
        // random (CR 701.9b).
        for _ in 0..c.discard {
            let cands = self.discard_candidates(p, c.discard_filter.as_ref(), src);
            if cands.is_empty() {
                break;
            }
            let card = if c.discard_random {
                cands[rand::Rng::random_range(&mut self.rng, 0..cands.len())]
            } else {
                let options: Vec<Choice> = cands
                    .iter()
                    .map(|id| Choice::Discard {
                        card: *id,
                        def: self.objects[*id].def,
                    })
                    .collect();
                let k = self.choose_mid(p, DecisionKind::Discard, options);
                cands.get(k).copied().unwrap_or(cands[0])
            };
            self.discard_card(p, card);
        }
        // "Sacrifice three permanents": the payer chooses each, then they
        // are sacrificed together.
        if let Some(crate::card::SacCost::Filter(f)) = &c.sacrifice {
            let mut picks: SmallVec<[ObjId; 4]> = SmallVec::new();
            for _ in 0..c.chosen_count() {
                let options: Vec<Choice> = self
                    .sacrifice_candidates(p, f, src)
                    .into_iter()
                    .filter(|id| !picks.contains(id))
                    .map(Choice::Sacrifice)
                    .collect();
                if options.is_empty() {
                    break;
                }
                let k = self.choose_mid(p, DecisionKind::Edict, options.clone());
                if let Some(Choice::Sacrifice(id)) = options.get(k).or(options.first()) {
                    picks.push(*id);
                }
            }
            for id in picks {
                self.sacrifice(id);
            }
        }
        // Collect evidence, blight and the like.
        let rest = Cost {
            mana: crate::mana::ManaCost::default(),
            life: 0,
            discard: 0,
            discard_random: false,
            sacrifice: None,
            energy,
            ..c.clone()
        };
        self.pay_other_costs(p, &rest, src, None, None);
        true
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

    /// Whether a delayed triggered ability about to trigger meets its
    /// intervening "if" (`Condition::LeadingIf`, CR 603.4): its one
    /// `IfCondition`, judged as the ability would judge it resolving now.
    #[cold]
    #[inline(never)]
    pub(super) fn delayed_if_holds(&self, t: &crate::state::PendingTrigger) -> bool {
        let sa = &t.ability;
        let AbilityDef::Triggered(tr) = self.pool.ability(sa.ability) else {
            return true;
        };
        let (Some(crate::card::Condition::LeadingIf), [Effect::IfCondition(cond, _)]) =
            (tr.condition, tr.effects.as_slice())
        else {
            return true;
        };
        let ctx = EffectCtx {
            source: sa.source,
            controller: t.controller,
            targets: Vec::new(),
            division: Vec::new(),
            legal: Vec::new(),
            trigger_obj: sa.trigger_obj,
            trigger_player: sa.trigger_player,
            trigger_amount: sa.trigger_amount,
            trigger_other: None,
            created: None,
            created_tokens: SmallVec::new(),
            revealed: Vec::new(),
            x: 0,
            did: true,
            chosen: Chosen::None,
            couldnt: 0,
            counts: self.pool.counts_owner(sa.ability),
            source_left: false,
            echo_free: false,
        };
        self.if_condition_holds(&ctx, *cond)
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
            // "Exile target nonlegendary creature, then return it to the
            // battlefield under its owner's control. If it entered under
            // your control, ..." (Hallowed Respite): a spell's target, as
            // the object it became (CR 400.7).
            crate::card::StaticCondition::ItEnteredUnderYourControl
                if ctx.trigger_obj.is_none() =>
            {
                let t = ctx.targets.iter().find_map(|t| match t {
                    Target::Object(id) => Some(*id),
                    Target::Player(_) => None,
                });
                self.condition_about(&c, ctx.controller, ctx.source, t, None)
            }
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
        cond.filter.as_ref().is_none_or(|f| {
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
                return log.damaged_players.is_empty() == cond.negated;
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
                .any(|(i, a)| names[i + 1..].contains(a));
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
                && (!by_you || m.owner == ctx.controller)
                && cond
                    .filter
                    .as_ref()
                    // "a card with mana value less than or equal to the
                    // amount of life you gained this turn" (Enlightened
                    // Confidant): a bound by a count is filled in.
                    .is_none_or(|f| {
                        self.moved_matches(ctx, m, &self.chosen_filter(f, ctx)) != cond.negated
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
        rest.named = None;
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
    fn aftermath_face(&self, card: ObjId) -> Option<crate::card::CardRef> {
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

    /// Whether `def` has a prepare spell (CR 722.2a).
    pub(super) fn has_prepare_spell(&self, def: crate::card::CardRef) -> bool {
        let d = self.pool.get(def);
        d.layout == Layout::Prepare && !d.faces.is_empty()
    }

    /// The prepare spell a prepared permanent's copy has (CR 722.3c): the
    /// one it became prepared with (`GameState::prepared_spells`); for a
    /// permanent that isn't prepared, its copiable values' own, else (it
    /// has since become a copy of something without one) its card's.
    pub fn prepare_spell(&self, id: ObjId) -> Option<crate::card::CardRef> {
        let o = &self.objects[id];
        if o.prepared()
            && let Some((_, f)) = self.prepared_spells.iter().find(|(p, _)| *p == id)
        {
            return Some(*f);
        }
        [o.def, o.card]
            .into_iter()
            .find(|d| self.has_prepare_spell(*d))
            .map(|d| self.pool.get(d).faces[0])
    }

    /// CR 722.3a: a permanent with a prepare spell that isn't prepared
    /// becomes prepared; anything else is unchanged.
    pub(super) fn become_prepared(&mut self, id: ObjId) {
        let Some(id) = self.current_object(id) else {
            return;
        };
        let o = &self.objects[id];
        if o.zone != Zone::Battlefield || o.prepared() || !self.has_prepare_spell(o.def) {
            return;
        }
        self.objects[id].marks |= crate::state::OBJ_PREPARED;
        self.prepared_ever += 1;
        self.note_prepared(id);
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
                let ways =
                    crate::card::SpendWays::of_cost(cost).with(crate::card::SpendWays::UNLOCK);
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
            let ways = crate::card::SpendWays::of_cost(&cost);
            if self.payable_for(p, sources, &cost.requirements(0), Spend::Special(ways)) {
                options.push(Choice::IgnoreSearchBan(src));
            }
        }
    }

    #[cold]
    #[inline(never)]
    fn face_up_options(&self, p: PlayerId, sources: &Sources, options: &mut Vec<Choice>) {
        for id in self.permanents_of(p) {
            if let Some(cost) = self.face_up_cost(id)
                && !self.face_up_banned(id)
                && (self.face_up_payable(p, id, &cost, sources)
                    || self
                        .face_up_mana_cost(id)
                        .is_some_and(|c| self.face_up_payable(p, id, &c, sources)))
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
        let ps = self.player(p);
        let sources = self.mana_sources(p);
        (1..=MAX_X)
            .take_while(|&x| {
                self.payable(
                    p,
                    &sources,
                    &ps.mana_pool,
                    &cost.requirements(x),
                    ps.life,
                    None,
                )
            })
            .map(Choice::X)
            .collect()
    }

    /// Suspend `card` (CR 702.62a, a special action): pay its suspend cost
    /// with `x` for {X} and exile it with that many time counters (`x` for
    /// "Suspend X").
    pub(super) fn suspend_card(&mut self, p: PlayerId, card: ObjId, x: u32) {
        let def = self.pool.get(self.objects[card].def);
        if let Some((n, cost)) = def.suspend.as_deref().cloned() {
            self.pay(p, &cost.requirements(x));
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
    ) -> bool {
        let cards = self.forage_cards(p, except);
        let foods = self.forage_foods(p);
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
    pub(super) fn face_up_x_options(&self, p: PlayerId, cost: &Cost) -> Vec<Choice> {
        const MAX_X: u32 = MAX_X_TRIED;
        let sources = self.special_sources(p, &cost.mana, false);
        let spend = Spend::Special(
            crate::card::SpendWays::of_cost(&cost.mana).with(crate::card::SpendWays::FACE_UP),
        );
        (0..=MAX_X)
            .take_while(|&x| self.payable_for(p, &sources, &cost.mana.requirements(x), spend))
            .map(Choice::X)
            .collect()
    }

    /// Whether some permanent may have abilities its definition lacks.
    pub(super) fn grants_exist(&self) -> bool {
        self.grant_sources > 0 || self.eot_grants > 0 || !self.merged.is_empty()
    }

    /// `grants_exist` for trigger detection: only grants that could give
    /// a triggered ability (`DefFlags::grants_triggers`).
    pub(super) fn trigger_grants_exist(&self) -> bool {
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
    /// delve"); and whether it has storm.
    pub(super) fn spell_keywords(
        &self,
        p: PlayerId,
        def: &crate::card::CardDef,
        id: ObjId,
    ) -> (KeywordSet, bool) {
        let mut kw = def.keywords;
        let mut storm = def.storm;
        if !self.turn_spell_changes.is_empty() {
            for tc in &self.turn_spell_changes {
                if let Some(g) = &tc.grant
                    && Self::turn_change_applies(tc, p, def, id)
                {
                    kw = kw.union(g.keywords);
                    storm |= g.storm;
                }
            }
        }
        if self.cost_change_sources == 0 {
            return (kw, storm);
        }
        for src in self.cost_changers() {
            let o = &self.objects[src];
            for a in &self.pool.get(o.def).ability_ids {
                if let AbilityDef::CostChange(cc) = self.pool.ability(*a)
                    && let Some(g) = &cc.grant
                    && self.cost_change_applies(cc, p, def, id, src)
                {
                    kw = kw.union(g.keywords);
                    storm |= g.storm;
                }
            }
        }
        (kw, storm)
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

    /// Casualty N (CR 702.153a) the spell `spell` being cast has: its own,
    /// or the greatest a static ability gives it ("Each instant and
    /// sorcery spell you cast has casualty 1"); 0 for none.
    pub(super) fn spell_casualty(&self, spell: ObjId) -> u8 {
        let o = &self.objects[spell];
        let def = self.pool.get(o.def);
        let mut n = def.casualty;
        if self.cost_change_sources > 0 {
            self.for_spell_grants(o.controller, def, spell, |g| n = n.max(g.casualty));
        }
        n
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
            let o = &self.objects[src];
            for a in &self.pool.get(o.def).ability_ids {
                if let AbilityDef::CostChange(cc) = self.pool.ability(*a)
                    && let Some(g) = &cc.grant
                    && self.cost_change_applies(cc, p, def, id, src)
                {
                    f(g);
                }
            }
        }
    }

    /// Whether a static ability makes the spell `id` uncounterable ("Spells
    /// you control can't be countered"; a `SpellGrant`).
    #[cold]
    #[inline(never)]
    fn uncounterable_granted(&self, id: ObjId) -> bool {
        let Some(o) = self.objects.get(id) else {
            return false;
        };
        let (p, def) = (o.controller, self.pool.get(o.def));
        self.cost_changers().into_iter().any(|src| {
            let s = &self.objects[src];
            self.pool.get(s.def).ability_ids.iter().any(|a| {
                matches!(self.pool.ability(*a), AbilityDef::CostChange(cc)
                    if cc.grant.as_ref().is_some_and(|g| g.uncounterable)
                        && self.cost_change_applies(cc, p, def, id, src))
            })
        })
    }

    /// CR 702.188a: the tapped creatures `p` controls, any of which a
    /// web-slinging cost may return to its owner's hand.
    pub(super) fn web_slinging_returns(&self, p: PlayerId) -> Vec<ObjId> {
        self.creatures_of(p)
            .filter(|c| self.objects[*c].tapped)
            .collect()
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
        let mut board: SmallVec<[ObjId; 4]> = self
            .permanents_of(p)
            .filter(|s| {
                !b.hand
                    && *s != this
                    && self.characteristics(*s).is_some_and(|c| {
                        b.filter
                            .matches(*s, self.objects[*s].controller, &c, Some(this), Some(p))
                    })
            })
            .collect();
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
        let hand = self.player(p).hand.iter().copied().filter(|h| {
            !b.warped
                && *h != this
                && self
                    .characteristics(*h)
                    .is_some_and(|c| b.filter.matches_characteristics(&c))
        });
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
        let changelings = chars
            .iter()
            .filter(|c| {
                c.has(Keyword::Changeling) || c.subtypes.contains(&Subtype::ALL_CREATURE_TYPES)
            })
            .count();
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
                        chosen: false,
                        turn: self.turn_number,
                        on_return: None,
                        host: None,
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
        let Some(src) = self
            .current_object(ctx.source)
            .filter(|s| eligible(self, *s))
        else {
            return;
        };
        let candidates: Vec<ObjId> = if triggering {
            ctx.trigger_obj
                .and_then(|t| self.current_object(t))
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
            self.pairs.push((src, *other));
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
    fn meld(&mut self, source: ObjId, you: PlayerId, partner: &str, into: &str) {
        let Some(other) = self.meld_partner(source, you) else {
            return;
        };
        let Some(into) = self.pool.lookup(into) else {
            return;
        };
        let a = self.move_object(source, Zone::Exile, true);
        let b = self.move_object(other, Zone::Exile, true);
        let pair = |st: &Self, id: ObjId, name: Option<&str>| {
            st.objects.get(id).is_some_and(|o| {
                o.zone == Zone::Exile
                    && o.kind == crate::state::ObjKind::Card
                    && name.is_none_or(|n| st.pool.get(o.card).name == n)
            })
        };
        if !pair(self, a, None) || !pair(self, b, Some(partner)) {
            return;
        }
        self.objects[a].def = into;
        let new = self.put_onto_battlefield(a, you);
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

    /// CR 710.2, 710.4: an unflipped flip card on the battlefield turns to
    /// its flipped half; it stays the same object. Nothing for anything
    /// else (a flipped permanent's definition has no faces).
    pub(super) fn flip_now(&mut self, id: ObjId) {
        let Some(o) = self.objects.get(id) else {
            return;
        };
        let d = self.pool.get(o.def);
        if o.zone != Zone::Battlefield || d.layout != Layout::Flip {
            return;
        }
        let Some(flipped) = d.faces.first().copied() else {
            return;
        };
        let legendary = d.is_legendary();
        let flags = self.flags_of(&self.objects[id]);
        self.count_sources(flags, legendary, false);
        self.objects[id].def = flipped;
        let flags = self.flags_of(&self.objects[id]);
        self.count_sources(flags, self.pool.get(flipped).is_legendary(), true);
        self.cbump();
    }

    /// "Transform this creature", "transform an Incubator token you
    /// control": a daybound or nightbound permanent transforms only by
    /// those abilities (CR 702.145b, e).
    fn transform_by_effect(&mut self, id: ObjId) {
        if self.objects.get(id).is_some_and(|o| {
            let m = self.pool.get(o.def).marks;
            m.has(crate::card::Marks::DAYBOUND) || m.has(crate::card::Marks::NIGHTBOUND)
        }) {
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
        let d = self.pool.get(o.def);
        // CR 712.3: a modal double-faced card may transform too.
        if !matches!(d.layout, Layout::Transform | Layout::ModalDfc) {
            return false;
        }
        let Some(other) = d.faces.first().copied() else {
            return false;
        };
        // CR 701.27c: only a permanent represented by a double-faced card
        // or token transforms; a copy of one (Clone) doesn't.
        if !matches!(
            self.pool.get(o.card).layout,
            Layout::Transform | Layout::ModalDfc
        ) {
            return false;
        }
        // CR 701.27d: it doesn't transform into an instant or sorcery
        // face.
        let od = self.pool.get(other);
        if od.is_instant() || od.is_sorcery() {
            return false;
        }
        // "Enchanted creature can't attack, block, or transform."
        if self
            .characteristics(id)
            .is_some_and(|c| c.has(Keyword::CantTransform))
        {
            return false;
        }
        let legendary = d.is_legendary();
        let flags = self.flags_of(&self.objects[id]);
        self.count_sources(flags, legendary, false);
        self.objects[id].def = other;
        let flags = self.flags_of(&self.objects[id]);
        self.count_sources(flags, self.pool.get(other).is_legendary(), true);
        // Before the event: what watches it reads characteristics, and the
        // "can't transform" check above cached the other face's.
        self.cbump();
        // "As this creature transforms into Sephiroth, One-Winged Angel,
        // you get an emblem with ...": applied as it transforms, before
        // anything triggers on the transformation.
        if let Some(effects) = self.pool.get(other).as_transforms.clone() {
            let mut ctx = EffectCtx {
                source: id,
                controller: self.objects[id].controller,
                targets: Vec::new(),
                division: Vec::new(),
                legal: Vec::new(),
                trigger_obj: None,
                trigger_player: None,
                trigger_other: None,
                trigger_amount: 0,
                created: None,
                revealed: Vec::new(),
                x: 0,
                did: true,
                chosen: Chosen::None,
                couldnt: 0,
                created_tokens: SmallVec::new(),
                counts: None,
                echo_free: false,
                source_left: false,
            };
            self.apply_effects(&mut ctx, &effects, &[]);
        }
        self.emit(Event::Transformed { obj: id });
        true
    }

    /// Remove up to `limit` counters from the permanent `id`, one at a
    /// time, each of a kind its controller (`ctx.controller`) chooses
    /// among those on it (only `only`, if given) (CR 608.2d); with
    /// `optional` the player may stop (`Choice::Done`, last). Asks only
    /// when there is a choice to make. Returns how many came off.
    fn remove_counters_chosen(
        &mut self,
        ctx: &EffectCtx,
        id: ObjId,
        only: Option<CounterKind>,
        limit: u32,
        optional: bool,
    ) -> u32 {
        let def = self
            .objects
            .get(ctx.source)
            .or_else(|| self.lki.get(&ctx.source).map(|l| &l.object))
            .map(|o| o.def);
        let mut removed = 0;
        for _ in 0..limit {
            let Some(o) = self.objects.get(id) else {
                break;
            };
            if o.zone != Zone::Battlefield {
                break;
            }
            let kinds: SmallVec<[CounterKind; 4]> = o
                .counters
                .iter()
                .filter(|(k, n)| *n > 0 && only.is_none_or(|w| w == *k))
                .map(|(k, _)| *k)
                .collect();
            let n = kinds.len();
            if n == 0 {
                break;
            }
            let i = match def {
                Some(def) if n > 1 || optional => {
                    let mut options: Vec<Choice> = (0..n).map(Choice::Mode).collect();
                    if optional {
                        options.push(Choice::Done);
                    }
                    let labels = kinds
                        .iter()
                        .map(|k| format!("remove a {}", crate::decision::counter_label(*k)))
                        .collect();
                    self.choose_mid_labeled(
                        ctx.controller,
                        DecisionKind::ChooseOption { def },
                        options,
                        labels,
                    )
                }
                _ => 0,
            };
            if i >= n {
                break;
            }
            self.remove_counters(id, kinds[i], 1);
            removed += 1;
        }
        removed
    }

    /// Up to `cap` of the cards `cands` that a search found, chosen one
    /// at a time by `searcher`, who may stop (`Choice::Done`, last) (CR
    /// 701.19b: a search for cards with a stated quality may find fewer).
    /// The first option, the default, takes the next card in `cands`'
    /// order. Asks only when there is a card to choose.
    fn find_some(&mut self, searcher: PlayerId, mut cands: Vec<ObjId>, cap: usize) -> Vec<ObjId> {
        let mut out = Vec::new();
        while out.len() < cap && !cands.is_empty() {
            let mut options: Vec<Choice> = cands
                .iter()
                .map(|c| Choice::Discard {
                    card: *c,
                    def: self.objects[*c].def,
                })
                .collect();
            options.push(Choice::Done);
            let k = self.choose_mid(searcher, DecisionKind::ChooseCard, options);
            if k >= cands.len() {
                break;
            }
            out.push(cands.remove(k));
        }
        out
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

    /// CR 702.62a, 712.12: "you may play it": the land face of a modal
    /// double-faced card whose last time counter was removed, if its owner
    /// could play a land now (their turn, a land play left; CR 305.2-3).
    fn suspend_land_face(&self, card: ObjId) -> Option<crate::card::CardRef> {
        let o = self.objects.get(card)?;
        let d = self.pool.get(o.def);
        if d.layout != Layout::ModalDfc
            || self.active_player != o.owner
            || !self.may_play_another_land(o.owner)
        {
            return None;
        }
        (0..u8::try_from(d.faces.len()).unwrap_or(0)).find_map(|i| self.land_face(card, i))
    }

    /// The suspend trigger's "you may play it" for a card with a land face
    /// it may be played as (`suspend_land_face`): its owner chooses whether
    /// to, then (when the front can be cast too) which, casting first.
    fn play_suspended(&mut self, card: ObjId) {
        let Some(land) = self.suspend_land_face(card) else {
            return;
        };
        self.objects[card].alt = AltCast::None;
        let p = self.objects[card].owner;
        let main = self.objects[card].def;
        if self.choose_mid(
            p,
            DecisionKind::CastFromExile { card },
            vec![Choice::Accept, Choice::Decline],
        ) != 0
        {
            return;
        }
        let cast = self.exile_castable_as(p, card, AltCast::Suspend, main)
            && self.choose_mid_labeled(
                p,
                DecisionKind::ChooseOption { def: main },
                vec![Choice::Mode(0), Choice::Mode(1)],
                vec![
                    format!("cast {}", self.pool.get(main).name),
                    format!("play {}", self.pool.get(land).name),
                ],
            ) == 0;
        if cast {
            self.exile_casts
                .get_or_insert_with(Box::default)
                .pending
                .push((p, card, AltCast::Suspend));
            return;
        }
        // CR 305.1, 712.12: played as its land face, a land play.
        self.objects[card].def = land;
        let new = self.move_object(card, Zone::Battlefield, true);
        self.land_played(p, new, Zone::Exile);
    }

    /// "You may cast it": if `card` can be cast `alt`'s way, its owner
    /// chooses; a yes casts it as the resolution finishes. Whether it will
    /// be cast.
    pub(super) fn offer_exile_cast(&mut self, card: ObjId, alt: AltCast) -> bool {
        let p = self.objects[card].owner;
        self.offer_exile_cast_by(card, alt, p)
    }

    pub(super) fn offer_exile_cast_by(&mut self, card: ObjId, alt: AltCast, p: PlayerId) -> bool {
        self.offer_exile_cast_where(card, alt, p, &|_, _| true)
    }

    /// The faces a card may be cast as when an effect lets it be cast: as
    /// printed on its front, as its Adventure or Omen (CR 715.3, 720.3a),
    /// or, a split card, as either half (CR 709.3; never the whole card,
    /// and not an aftermath half, which is cast only from a graveyard).
    pub(super) fn effect_cast_faces(&self, card: ObjId) -> SmallVec<[crate::card::CardRef; 3]> {
        let main = self.objects[card].def;
        let d = self.pool.get(main);
        let mut out = SmallVec::new();
        if d.layout != Layout::Split || d.faces.is_empty() {
            out.push(main);
        }
        if matches!(d.layout, Layout::Adventure | Layout::Omen | Layout::Split) {
            for (i, f) in d.faces.iter().enumerate() {
                if (d.layout == Layout::Split && i >= 2)
                    || self.pool.get(*f).keywords.contains(Keyword::Aftermath)
                {
                    continue;
                }
                out.push(*f);
            }
        }
        out
    }

    /// The face `p` casts `card` as, of `faces` (asked when there are
    /// several); another than its front is remembered for the cast
    /// (`ExileCasts::transformed`).
    pub(super) fn choose_cast_face(
        &mut self,
        p: PlayerId,
        card: ObjId,
        faces: &[crate::card::CardRef],
    ) -> crate::card::CardRef {
        let main = self.objects[card].def;
        let face = match faces {
            [] => main,
            [f] => *f,
            _ => {
                let labels = faces
                    .iter()
                    .map(|f| format!("cast {}", self.pool.get(*f).name))
                    .collect();
                let k = self.choose_mid_labeled(
                    p,
                    DecisionKind::ChooseOption { def: main },
                    (0..faces.len()).map(Choice::Mode).collect(),
                    labels,
                );
                faces[k.min(faces.len() - 1)]
            }
        };
        if face != main {
            self.exile_casts
                .get_or_insert_with(Box::default)
                .transformed
                .push((card, face));
        }
        face
    }

    /// The ways a permission with spell filter `f` lets card `id` be cast
    /// (`PlayableExile::faces`): the card itself, judged with its
    /// characteristics, and each face a card can be cast as from where it
    /// is (an Adventure, Omen, split half, or modal back face), judged
    /// with that face's (CR 715.3a-b, 709.3a, 712.11c). `None`: no way.
    fn permitted_faces(
        &self,
        f: &crate::card::ObjFilter,
        id: ObjId,
        source: ObjId,
        you: PlayerId,
    ) -> Option<u8> {
        let o = &self.objects[id];
        // A card exiled face down is judged as the spell it would be
        // ("you may cast it if it's a creature spell", Vivien, Champion of
        // the Wilds): its controller may look at it (CR 406.3).
        let c = if o.exiled_face_down() {
            self.printed(o.def)
        } else {
            self.zone_characteristics(id, o)
        };
        let main_ok = f.matches(id, o.owner, &c, Some(source), Some(you));
        let def = self.pool.get(o.def);
        if def.faces.is_empty()
            || !matches!(
                def.layout,
                Layout::Adventure | Layout::Omen | Layout::Split | Layout::ModalDfc
            )
        {
            return main_ok.then_some(crate::state::PlayableExile::FACES_ALL);
        }
        let mut mask = u8::from(main_ok);
        for (i, face) in def.faces.iter().enumerate().take(7) {
            let fc = self.printed(*face);
            if f.matches(id, o.owner, &fc, Some(source), Some(you)) {
                mask |= 1 << (i + 1);
            }
        }
        let all = (1u16 << (def.faces.len().min(7) + 1)) - 1;
        match mask {
            0 => None,
            m if u16::from(m) == all => Some(crate::state::PlayableExile::FACES_ALL),
            m => Some(m),
        }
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
        let main = self.objects[card].def;
        let mut faces = self.effect_cast_faces(card);
        if faces.as_slice() == [main] {
            return fits(self, main) && self.offer_exile_cast_as(card, alt, p, main, card);
        }
        faces.retain(|f| fits(self, *f) && self.exile_castable_as(p, card, alt, *f));
        if faces.is_empty() {
            return false;
        }
        let k = self.choose_mid(
            p,
            DecisionKind::CastFromExile { card },
            vec![Choice::Accept, Choice::Decline],
        );
        if k != 0 {
            return false;
        }
        self.choose_cast_face(p, card, &faces);
        self.exile_casts
            .get_or_insert_with(Box::default)
            .pending
            .push((p, card, alt));
        true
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
        let face = self.objects[card].def;
        self.offer_exile_cast_as(card, alt, p, face, shown)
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

    /// CR 702.85a: exile cards from the top of the library until a nonland
    /// card with lesser mana value; it may be cast free; the rest go to the
    /// bottom in a random order.
    /// Discover N (CR 701.57a) is the same with mana value N or less, and
    /// the card goes to the hand if not cast.
    fn cascade(&mut self, ctx: &EffectCtx, discover: Option<u32>) {
        let p = ctx.controller;
        let mv = if let Some(n) = discover {
            n + 1
        } else {
            let obj = self
                .objects
                .get(ctx.source)
                .or_else(|| self.lki.get(&ctx.source).map(|l| &l.object));
            let Some(obj) = obj else {
                return;
            };
            self.mana_value(obj)
        };
        let mut exiled: Vec<ObjId> = Vec::new();
        let mut hit = None;
        while let Some(top) = self.player(p).library.last().copied() {
            let new = self.move_object(top, Zone::Exile, true);
            let d = self.pool.get(self.objects[new].def);
            if !d.is_land() && self.mana_value(&self.objects[new]) < mv {
                hit = Some(new);
                break;
            }
            exiled.push(new);
        }
        // "If the discovered card's mana value is less than 10" (Hit the
        // Mother Lode): kept before it is cast.
        if discover.is_some()
            && let Some(h) = hit
        {
            let mv = self.mana_value(&self.objects[h]);
            if let Some(log) = self.this_way.as_mut() {
                log.discovered = Some(mv);
            }
        }
        // The spell cast has the lesser mana value, whichever face it
        // is (CR 702.85a; discover, CR 701.57a).
        let below = |st: &Self, f: crate::card::CardRef| st.pool.get(f).mana_cost.mana_value() < mv;
        if let Some(h) = hit {
            if !self.offer_exile_cast_where(h, AltCast::Free, p, &below) {
                if discover.is_some() {
                    self.move_object(h, Zone::Hand, false);
                } else {
                    exiled.push(h);
                }
            } else if discover.is_some() {
                self.exile_casts
                    .get_or_insert_with(Box::default)
                    .discovered
                    .push(h);
            }
        }
        rand::seq::SliceRandom::shuffle(exiled.as_mut_slice(), &mut self.rng);
        for id in exiled {
            if self.objects.get(id).is_some_and(|o| o.zone == Zone::Exile) {
                self.move_object(id, Zone::Library, false);
            }
        }
    }

    /// CR 702.60a: the player may reveal the top N cards (set aside in
    /// exile while they choose); if they do, each with the source's name may be cast without
    /// paying its mana cost; the rest go on the bottom in their order.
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
        let name = d.name.clone();
        if self.player(p).library.is_empty()
            || self.choose_mid(
                p,
                DecisionKind::YouMay { def },
                vec![Choice::Accept, Choice::Decline],
            ) != 0
        {
            return;
        }
        let mut revealed = Vec::new();
        for _ in 0..n {
            let Some(top) = self.player(p).library.last().copied() else {
                break;
            };
            revealed.push(self.move_object(top, Zone::Exile, true));
        }
        let mut rest = Vec::new();
        for id in revealed {
            let same = self
                .objects
                .get(id)
                .is_some_and(|o| o.zone == Zone::Exile && self.pool.get(o.def).name == name);
            if !(same && self.offer_exile_cast_by(id, AltCast::Free, p)) {
                rest.push(id);
            }
        }
        for id in rest {
            if self.objects.get(id).is_some_and(|o| o.zone == Zone::Exile) {
                self.move_object(id, Zone::Library, false);
            }
        }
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
        let def = self
            .objects
            .get(ctx.source)
            .filter(|o| o.zone == Zone::Battlefield)
            .map(|o| o.def);
        // "Whenever a creature you control exploits a nontoken creature"
        // (Skull Skaab): emitted as the sacrifice happens, so a Skaab that
        // exploits itself still sees it (it looks back in time).
        self.emit(Event::Exploited {
            creature: ctx.source,
            victim,
        });
        self.exploited.push((ctx.source, victim));
        self.sacrifice(victim);
        let Some(def) = def else {
            return;
        };
        let pool = std::sync::Arc::clone(&self.pool);
        for a in &pool.get(def).ability_ids {
            if let AbilityDef::Triggered(t) = pool.ability(*a)
                && t.trigger == crate::card::TriggerSpec::Exploits
            {
                self.queue_builtin(p, *a, ctx.source, def);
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
    /// controller. Lapsed encodings are dropped (702.99c).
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
                    .is_some_and(|o| o.zone == Zone::Battlefield)
        });
        let cards: Vec<ObjId> = self
            .encoded
            .iter()
            .filter(|(_, c)| *c == creature)
            .map(|(card, _)| *card)
            .collect();
        let controller = self.objects[creature].controller;
        let ability = self.pool.builtin(crate::card::Builtin::Cipher);
        for card in cards {
            let def = self.objects[card].def;
            self.queue_builtin(controller, ability, card, def);
        }
    }

    /// CR 702.34a: a spell cast with flashback is exiled instead of going
    /// anywhere else as it leaves the stack.
    pub(super) fn leave_stack(&mut self, spell: ObjId) {
        // CR 704.5e: a copy of a spell ceases to exist off the stack.
        if self.objects[spell].cast.copy() {
            self.remove_from_game(spell);
            return;
        }
        // CR 702.81a: retrace casts from the graveyard without exiling.
        let o = &self.objects[spell];
        let zone = if (o.cast.flashback() && !self.pool.get(o.def).retrace)
            || o.alt == AltCast::FreeExile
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
        {
            Zone::Exile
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
        sources: &Sources,
        options: &mut Vec<Choice>,
    ) {
        let grants = self.grants_exist();
        if self.activated_sources == 0 && !grants {
            return;
        }
        let pool = self.player(p).mana_pool;
        let life = self.player(p).life;
        let all_sources = sources;
        // CR 602.1: "Any player may activate this ability." on another
        // player's permanent.
        let foreign: Vec<ObjId> = if self.foreign_activated_sources > 0 {
            self.battlefield
                .iter()
                .copied()
                .filter(|id| {
                    let o = &self.objects[*id];
                    o.controller != p && self.flags_of(o).has_foreign_activated()
                })
                .collect()
        } else {
            Vec::new()
        };
        for id in self.permanents_of(p).chain(foreign) {
            let o = &self.objects[id];
            if !grants && !self.flags_of(o).has_activated() {
                continue;
            }
            let own = o.controller == p;
            let Some(c) = self.characteristics(id) else {
                continue;
            };
            // Restricted mana that may be spent on this source's abilities
            // first (CR 106.6).
            let restricted = self.with_restricted(
                p,
                all_sources,
                Spend::Ability(Some(&c), crate::card::SpendWays::default()),
            );
            let source_sources = restricted.as_ref().unwrap_or(all_sources);
            let sick = c.is_creature()
                && !o.controlled_since_turn_start
                && !c.has(Keyword::Haste)
                && !self.activates_as_haste(o.controller);
            // CR 602.5: "its activated abilities can't be activated"
            // (Arrest), or all but its mana abilities (CR 605.1a).
            let barred = c.has(Keyword::CantActivate);
            let barred_nonmana = c.has(Keyword::CantActivateNonMana);
            let granted_once = self.flags_of(o).has_granted_once();
            for a in &c.abilities {
                let AbilityDef::Activated(ab) = self.pool.ability(*a) else {
                    continue;
                };
                if barred || (barred_nonmana && !ab.is_mana_ability()) {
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
                // Jace's Machinations: loyalty abilities any time an instant
                // could be cast.
                // Jace's Machinations, Teferi, Master of Time, Leonin
                // Shikari: any time an instant could be cast.
                let instant_ok = (ab.is_loyalty() && self.loyalty_any_time_for(p, id))
                    || (self.player_static_sources > 0 && self.activate_rule(p, id, ab, false));
                if ab.sorcery_speed && !sorcery_timing && !instant_ok {
                    continue;
                }
                if !self.activation_allowed(ab, *a, p, id) {
                    continue;
                }
                // "X is the mana value of that card": none exiled, no X.
                if ab.cost.x_exiled_mv && self.exiled_with(id).next().is_none() {
                    continue;
                }
                if ab.from_hand
                    || (ab.from_graveyard && !ab.also_battlefield)
                    || ab.from_exile
                    || (ab.per_turn > 0
                        && self
                            .activated_once
                            .iter()
                            .filter(|x| **x == (id, *a))
                            .count()
                            >= usize::from(ab.per_turn))
                    || (granted_once
                        && self.once_granted(id, *a)
                        && self.activated_once.contains(&(id, *a)))
                {
                    continue;
                }
                if let Some(k) = ab.keyword
                    && !self.keyword_allows(k, id, *a)
                {
                    continue;
                }
                // CR 302.6: a creature's {T} needs it to have been controlled
                // since the turn began.
                if ab.cost.tap && (o.tapped || sick) {
                    continue;
                }
                // CR 107.6: {Q} untaps a tapped source.
                if ab.cost.untap && (!o.tapped || sick) {
                    continue;
                }
                let mut req = self.activation_mana(id, ab, p);
                // A cost that depends on the target: the cheapest target.
                // `pool.equip_discounts` holds for the whole corpus; a
                // discount for the target applies only to an equip ability
                // or an Equipment's (`reduce_for_target`), so the others
                // skip listing the targets.
                if self.target_reduces(ab)
                    && (ab.is_equip()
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
                    let ways = crate::card::SpendWays::of_ability(ab);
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
                            req.generic,
                            ab.cost.tap.then_some(id),
                        ))
                        .collect();
                    &bent
                } else {
                    sources
                };
                // A source tapped as a cost cannot also tap for mana.
                let payable = if ab.cost.tap {
                    let rest: Sources = sources.iter().filter(|(s, _)| *s != id).copied().collect();
                    self.payable(p, &rest, &pool, &req, life, Some(id))
                } else {
                    self.payable(p, sources, &pool, &req, life, Some(id))
                };
                if !payable {
                    continue;
                }
                if !self.targets_available(p, &ab.targets, Some(id)) {
                    continue;
                }
                // A modal ability needs a mode it can choose (CR 700.2).
                if let [crate::card::Effect::Modes(modes)] = ab.effects.as_slice()
                    && !modes.iter().enumerate().any(|(i, m)| {
                        !self.mode_used(id, *a, i, m)
                            && self.targets_available(p, &m.targets, Some(id))
                    })
                {
                    continue;
                }
                if ab.cost.crew > 0 && self.crew_power(p, id, CrewWay::of(ab)) < ab.cost.crew {
                    continue;
                }
                if let Some((k, n)) = ab.cost.remove_counters
                    && ab.cost.remove_among.is_none()
                    && if ab.cost.remove_from_creature {
                        self.counter_cost_creature(p, k, n).is_none()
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
                // CR 606.3: one loyalty ability per planeswalker per turn, at
                // sorcery speed; CR 606.5: a −N cost needs N loyalty.
                if ab.is_loyalty() {
                    if !(sorcery_timing
                        || self.loyalty_any_time_for(p, id)
                        || (self.player_static_sources > 0 && self.activate_rule(p, id, ab, false)))
                        || !self.loyalty_room(p, id, ab)
                    {
                        continue;
                    }
                    let need = u32::try_from(
                        -ab.cost.loyalty
                            - if self.player_static_sources > 0 {
                                i32::from(self.loyalty_cost_add(p))
                            } else {
                                0
                            },
                    )
                    .unwrap_or(0);
                    if o.counters(CounterKind::Loyalty) < need {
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
                // One option per way to pay the costs that need a choice.
                let sacrifices: Vec<Option<ObjId>> = match &ab.cost.sacrifice {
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
                        if granter_cost && ab.cost.chosen == crate::card::ChosenCost::Tap {
                            g.retain(|g| !self.objects[*g].tapped);
                        }
                        if g.is_empty() {
                            continue;
                        }
                        g.into_iter().map(Some).collect()
                    }
                    None | Some(SacCost::This | SacCost::Granter) => vec![None],
                    // "Sacrifice X Goats", "Tap X untapped artifacts you
                    // control": X is announced after, and the engine
                    // picks them as the cost is paid (CR 602.2b).
                    // "Exile one or more ... with total mana value X": not
                    // without one.
                    Some(SacCost::Filter(f)) if ab.cost.sacrifice_any == 5 => {
                        if self.cost_mv_totals(p, f, id) & !1 == 0 {
                            continue;
                        }
                        vec![None]
                    }
                    Some(SacCost::Filter(_)) if ab.cost.sacrifice_any > 0 => vec![None],
                    Some(SacCost::Filter(_)) if ab.cost.taps_chosen() => {
                        self.tap_cost_options(p, ab, id, sources)
                    }
                    Some(SacCost::Filter(f)) => {
                        let mut c = self.sacrifice_candidates(p, f, id);
                        // "{Q}, Untap two tapped blue creatures you
                        // control" (Crackleburr): the source, untapped by
                        // {Q}, isn't one of them.
                        if ab.cost.untap && ab.cost.chosen == crate::card::ChosenCost::Untap {
                            c.retain(|cand| *cand != id);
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
                let discards: Vec<Option<ObjId>> = if ab.cost.discard > 0 {
                    let mut c: Vec<Option<ObjId>> = self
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
                    c
                } else {
                    vec![None]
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

    /// The Auras and Equipment attached to `obj` that grant it ability `a`
    /// (`Recipient::Granter`), those controlled by `controller` if given:
    /// each grant is its own ability (CR 113.2c). Only for abilities that
    /// name their granter, so the battlefield scan is rare.
    #[cold]
    #[inline(never)]
    pub(super) fn granters_of(
        &self,
        obj: ObjId,
        a: crate::card::AbilityId,
        controller: Option<PlayerId>,
    ) -> SmallVec<[ObjId; 2]> {
        self.battlefield
            .iter()
            .copied()
            .filter(|g| {
                let o = &self.objects[*g];
                o.attached_to == Some(obj)
                    && controller.is_none_or(|p| o.controller == p)
                    && self.characteristics(*g).is_some_and(|c| {
                        c.abilities.iter().any(|s| {
                            matches!(self.pool.ability(*s), AbilityDef::Static(st)
                                if st.parts.contains(&Modification::AddAbility(a)))
                        })
                    })
            })
            .collect()
    }

    /// Whether permanent `id` has an activated mana ability: printed
    /// (`DefFlags::MANA_ABILITY`) or granted ("Equipped creature has '{T},
    /// Sacrifice this artifact: Add three mana of any one color.'", Lotus
    /// Ring). The characteristics are read only while grants exist.
    fn has_mana_ability_now(&self, id: ObjId) -> bool {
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
        if matches!(self.pool.ability(ability), AbilityDef::Activated(a) if a.cost.loyalty != 0) {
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
        if let AbilityDef::Activated(a) = self.pool.ability(ability) {
            if a.is_loyalty() {
                self.loyalty_activated.push(source);
            }
            if a.per_turn > 0
                || a.keyword == Some(ActivatedKeyword::Boast)
                || a.counted
                || self.once_granted(source, ability)
            {
                self.activated_once.push((source, ability));
            }
            if a.once_ever || a.keyword.is_some_and(ActivatedKeyword::once_ever) {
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
            sized: 0,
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
        // The grant this instance of the ability came from (CR 113.2c),
        // for its "Blazing Torch" as it resolves.
        if let Some(g) = sacrifice
            && self.pool.ability_names_granter(ability)
        {
            self.granters.push((obj, g));
        }
        // CR 602.2b, 601.2b: X in the activation cost is announced before
        // targets are chosen. (A mana ability's X in its mana cost is paid
        // as it is activated, Wizard's Rockets, and isn't asked; one that
        // removes X counters, a storage land's, is: CR 107.3, 605.3b.)
        let has_x = matches!(
            self.pool.ability(ability),
            AbilityDef::Activated(a) if ((a.cost.mana.has_x()
                || a.cost.remove_x
                || a.cost.sacrifice_any > 0
                || a.cost.loyalty_x
                || a.cost.energy_x
                || a.cost.behold.as_ref().is_some_and(|b| b.x)
                || a.cost.exile_cards.as_ref().is_some_and(|g| g.x))
                && !a.is_mana_ability())
                || ((a.cost.remove_x || a.cost.sacrifice_any > 0) && a.is_mana_ability())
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
    /// it "can't be beamed up" (Marooned), or (`granted`) it is a
    /// permanent giving cards beam me up ("Scotty can't be beamed up to
    /// cast a spell this way.").
    pub(super) fn cant_be_beamed_up(&self, id: ObjId, granted: bool) -> bool {
        let Some(c) = self.characteristics(id) else {
            return false;
        };
        c.has(crate::card::Keyword::CantBeBeamedUp)
            || granted
                && c.abilities.iter().any(|a| {
                    matches!(self.pool.ability(*a),
                        AbilityDef::CardGrant(g) if matches!(g.grant, crate::card::GrantedWay::BeamMeUp))
                })
    }

    /// The values of X the caster can pay for (CR 601.2b, 601.2h), in
    /// increasing order.
    #[allow(clippy::too_many_lines)] // one cap per kind of X cost
    pub(super) fn x_options(&self, spell: ObjId) -> Vec<Choice> {
        const MAX_X: u32 = MAX_X_TRIED;
        if matches!(
            self.objects[spell].alt,
            AltCast::Free
                | AltCast::Suspend
                | AltCast::FreeExile
                | AltCast::PayLife
                | AltCast::PayEnergy
                | AltCast::DiscardCost
                | AltCast::Granted
        ) {
            return vec![Choice::X(0)];
        }
        let caster = self.objects[spell].controller;
        // An activated ability's X (CR 602.2b): its cost, from the sources
        // that may pay for its source's abilities.
        let ability =
            self.objects[spell]
                .ability
                .and_then(|sa| match self.pool.ability(sa.ability) {
                    AbilityDef::Activated(a) => Some((sa.source, a)),
                    _ => None,
                });
        let sources = match ability {
            Some((source, a)) => {
                let mut s = self.ability_sources(caster, source, a);
                // A source tapped as a cost cannot also tap for mana
                // (Treasure Vault's {X}{X}, {T}).
                if a.cost.tap {
                    s.retain(|(id, _)| *id != source);
                }
                if a.cost.waterbend || a.cost.convoke {
                    let own = a.cost.tap.then_some(source);
                    s.extend(self.cost_tap_helpers(caster, &a.cost, u32::MAX, own));
                }
                s
            }
            None => self.spell_sources(spell),
        };
        let exclude = ability.map(|(source, _)| source);
        let pool = self.player(caster).mana_pool;
        // "X target creatures": X can't exceed the creatures there are to
        // target (CR 601.2c).
        let max_x = match self.targets_of(spell).last() {
            Some(s @ TargetSpec::Many(i)) if self.pool.many(*i).min == crate::card::Num::X => {
                u32::try_from(self.legal_targets(caster, *s, Some(spell)).len()).unwrap_or(MAX_X)
            }
            _ => MAX_X,
        };
        // "As an additional cost to cast this spell, discard X cards": X
        // can't exceed the other cards in hand.
        let add = self.additional_of(spell);
        let max_x = if add.discard_x {
            let n = self
                .discard_candidates(caster, add.discard_filter.as_ref(), spell)
                .len();
            max_x.min(u32::try_from(n).unwrap_or(MAX_X))
        } else {
            max_x
        };
        // "blight X. X can't be greater than the greatest toughness among
        // creatures you control." (Soul Immolation).
        let max_x = if add.blight_x && ability.is_none() {
            let t = self
                .battlefield
                .iter()
                .filter(|&&c| self.objects[c].controller == caster)
                .filter_map(|&c| self.characteristics(c))
                .filter(crate::state::Characteristics::is_creature)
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
                    && !(caster == self.active_player
                        && self.step.is_main()
                        && self.stack.len() <= 1)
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
                    u32::from(self.loyalty_cost_add(caster))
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
                let n = self.sacrifice_candidates(caster, f, spell).len();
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
                Some(SacCost::Filter(f)) => Some(self.cost_mv_totals(caster, f, source) & !1),
                _ => Some(0),
            },
            _ => None,
        };
        // "As an additional cost to cast this spell, sacrifice an artifact
        // or creature with mana value X" (Nahiri's Sacrifice): X is the
        // mana value of a permanent that may be sacrificed (CR 601.2b).
        let sac_mvs = match &add.sacrifice {
            Some(SacCost::Filter(f)) if ability.is_none() && add.sacrifice_sets_x() => Some(
                self.sacrifice_candidates(caster, f, spell)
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
                    let mut c = self.sacrifice_candidates(caster, f, source);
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
            let o = &self.objects[spell];
            self.pool
                .get(o.def)
                .flashback
                .as_deref()
                .filter(|fb| o.cast.flashback() && fb.exile_cards.is_some())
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
        // "with mana value X": only an X some object fits (the targets
        // that follow must be chosen, CR 601.2c).
        let x_specs: SmallVec<[TargetSpec; 2]> = self
            .targets_of(spell)
            .iter()
            .copied()
            .filter(|s| {
                !matches!(s, TargetSpec::UpTo(_))
                    && match self.pool.base_spec(*s) {
                        TargetSpec::Filtered(f)
                        | TargetSpec::SpellFiltered(f)
                        | TargetSpec::GraveyardCard { filter: f, .. }
                        | TargetSpec::ExileCard { filter: f, .. } => {
                            self.pool.filter(f).status.mana_value_x
                        }
                        _ => false,
                    }
            })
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
        // "This spell costs {1} less to cast for each creature tapped this
        // way": a greater X can be cheaper.
        let reduces = ability.is_none()
            && add.sacrifice_any > 0
            && self
                .pool
                .get(self.objects[spell].def)
                .self_cost
                .as_ref()
                .is_some_and(|c| c.times == crate::card::Num::X);
        // "This spell costs {3} less to cast if it targets ..." with {X}
        // (Lullmage's Domination, Torch Breath): X is chosen before the
        // targets (CR 601.2b-c), so an X the reduction would pay for is
        // offered while some object could be such a target; the targets
        // that can't then pay for it are refused (`target_payable`).
        let target_less = match ability {
            None if self.objects[spell].targets.is_empty() => self
                .pool
                .get(self.objects[spell].def)
                .target_cost
                .as_deref()
                .filter(|tc| tc.0 < 0)
                .filter(|tc| {
                    self.battlefield
                        .iter()
                        .chain(self.stack.iter())
                        .any(|id| self.target_fits(&tc.1, Target::Object(*id), caster, spell))
                })
                .map(|tc| tc.0),
            _ => None,
        };
        let pays_at = |x: u32| {
            let mut req = match ability {
                Some((source, a)) => self.activation_mana_x(source, a, x, caster),
                None => self.spell_requirements(spell, x),
            };
            if let Some(less) = target_less {
                adjust_generic(&mut req, less);
            }
            // "waterbend {X}": X of the artifacts and creatures may help
            // (CR 701.67b); none are among the sources before X is known.
            if ability.is_none() && add.waterbend && add.mana.has_x() && x > 0 {
                let mut s = sources.clone();
                s.extend(self.waterbend_sources(caster, x, None));
                return self.payable(caster, &s, &pool, &req, self.player(caster).life, exclude);
            }
            if let Some(SacCost::Filter(f)) = tap_x
                && x > 0
            {
                let (src, skip) = ability.map_or((spell, false), |(s, a)| (s, a.cost.tap));
                let pays = |picks: &SmallVec<[ObjId; 4]>| match ability {
                    Some((s, a)) => self.tap_cost_pays(caster, a, s, &sources, &req, picks),
                    None => {
                        self.payable_tapping(caster, &without(&sources, picks), &req, None, picks)
                    }
                };
                return self
                    .tap_picks_where(caster, f, src, skip, x as usize, None, &sources, pays)
                    .is_some_and(|picks| picks.len() == x as usize && pays(&picks));
            }
            self.payable(
                caster,
                &sources,
                &pool,
                &req,
                self.player(caster).life,
                exclude,
            )
        };
        let mut blocked = false;
        // A cost that a greater X makes cheaper ("costs {1} less for each
        // creature tapped this way") is tried for every X up to the
        // bound: no more than one per permanent beyond a plain bound.
        let bound = if reduces {
            MAX_X.min(30 + u32::try_from(self.battlefield.len()).unwrap_or(0))
        } else {
            MAX_X
        };
        (0..=max_x.min(bound))
            .filter(|x| {
                if blocked {
                    return false;
                }
                let ok = pays_at(*x);
                if !ok && !reduces {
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
            .filter(|x| totals.is_none_or(|t| *x > 0 && t & (1u64 << *x) != 0))
            .filter(|x| sac_mvs.is_none_or(|m| *x < 64 && m & (1u64 << *x) != 0))
            // "X can't be 0."; "Sacrifice one or more artifacts" (4).
            .filter(|x| {
                *x > 0
                    || !ability.is_some_and(|(_, a)| a.cost.x_not_zero || a.cost.sacrifice_any == 4)
            })
            .map(Choice::X)
            .collect()
    }

    /// The damage or counters `spell` divides among its variable target
    /// group (CR 601.2d), as it is being cast; `None` if it divides
    /// nothing.
    pub(super) fn divided_total(&self, spell: ObjId) -> Option<u32> {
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
            source: o.ability.map_or(spell, |a| a.source),
            controller: o.controller,
            targets: Vec::new(),
            division: Vec::new(),
            legal: Vec::new(),
            trigger_obj: o.ability.and_then(|a| a.trigger_obj),
            trigger_player: o.ability.and_then(|a| a.trigger_player),
            trigger_other: None,
            trigger_amount: o.ability.map_or(0, |a| a.trigger_amount),
            created: None,
            revealed: Vec::new(),
            x: self.x_of(spell),
            did: true,
            chosen: Chosen::None,
            couldnt: 0,
            created_tokens: SmallVec::new(),
            counts: None,
            echo_free: false,
            source_left: false,
        };
        let amount = find(self, &ctx, self.effects_of(spell))?;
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
        }
    }

    /// The permanents a stack object targets become its targets.
    fn emit_targeted_objects(&mut self, obj: ObjId) {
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
            self.log_event(crate::card::TurnEvent::Searched, p, 1);
            let lib = &self.player(p).library;
            let skip = lib.len().saturating_sub(self.search_limit(p));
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
            if c.side == usize::MAX {
                self.move_object(c.obj, Zone::Hand, false);
            } else {
                let id = self.new_object(c.def, p, Zone::Hand);
                self.player_mut(p).hand.push(id);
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
                if o.owner == p && !o.exiled_face_down() && fits(*id, &self.base_characteristics(o))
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
            self.move_object(id, Zone::Hand, false);
            return;
        }
        let def = self.player_mut(p).sideboard.remove(side);
        // Its object, if sideboard cards are objects (The Holodeck).
        if side < self.player(p).outside.len() {
            let gone = self.player_mut(p).outside.remove(side);
            self.remove_from_game(gone);
        }
        // CR 701.20a: revealed as it comes in.
        if top {
            let id = self.new_object(def, p, Zone::Library);
            self.player_mut(p).library.push(id);
        } else {
            let id = self.new_object(def, p, Zone::Hand);
            self.player_mut(p).hand.push(id);
            self.emit(Event::Revealed { obj: id, def });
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
                    let req = self.spell_requirements_mode(
                        spell,
                        0,
                        other,
                        u8::try_from(**i).unwrap_or(0),
                    );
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
                    && !self.mode_cost_payable(spell, c)
                {
                    return false;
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
                let req = self.spell_requirements_mode(
                    spell,
                    0,
                    o.cast.other_cost(),
                    u8::try_from(*i).unwrap_or(0),
                );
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
        let mut sources = self.ability_sources(controller, sa.source, ab);
        let mut req = self.activation_mana_x(sa.source, ab, self.x_of(obj), controller);
        if self.target_reduces(ab)
            && let Some(t) = self.objects[obj].targets.first().copied()
        {
            self.reduce_for_target(controller, sa.source, ab, t, &mut req);
        }
        // CR 701.67a: a {T} source is tapped already, so it doesn't help.
        if ab.cost.waterbend || ab.cost.convoke {
            sources.extend(self.cost_tap_helpers(controller, &ab.cost, req.generic, None));
        }
        if let Some(k) = life_symbols {
            req.life_symbols = Some(k);
            // The permanents tapped for the cost may have taken mana the
            // announcement counted on: then any way.
            let ps = self.player(controller);
            if !self.payable(
                controller,
                &sources,
                &ps.mana_pool,
                &req,
                ps.life,
                Some(sa.source),
            ) {
                req.life_symbols = None;
            }
        }
        if let Some(want) = self.activation_spent_use(ab) {
            self.pay_recorded(obj, controller, &req, &sources, want, Some(sa.source));
        } else {
            self.pay_from(controller, &req, &sources, Some(sa.source));
        }
        if ab.is_equip() {
            self.log_event(crate::card::TurnEvent::Equipped, controller, 1);
        }
        if ab.cost.crew > 0 && ab.cost.tap_power {
            // "Tap any number of untapped creatures you control other than
            // this creature with total power 10 or greater": nothing crews.
            for c in self.choose_crew(controller, sa.source, ab.cost.crew, CrewWay::Power) {
                self.tap(c);
            }
        } else if ab.cost.crew > 0 {
            for c in self.choose_crew(controller, sa.source, ab.cost.crew, CrewWay::of(ab)) {
                self.tap(c);
                self.crewed.push((sa.source, c));
                self.emit(Event::Crewed {
                    crew: c,
                    vehicle: sa.source,
                    saddle: ab.saddles(),
                });
            }
        }
        // CR 702.49a, c: return the unblocked attacker; the Ninja will
        // attack what it was attacking.
        if ab.keyword == Some(ActivatedKeyword::Ninjutsu)
            && let Some(s) = sacrifice
        {
            // An earlier activation that never resolved (countered) left
            // its entry behind.
            self.ninjutsu.retain(|(c, _)| *c != sa.source);
            if let Some(at) = self.combat.as_ref().and_then(|cb| cb.attacker(s)) {
                self.ninjutsu.push((sa.source, at.attacking));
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
            i32::from(self.loyalty_cost_add(controller))
        } else {
            0
        };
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
                || ab.cost.behold.as_ref().is_some_and(|b| b.x)
                || ab.cost.exile_cards.as_ref().is_some_and(|g| g.x)
            {
                let mut cost = ab.cost.clone();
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
                    if cost.count == 0 || cost.taps_chosen() {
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
        if !ab.is_mana_ability() && !self.objects.contains_key(sa.source) {
            // Entries of abilities countered before resolving go here.
            let objects = &self.objects;
            self.cost_moved_source.retain(|o| objects.contains_key(*o));
            self.cost_moved_source.push(obj);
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
            self.emit(Event::Cycled {
                player: controller,
                card,
                def,
                x,
            });
        }
        // CR 605.3b: a mana ability doesn't use the stack.
        if ab.is_mana_ability() {
            let before = (self.mana_trigger_sources > 0 && ab.cost.tap).then(|| {
                (
                    self.player(controller).mana_pool,
                    self.restricted_pool.len(),
                )
            });
            self.resolve_top();
            // CR 605.4a: mana abilities it triggered by tapping its source
            // for mana resolve right after it.
            if let Some((pool, restricted)) = before {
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
                self.fire_mana_triggers(sa.source, restricted);
                self.emit(Event::TappedForMana { obj: sa.source });
            }
        }
        self.give_priority(controller);
    }

    /// The chosen values in `r` filled in from `source` ("a creature spell
    /// of the chosen type").
    pub(super) fn filled_restriction(
        &self,
        r: &crate::card::ManaRestriction,
        source: ObjId,
    ) -> crate::card::ManaRestriction {
        let chosen = r.spells.as_ref().is_some_and(|f| f.chosen)
            || r.ability_source.as_ref().is_some_and(|f| f.chosen);
        let mut out = r.clone();
        if chosen {
            let c = self
                .objects
                .get(source)
                .map(|o| o.chosen)
                .unwrap_or_default();
            let fill = |f: &crate::card::ObjFilter| {
                if f.chosen {
                    f.with_chosen(c, &self.pool)
                } else {
                    f.clone()
                }
            };
            out.spells = r.spells.as_ref().map(fill);
            out.ability_source = r.ability_source.as_ref().map(fill);
        }
        out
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

    /// Player `p` manifests dread (CR 701.62a): looks at the top two cards
    /// of their library, manifests one, and puts the other into their
    /// graveyard. The manifested permanent, if any; "whenever you manifest
    /// dread" triggers either way.
    fn manifest_dread(&mut self, p: PlayerId) -> Option<ObjId> {
        let top: Vec<ObjId> = self
            .player(p)
            .library
            .iter()
            .rev()
            .take(2)
            .copied()
            .collect();
        let mut new = None;
        let mut milled = None;
        if let Some(&first) = top.first() {
            let pick = if top.len() > 1 {
                let options: Vec<Choice> = top
                    .iter()
                    .map(|id| Choice::Target(Target::Object(*id)))
                    .collect();
                top[self.choose_mid(p, DecisionKind::ChooseCard, options)]
            } else {
                first
            };
            self.objects[pick].def = self.pool.face_down(false);
            new = Some(self.put_onto_battlefield(pick, p));
            for id in top {
                if id != pick {
                    let card = self.move_object(id, Zone::Graveyard, true);
                    // Not if a replacement put it elsewhere (CR 614.6).
                    if self
                        .objects
                        .get(card)
                        .is_some_and(|o| o.zone == Zone::Graveyard)
                    {
                        milled = Some(card);
                    }
                }
            }
        }
        self.emit(Event::ManifestedDread { player: p, milled });
        new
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
                                && matches!(
                                    self.pool.get(o.card).morph.as_deref(),
                                    Some((_, crate::card::MorphKind::Disguise))
                                )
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
            && let Some(i) = self.granters.iter().position(|(o, _)| *o == obj)
        {
            log.granter = Some(self.granters.swap_remove(i).1);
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
                source: lock.source,
                controller: lock.controller,
                targets: lock.targets,
                division: Vec::new(),
                legal: Vec::new(),
                trigger_obj: None,
                trigger_player: None,
                trigger_other: None,
                trigger_amount: 0,
                created: None,
                revealed: Vec::new(),
                x: 0,
                did: true,
                chosen: Chosen::None,
                couldnt: 0,
                created_tokens: SmallVec::new(),
                counts: None,
                echo_free: false,
                source_left: false,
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

    /// CR 601.2f–i: pay and finish casting; caster gets priority. First
    /// the Phyrexian symbols paid with life are announced (CR 601.2b).
    #[allow(clippy::too_many_lines)] // one block per kind of cost
    pub(super) fn finish_cast(
        &mut self,
        spell: ObjId,
        sacrifice: Option<ObjId>,
        discard: Option<ObjId>,
    ) {
        let mut req = self.cast_requirements(spell, sacrifice);
        // CR 601.2f, 733.1: the total cost is fixed only now, with the
        // card on the stack, and may be more than the cast was offered
        // for (Molten Monstrosity's discount by the greatest power, with
        // an Empyrial Plate counting the hand it has just left). A cost
        // that can't be paid makes the cast illegal: it is reversed,
        // nothing paid.
        // A permanent chosen to be sacrificed, returned or exiled for a
        // cost can't also be sacrificed for mana (a Treasure returned for
        // Disappearing Act): it pays one or the other.
        let kept_out = sacrifice.filter(|s| {
            self.objects
                .get(*s)
                .is_some_and(|o| o.zone == Zone::Battlefield)
                && self.sacrifices_for_mana(*s)
        });
        {
            let caster = self.objects[spell].controller;
            let ps = self.player(caster);
            let mut sources = self.spell_sources(spell);
            if let Some(s) = kept_out {
                sources.retain(|(id, _)| *id != s);
            }
            if !self.payable(caster, &sources, &ps.mana_pool, &req, ps.life, kept_out) {
                self.undo_cast(spell, false);
                return;
            }
        }
        // CR 601.2b: how the Phyrexian symbols are paid is announced
        // before the total cost is paid.
        if req.phyrexian_count() > 0 {
            match self.phyrexian_announced(spell, sacrifice) {
                // Nothing payable (a cost that changed since the offer):
                // payment as before.
                Some(u8::MAX) => {}
                Some(k) => req.life_symbols = Some(k),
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
            && let Some(source) = self.uncounterable_choice(spell, &req, kept_out)
        {
            self.flow = crate::state::Flow::ChoosingUncounterable {
                spell,
                source,
                sacrifice,
                discard,
            };
            return;
        }
        let obj = &self.objects[spell];
        let (caster, def_ref) = (obj.controller, obj.def);
        let x = self.x_of(spell);
        let flashback = obj.cast.flashback();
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
            req.generic -= self.choose_delve(spell, caster, &req);
        }
        // "Tap three untapped white creatures you control": tapped before
        // the mana is paid, so they don't also tap for it (CR 601.2h).
        let mut sacrifice = sacrifice;
        let mut tapped_paid: SmallVec<[ObjId; 4]> = SmallVec::new();
        if let (true, Some(SacCost::Filter(f))) = (
            self.additional_of(spell).taps_chosen(),
            &self.additional_of(spell).sacrifice,
        ) {
            // "tap any number of untapped creatures you control": X of
            // them (CR 601.2b), none for 0.
            let n = if self.additional_of(spell).sacrifice_any > 0 {
                x as usize
            } else {
                self.additional_of(spell).chosen_count()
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
                    |st, picks| {
                        st.payable_tapping(caster, &without(&sources, picks), &req, None, picks)
                    },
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
        // Expend (CR 700.14): the mana spent to cast spells this turn,
        // counted as the cost's mana symbols.
        let i = caster.index().min(3);
        let before = self.mana_spent_this_turn[i];
        self.mana_spent_before_cast[i] = before;
        self.mana_spent_this_turn[i] =
            before.saturating_add(u16::try_from(req.total()).unwrap_or(u16::MAX));
        let mut sources = self.spell_sources(spell);
        if let Some(s) = kept_out {
            sources.retain(|(id, _)| *id != s);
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
            if !self.payable(caster, &sources, &ps.mana_pool, &req, ps.life, None) {
                req.life_symbols = None;
            }
            self.phyrexian_life.retain(|(s, k)| *s != spell || *k > 0);
        }
        // CR 702.51c: a spell with convoke of its own remembers the
        // creatures tapped for it: those untapped before the payment and
        // tapped after it, other than creatures with mana abilities (the
        // payment taps those for mana first).
        let convokers: Option<SmallVec<[ObjId; 8]>> =
            def.keywords.contains(Keyword::Convoke).then(|| {
                let mana: SmallVec<[ObjId; 8]> =
                    self.mana_sources(caster).iter().map(|(s, _)| *s).collect();
                self.creatures_of(caster)
                    .filter(|c| !self.objects[*c].tapped && !mana.contains(c))
                    .collect()
            });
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
                Some(std::mem::take(&mut self.player_mut(caster).mana_pool)),
            ),
            None => (sources, None),
        };
        if def.spent.record || self.spent_watchers > 0 {
            let want = if self.spent_watchers > 0 {
                self.watched_spent_use(caster, spell, def.spent)
            } else {
                def.spent
            };
            self.pay_recorded(spell, caster, &req, &sources, want, kept_out);
        } else {
            self.pay_from(caster, &req, &sources, kept_out);
        }
        if let Some(kept) = set_aside {
            let pool = &mut self.player_mut(caster).mana_pool;
            for (i, n) in kept.colored.iter().enumerate() {
                pool.colored[i] += n;
            }
            pool.colorless += kept.colorless;
        }
        if let Some(before) = convokers {
            let tapped: SmallVec<[ObjId; 4]> = before
                .into_iter()
                .filter(|c| self.objects.get(*c).is_some_and(|o| o.tapped))
                .collect();
            self.convoked.retain(|(s, _)| *s != spell);
            self.convoked.push((spell, tapped));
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
        if let (Some(fb), true) = (&def.flashback, flashback) {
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
            self.pay_other_costs(caster, &c, spell, None, None);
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
            self.pay_other_costs(caster, &c, spell, pick, None);
        }
        // "Bestow—{R}, Collect evidence 6." (Detective's Phoenix; CR
        // 701.59a): the cards exiled as the cost is paid.
        if self.objects[spell].alt == AltCast::Bestow && def.bestow_evidence > 0 {
            self.collect_evidence(caster, u32::from(def.bestow_evidence), spell);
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
        // CR 702.138a: exile the other cards escape asks for, each the
        // caster's choice (unanswered, the oldest).
        // Escape a grant gives (Underworld Breach): its other cards.
        let granted_escape = if self.objects[spell].alt == AltCast::Escape
            && def.escape.is_none()
            && self.card_grants_live()
        {
            self.granted_escape(spell)
                .map(|n| (crate::mana::ManaCost::default(), n, 0))
        } else {
            None
        };
        if self.objects[spell].alt == AltCast::Escape
            && let Some(&(_, n, types)) = def.escape.as_deref().or(granted_escape.as_ref())
        {
            if types > 0 {
                self.pay_escape_types(caster, spell, types);
            } else {
                let cands = self.player(caster).graveyard.clone();
                let gone = self.choose_cost_picks(caster, cands, n as usize, None, false);
                for id in gone {
                    self.move_object(id, Zone::Exile, true);
                }
            }
        }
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
        // CR 702.190a: sneak returns the chosen unblocked attacker; the
        // permanent will attack what it was attacking.
        let sneak = self.objects[spell].alt == AltCast::Sneak;
        if sneak && let Some(c) = sacrifice {
            self.ninjutsu.retain(|(s, _)| *s != spell);
            if let Some(at) = self.combat.as_ref().and_then(|cb| cb.attacker(c)) {
                self.ninjutsu.push((spell, at.attacking));
            }
            if self.objects.contains_key(c) {
                self.move_object(c, Zone::Hand, false);
            }
        }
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
        let add_sacrifice = if alt.is_some() || sneak || web {
            None
        } else {
            sacrifice
        };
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
                if let Some(SacCost::Filter(f)) = &alt.cost.sacrifice {
                    let cands = s.sacrifice_candidates(caster, f, spell);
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
        // "If you revealed a Dragon card or controlled a Dragon as you
        // cast this spell": a reveal-from-hand cost counts as paid when the
        // caster controls a matching permanent.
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
            self.objects[spell].cast.set_beheld();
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
        // Teamwork taps creatures with the costs.
        if self.objects[spell].cast.teamwork() {
            let n = def.teamwork;
            if let Some(cs) = self.teamwork_tappers(caster, n) {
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
        // "The next noncreature spell you cast this turn has affinity for
        // artifacts": used up by this spell, if it matches; keywords it
        // gave stay with the spell (`spell_gains`).
        if self.turn_spell_changes.iter().any(|t| t.next) {
            let def = self.pool.get(self.objects[spell].def);
            let mut kept = Vec::new();
            for tc in std::mem::take(&mut self.turn_spell_changes) {
                if tc.next && Self::turn_change_applies(&tc, caster, def, spell) {
                    if let Some(g) = &tc.grant
                        && !g.keywords.is_empty()
                    {
                        self.spell_gains.push((spell, g.keywords));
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
        if self.objects[spell].cast.cast_from() == Some(Zone::Hand) {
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
        let (mut keywords, storm) = self.spell_keywords(caster, def, spell);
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
        if keywords.contains(Keyword::Cascade) {
            let ability = self.pool.builtin(crate::card::Builtin::Cascade);
            self.queue_builtin(caster, ability, spell, def_ref);
        }
        // CR 702.78a, 702.153a: "When you do, copy it" / "copy this
        // spell": one trigger for each conspire and for casualty. CR
        // 702.40a: storm is one trigger that copies it once for each spell
        // cast before it this turn; CR 702.56a: replicate, once for each
        // time its cost was paid; CR 702.69a: gravestorm, once for each
        // permanent put into a graveyard from the battlefield this turn,
        // as it last existed, whoever controlled it
        // (`TurnEvent::ToGraveyard`). The copies of one trigger are made
        // together (`Effect::CopySpell` reads the trigger's amount).
        let (single, replicated) = self.objects.get(spell).map_or((0, 0), |o| {
            (
                conspired + usize::from(o.cast.casualty()),
                o.cast.replicated(),
            )
        });
        let ability = self.pool.builtin(crate::card::Builtin::Conspire);
        for _ in 0..single {
            self.queue_builtin(caster, ability, spell, def_ref);
        }
        let mut several: SmallVec<[u32; 2]> = SmallVec::new();
        if replicated > 0 {
            several.push(replicated);
        }
        if storm {
            several.push(u32::try_from(self.cast_this_turn.len().saturating_sub(1)).unwrap_or(0));
        }
        // "When you do, copy this spell for each creature sacrificed this
        // way." (Plumb the Forbidden): X is the number its additional
        // cost sacrificed; with none, there is no trigger.
        if def.copy_per_sacrificed {
            several.push(self.x_of(spell));
        }
        if def.gravestorm {
            several.push(
                self.turn_log.tally[crate::card::TurnEvent::ToGraveyard as usize]
                    .iter()
                    .fold(0u32, |a, n| a.saturating_add(*n)),
            );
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
        self.emit_targeted(spell);
        self.give_priority(caster);
    }

    // ----- resolution -------------------------------------------------------------

    /// CR 701.5: a countered spell goes to its owner's graveyard, or where
    /// the effect says ("exile it instead", "put it on top of its owner's
    /// library instead"); flashback's exile still wins (CR 702.34a).
    /// Whether `controller` has "Spells you control can't be countered by
    /// blue or black spells this turn" (`PlayerRuleKind::
    /// SpellsUncounterableBy`) and the spell resolving now, the one
    /// countering, is of one of those colors.
    fn countered_by_banned_colors(&self, controller: PlayerId) -> bool {
        self.player_rules.iter().any(|r| {
            let crate::card::PlayerRuleKind::SpellsUncounterableBy(colors) = r.kind else {
                return false;
            };
            r.player == controller
                && self
                    .stack
                    .last()
                    .and_then(|s| self.objects.get(*s).map(|o| (*s, o)))
                    .is_some_and(|(s, o)| {
                        o.kind != ObjKind::Ability
                            && self
                                .characteristics(s)
                                .is_some_and(|c| c.colors.intersects(colors))
                    })
        })
    }

    /// "They resolve even if that ability is countered." (Rings of
    /// Brighthearth, CR 707.10): a trigger that copies a countered ability
    /// reads it as it last existed on the stack (`copy_spell_object_with`).
    fn remember_countered_ability(&mut self, id: ObjId) {
        if let Some(characteristics) = self.characteristics(id) {
            let object = self.objects[id].clone();
            self.lki.insert(
                id,
                crate::state::LastKnown {
                    object,
                    characteristics,
                    moved_to: None,
                    attacking: false,
                    blocking: false,
                    attached: SmallVec::new(),
                },
            );
        }
    }

    pub(super) fn counter_spell(
        &mut self,
        id: ObjId,
        dest: crate::card::CounteredTo,
        chooser: PlayerId,
    ) {
        use crate::card::CounteredTo;
        let Some(o) = self.objects.get(id) else {
            return;
        };
        if o.zone != Zone::Stack {
            return;
        }
        // "Spells and abilities can't be countered." (Spider-Punk).
        if self.rule_in_force(crate::card::RuleKind::NothingCountered) {
            return;
        }
        // CR 701.5a: a countered ability is removed from the stack.
        if o.kind == ObjKind::Ability {
            let def = o.def;
            self.remember_countered_ability(id);
            // Its X too (CR 707.10, 107.3). The key is never reused
            // (versioned), and abilities with X countered are rare, so the
            // entry is left in place.
            let x = self.x_chosen(id);
            self.emit(Event::Countered { spell: id, def });
            self.remove_from_game(id);
            if let Some(x) = x {
                self.x_values.push((id, x));
            }
            return;
        }
        let def = o.def;
        let controller = o.controller;
        // "This spell can't be countered.", "Spells you control can't be
        // countered.", "If X is 5 or more, this spell can't be countered"
        // (judged now, CR 101.2).
        if self.pool.get(def).uncounterable
            || self.pool.get(def).uncounterable_if.is_some_and(|(i, _)| {
                let c = self.pool.condition(i).clone();
                self.condition_for(&c, controller, id, None)
            })
            || (self.cost_change_sources > 0 && self.uncounterable_granted(id))
            || (!self.uncounterable_spells.is_empty() && self.uncounterable_spells.contains(&id))
            // "Spells you control can't be countered this turn." (Veil of
            // Summer).
            || (!self.player_rules.is_empty()
                && (self.player_rule(controller, crate::card::PlayerRuleKind::SpellsUncounterable)
                    // "Creature spells you cast this turn can't be
                    // countered." (Domri, Anarch of Bolas).
                    || self.player_rule(
                        controller,
                        crate::card::PlayerRuleKind::CreatureSpellsUncounterable,
                    ) && self
                        .characteristics(id)
                        .is_some_and(|c| c.types.contains(crate::card::CardType::Creature))
                    // "Spells you control can't be countered by blue or
                    // black spells this turn" (Autumn's Veil): the
                    // resolving spell's colors.
                    || self.countered_by_banned_colors(controller)))
        {
            return;
        }
        let flashback = o.cast.flashback() && !self.pool.get(def).retrace;
        // "If a creature spell you cast this turn was countered by a spell
        // or ability an opponent controlled" (Summoning Trap): countered
        // by the resolving spell or ability of another player.
        if self.this_way.is_some()
            && !o.cast.copy()
            && self
                .stack
                .last()
                .and_then(|s| self.objects.get(*s))
                .is_some_and(|s| s.controller != controller)
            && self.characteristics(id).is_some_and(|c| c.is_creature())
        {
            self.log_event(
                crate::card::TurnEvent::CreatureSpellCounteredByOpponent,
                controller,
                1,
            );
        }
        self.emit(Event::Countered { spell: id, def });
        if self.objects[id].cast.copy() {
            self.remove_from_game(id);
            return;
        }
        match dest {
            CounteredTo::Exile if !flashback => {
                self.move_object(id, Zone::Exile, true);
            }
            CounteredTo::ExilePermanent
                if !flashback && self.pool.get(def).types.is_permanent_type() =>
            {
                self.move_object(id, Zone::Exile, true);
            }
            CounteredTo::LibraryTop if !flashback => {
                self.move_object(id, Zone::Library, true);
            }
            CounteredTo::Suspended(n) if !flashback => {
                let new = self.move_object(id, Zone::Exile, true);
                self.make_suspended(new, n);
            }
            CounteredTo::Hand if !flashback => {
                self.move_object(id, Zone::Hand, true);
            }
            CounteredTo::LibraryTopOrBottom if !flashback => {
                let top = self.choose_mid(
                    chooser,
                    crate::decision::DecisionKind::TopOrBottom { def },
                    vec![
                        crate::decision::Choice::Accept,
                        crate::decision::Choice::Decline,
                    ],
                ) == 0;
                self.move_object(id, Zone::Library, top);
            }
            _ => self.leave_stack(id),
        }
    }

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

    /// Scry (CR 701.22) or surveil (CR 701.25) `n`: the player chooses
    /// which of the top `n` cards go down (to the bottom, or the
    /// graveyard), and the order of those going to the bottom and of the
    /// rest, put back on top.
    pub(super) fn scry_or_surveil(&mut self, p: PlayerId, n: u32, graveyard: bool) {
        // "If you've surveilled this turn" (CR 701.25c: surveil 0 is no
        // surveil).
        if graveyard && n > 0 {
            self.log_event(crate::card::TurnEvent::Surveilled, p, 1);
        }
        // "You may look at an additional two cards each time you surveil."
        // (Enhanced Surveillance).
        let n = if graveyard && n > 0 && self.player_static_sources > 0 {
            let extra: u32 = self
                .player_statics()
                .filter_map(|(who, kind)| match kind {
                    crate::card::PlayerStaticKind::SurveilExtra(k) if who == p => Some(k),
                    _ => None,
                })
                .sum();
            n.saturating_add(extra)
        } else {
            n
        };
        // "If you've scried or surveilled this turn" (CR 701.22b: scry 0
        // is no scry).
        if !graveyard && n > 0 {
            self.log_event(crate::card::TurnEvent::Scried, p, 1);
        }
        let lib = &self.player(p).library;
        let n = (n as usize).min(lib.len());
        if n == 0 {
            return;
        }
        // Top of the library is the end of the vector.
        let top: Vec<ObjId> = lib[lib.len() - n..].iter().rev().copied().collect();
        // The scrying player knows these cards where they end up.
        for id in &top {
            self.objects[*id].revealed |= 1 << p.index().min(7);
        }
        let down = self.scry_down(p, &top, graveyard);
        for id in &down {
            if graveyard {
                self.move_object(*id, Zone::Graveyard, true);
            } else {
                let lib = &mut self.player_mut(p).library;
                lib.retain(|x| x != id);
                lib.insert(0, *id);
            }
        }
        self.scry_order_top(p, p, &top, &down);
        // "for each card you put on top of your library" (Starving
        // Revenant): the cards kept on top (`ThisWay::PutOnTop`).
        if let Some(log) = &mut self.this_way {
            for id in top.iter().filter(|id| !down.contains(id)) {
                log.moved.push(crate::state::Moved {
                    old: *id,
                    new: *id,
                    from: Zone::Library,
                    to: Zone::Library,
                    owner: p,
                    sacrificed: false,
                    destroyed: false,
                    modified: false,
                });
            }
        }
        self.emit(Event::Scried {
            player: p,
            looked: u32::try_from(n).unwrap_or(0),
            down: u32::try_from(down.len()).unwrap_or(0),
            surveil: graveyard,
        });
        self.bump();
    }

    /// CR 608: resolve the top object of the stack.
    #[allow(clippy::too_many_lines)]
    pub(super) fn resolve_top(&mut self) {
        let Some(spell) = self.stack.last().copied() else {
            return;
        };
        self.resolutions_this_turn += 1;
        let obj = self.objects[spell].clone();
        if obj.kind == ObjKind::Ability {
            self.resolve_ability(spell);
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
            if !legal && self.pool.get(obj.card).bestow_face == Some(obj.def) {
                // CR 702.103e (608.3b): a bestowed Aura spell with an
                // illegal target stops being bestowed and resolves as the
                // enchantment creature spell it is.
                self.objects[spell].def = obj.card;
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
            let new = self.put_onto_battlefield(spell, obj.controller);
            if !self.spell_grants.is_empty() {
                self.apply_spell_grants(spell, new);
            }
            if let Some(Target::Object(t)) = target
                && self.objects.contains_key(new)
            {
                self.objects[new].attached_to = Some(t);
                // Before the event: its triggers read characteristics.
                self.cbump();
                self.emit(Event::Attached { obj: new, to: t });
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
            .filter(|c| c.overload_face == Some(obj.def))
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
                source: spell,
                controller: obj.controller,
                targets: obj.targets.to_vec(),
                division: self.division_of(spell),
                legal,
                trigger_obj: None,
                trigger_player: None,
                trigger_other: None,
                trigger_amount: 0,
                created: None,
                revealed: Vec::new(),
                x: self.x_of(spell),
                did: true,
                chosen: Chosen::None,
                couldnt: 0,
                created_tokens: SmallVec::new(),
                counts: None,
                echo_free: false,
                source_left: false,
            };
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
            if let Some(sp) = &spliced {
                self.apply_spliced(&ctx, sp, crate::state::targets_in(&pool, &obj).len());
            }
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
                // CR 608.3f, 707.10f: a copy of a permanent spell becomes a
                // token as it enters (not "created").
                if obj.cast.copy() {
                    self.objects[spell].kind = ObjKind::Token;
                }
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
                // casts it with flashback (CR 614.1c).
                if counters.is_none()
                    && obj.cast.flashback()
                    && obj.cast.cast_from() == Some(Zone::Graveyard)
                    && def.graveyard_cast.as_ref().is_some_and(|g| g.counter)
                {
                    counters = Some((CounterKind::PlusOnePlusOne, 1));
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
                        .filter(|(s, _)| *s == spell)
                        .map(|(_, n)| *n)
                        .sum::<u32>();
                    self.spell_counters.retain(|(s, _)| *s != spell);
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
                let with_extra = |e: super::replace::Enter| {
                    if extra > 0 {
                        e.add_counters(CounterKind::PlusOnePlusOne, extra)
                    } else {
                        e
                    }
                };
                if counters.is_some() {
                    // "that creature enters with a finality counter on it"
                    // (the permission it was cast from a graveyard by).
                    let new = self.put_onto_battlefield_with(
                        spell,
                        obj.controller,
                        with_extra(super::replace::Enter {
                            counters,
                            ..Default::default()
                        }),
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
                } else if extra > 0 && obj.alt != AltCast::Sneak && obj.alt != AltCast::Impending {
                    let finality = self
                        .exile_casts
                        .as_ref()
                        .is_some_and(|e| e.finality.contains(&spell));
                    self.put_onto_battlefield_with(
                        spell,
                        obj.controller,
                        with_extra(super::replace::Enter {
                            counters: finality.then_some((CounterKind::Finality, 1)),
                            ..Default::default()
                        }),
                    );
                } else if obj.alt == AltCast::Sneak {
                    self.enter_sneaking(spell, obj.controller);
                } else if obj.alt == AltCast::Impending
                    && let Some(n) = def.impending.as_deref().map(|i| i.0)
                {
                    // CR 702.176a: "it enters with N time counters".
                    self.put_onto_battlefield_with(
                        spell,
                        obj.controller,
                        with_extra(super::replace::Enter {
                            tapped: false,
                            counters: Some((CounterKind::Time, n)),
                            haste: false,
                            prepared: false,
                            ..Default::default()
                        }),
                    );
                } else if self
                    .exile_casts
                    .as_ref()
                    .is_some_and(|e| e.finality.contains(&spell))
                {
                    // "If you cast a spell this way, that creature enters
                    // with a finality counter on it." (CR 122.1h).
                    self.put_onto_battlefield_with(
                        spell,
                        obj.controller,
                        super::replace::Enter {
                            counters: Some((CounterKind::Finality, 1)),
                            ..Default::default()
                        },
                    );
                } else {
                    self.put_onto_battlefield(spell, obj.controller);
                }
                if let Some(outer) = paid_outer {
                    self.end_this_way(outer);
                }
                if !self.spell_grants.is_empty()
                    && let Some(new) = self.current_object(spell)
                {
                    self.apply_spell_grants(spell, new);
                }
            } else if obj.cast.copy() {
                // CR 707.10a: a copy ceases to exist off the stack (no
                // buyback to hand, no adventure in exile).
                self.leave_stack(spell);
            } else if obj.cast.adventure() {
                self.finish_adventure(spell);
            } else if obj.cast.bought_back() && !obj.cast.flashback() {
                // CR 702.27a: to its owner's hand as it resolves.
                self.move_object(spell, Zone::Hand, false);
            } else if let Some(kind) = self
                .exile_on_resolve
                .iter()
                .find(|(s, _)| *s == spell)
                .map(|e| e.1)
            {
                // "exile that card with a dream counter on it instead of
                // putting it into your graveyard as it resolves" (CR
                // 608.2n).
                self.exile_on_resolve.retain(|(s, _)| *s != spell);
                let new = self.move_object(spell, Zone::Exile, true);
                if let Some(o) = self.objects.get_mut(new)
                    && o.zone == Zone::Exile
                {
                    o.add_counters(kind, 1);
                }
            } else if obj.marks & crate::state::OBJ_PLOT_ON_RESOLVE != 0 {
                // "exile that spell instead of putting it into your
                // graveyard as it resolves. If you do, it becomes plotted."
                self.plot(spell);
            } else if (obj.alt == AltCast::Hand
                // CR 702.88a: cast from the hand, however it was paid for
                // (free, Omniscience; an alternative cost).
                || obj.cast.cast_from() == Some(Zone::Hand))
                && (def.keywords.contains(Keyword::Rebound)
                    || obj.marks & crate::state::OBJ_REBOUND != 0
                    // "Instant and sorcery spells you control have
                    // rebound." (Cast Through Time).
                    || (self.pool.stack_grants
                        && self.cost_change_sources > 0
                        && self.stack_spell_keywords(spell).contains(Keyword::Rebound)))
            {
                self.rebound(spell);
            } else if def.keywords.contains(Keyword::Paradigm) {
                self.paradigm(spell);
            } else if !(def.keywords.contains(Keyword::Cipher)
                && !obj.cast.copy()
                && self.encode(spell, obj.controller))
            {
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
                        controller: obj.controller,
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
    }

    /// The counters a permanent spell enters with by the way it was cast:
    /// a finality counter from the permission it was cast from a
    /// graveyard by (`GameState::grave_cast_spells`, CR 122.1h). Free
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
        r.finality.then_some((CounterKind::Finality, 1))
    }

    /// CR 702.190b: a permanent spell whose sneak cost was paid enters
    /// tapped and attacking what the returned creature was attacking.
    #[cold]
    #[inline(never)]
    fn enter_sneaking(&mut self, spell: ObjId, controller: PlayerId) {
        let at = self
            .ninjutsu
            .iter()
            .position(|(s, _)| *s == spell)
            .map(|i| self.ninjutsu.remove(i).1);
        let new = self.put_onto_battlefield_with(
            spell,
            controller,
            super::replace::Enter {
                tapped: true,
                counters: None,
                haste: false,
                prepared: false,
                ..Default::default()
            },
        );
        if self
            .objects
            .get(new)
            .is_some_and(|o| o.zone == Zone::Battlefield)
        {
            let defender = at.unwrap_or_else(|| {
                Target::Player(
                    self.players_in_game()
                        .find(|q| *q != controller)
                        .unwrap_or(controller),
                )
            });
            self.enter_attacking(new, defender);
        }
    }

    /// CR 702.96a: an overloaded spell's effects, once for each object
    /// or player its target spec describes (no targeting, so hexproof and
    /// protection don't matter, CR 702.96b), as though that were the
    /// target: players in turn order, then permanents in timestamp order.
    #[cold]
    #[inline(never)]
    fn apply_overloaded(&mut self, ctx: &mut EffectCtx, spec: TargetSpec, effects: &[Effect]) {
        let spec = self.pool.base_spec(spec);
        let mut each: Vec<Target> = self
            .players_in_game()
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
        // "up to three of the copies": how many more may be cast; "with
        // total mana value 6 or less": how much mana value is left.
        let (mut left, mut mv_left) = match among {
            CopyAmong::Each | CopyAmong::Must => (u32::MAX, u32::MAX),
            CopyAmong::UpTo(n) => (u32::from(n), u32::MAX),
            CopyAmong::TotalMv(n) => (u32::MAX, u32::from(n)),
        };
        for t in self.recipients(ctx, what) {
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
                if left == 0 || mv > mv_left {
                    break;
                }
                let copy = self.new_object(def, p, Zone::Exile);
                self.objects[copy].cast = self.objects[copy].cast.copied();
                self.player_mut(p).exile.push(copy);
                let cast = if among == CopyAmong::Must {
                    // "Cast the copies if able": no choice to decline.
                    let able = self.exile_castable_as(p, copy, alt, def);
                    if able {
                        self.exile_casts
                            .get_or_insert_with(Box::default)
                            .pending
                            .push((p, copy, alt));
                    }
                    able
                } else {
                    self.offer_exile_cast_shown(copy, alt, p, shown)
                };
                if cast {
                    any = true;
                    left -= 1;
                    mv_left = mv_left.saturating_sub(mv);
                } else {
                    self.remove_from_game(copy);
                }
            }
        }
        ctx.did = any;
    }

    /// CR 707.10: a copy of the source spell on the stack (as it last
    /// existed there if it has left), controlled by the ability's
    /// controller, its controller may choose new targets (CR 707.10c).
    #[cold]
    #[inline(never)]
    fn copy_spell(&mut self, ctx: &EffectCtx) {
        // "Casualty X. The copy isn't legendary and has starting loyalty
        // X." (Ob Nixilis, the Adversary): the card's exceptions.
        let except = self
            .objects
            .get(ctx.source)
            .or_else(|| self.lki.get(&ctx.source).map(|l| &l.object))
            .map(|o| o.def)
            .filter(|d| self.pool.get(*d).casualty == crate::card::CASUALTY_X);
        self.copy_spell_object(ctx.source, ctx.controller, true, except);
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
    ) {
        let spells: SmallVec<[ObjId; 2]> = match what {
            Recipient::Source => smallvec::smallvec![ctx.source],
            Recipient::TriggeringObject => ctx.trigger_obj.into_iter().collect(),
            other => self
                .recipients(ctx, other)
                .into_iter()
                .filter_map(|t| match t {
                    Target::Object(id) => Some(id),
                    Target::Player(_) => None,
                })
                .collect(),
        };
        let x = except.then(|| self.resolving_def(ctx));
        // "If you do, those spells gain wither." (Spinerock Tyrant): the
        // spells copied and their copies (`Recipient::ThoseSpells`).
        let mut those: Vec<ObjId> = spells.to_vec();
        for spell in spells {
            // "Copy it X times": the copied spell's X.
            let n = if times == crate::card::Num::X {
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
                those.push(copy);
            }
        }
        if let Some(log) = &mut self.this_way {
            log.group = those;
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
        let Some(o) = self
            .objects
            .get(spell)
            .filter(|o| o.zone == Zone::Stack)
            .or_else(|| self.lki.get(&spell).map(|l| &l.object))
        else {
            return;
        };
        let specs: Vec<TargetSpec> = crate::state::targets_in(&self.pool, o).to_vec();
        let Some(i) = o.targets.iter().position(|t| !t.is_none()) else {
            return;
        };
        let current = o.targets[i];
        // CR 707.10d: each of a copy's targets is the one creature, which
        // must be legal for each instance of the word "target", one that
        // was declined ("up to one") too; seen from the original spell's
        // controller (Ink-Treader Nephilim's ruling).
        let caster = o.controller;
        let mut legal: Option<Vec<Target>> = None;
        for n in 0..o.targets.len() {
            let Some(spec) = crate::card::spec_for(&specs, n) else {
                return;
            };
            let here = self.legal_targets(caster, spec, Some(spell));
            match &mut legal {
                Some(l) => l.retain(|t| here.contains(t)),
                None => legal = Some(here.into_iter().collect()),
            }
        }
        let legal = legal.unwrap_or_default();
        let mut each: SmallVec<[ObjId; 4]> = self
            .recipients(ctx, among)
            .into_iter()
            .filter(|t| *t != current && legal.contains(t))
            .filter_map(|t| match t {
                Target::Object(id) => Some(id),
                Target::Player(_) => None,
            })
            .collect();
        // Beamsplitter Mage: one of them, the controller's choice.
        if one && each.len() > 1 {
            let options: Vec<Choice> = each
                .iter()
                .map(|id| Choice::Target(Target::Object(*id)))
                .collect();
            let k = self.choose_mid(
                ctx.controller,
                DecisionKind::CopyTarget { spell, index: i },
                options,
            );
            let chosen = each.get(k).copied();
            each = chosen.into_iter().collect();
        }
        while !each.is_empty() {
            // The copier puts the copies on the stack in the order they
            // choose (CR 707.10, 405.3): the next copy's target asked
            // while two or more remain, battlefield order the default.
            let k = if each.len() > 1 {
                let options: Vec<Choice> = each
                    .iter()
                    .map(|id| Choice::Target(Target::Object(*id)))
                    .collect();
                self.choose_mid(ctx.controller, DecisionKind::ChooseCard, options)
            } else {
                0
            };
            let id = each.remove(k);
            // "This spell can't be copied." (CR 101.2).
            if self
                .copy_spell_object_with(spell, ctx.controller, false, None, Some(id))
                .is_none()
            {
                ctx.did = false;
                break;
            }
        }
    }

    /// CR 707.10, 707.10b: a copy of the ability object `orig` on the
    /// stack, with its source, mode, X, and targets, controlled by
    /// `controller` (who may choose new targets with `new_targets`). A
    /// copy of an activated ability isn't activated.
    #[cold]
    #[inline(never)]
    fn copy_ability_object(&mut self, of: ObjId, controller: PlayerId, new_targets: bool) -> ObjId {
        let orig = self.objects[of].clone();
        self.copy_ability_from(orig, of, controller, new_targets)
    }

    /// `copy_ability_object` of `orig`, the ability `of` as it is or as it
    /// last existed on the stack.
    fn copy_ability_from(
        &mut self,
        orig: crate::state::GameObject,
        of: ObjId,
        controller: PlayerId,
        new_targets: bool,
    ) -> ObjId {
        let timestamp = self.tick();
        let copy = self.objects.insert(crate::state::GameObject {
            controller,
            owner: controller,
            timestamp,
            ..orig
        });
        self.stack.push(copy);
        if let Some(x) = self.x_chosen(of) {
            self.x_values.push((copy, x));
        }
        if let Some(&(_, other)) = self.trigger_others.iter().find(|(s, _)| *s == of) {
            self.trigger_others.push((copy, other));
        }
        self.cbump();
        if new_targets {
            let source = orig.ability.map_or(copy, |sa| sa.source);
            self.choose_copy_targets(copy, controller, source);
        }
        self.emit_targeted_objects(copy);
        copy
    }

    /// CR 115.7a: `chooser` changes the single target of `obj` on the
    /// stack to another target legal for it (judged for its controller and
    /// source); with none, the target is unchanged. It becomes the target
    /// anew (CR 115.7, "becomes the target" triggers).
    #[cold]
    #[inline(never)]
    fn change_target(&mut self, obj: ObjId, chooser: PlayerId) {
        let Some(o) = self.objects.get(obj).filter(|o| o.zone == Zone::Stack) else {
            return;
        };
        let (controller, kind) = (o.controller, o.kind);
        let source = match (kind, o.ability) {
            (ObjKind::Ability, Some(sa)) => sa.source,
            _ => obj,
        };
        let specs: Vec<TargetSpec> = crate::state::targets_in(&self.pool, o).to_vec();
        let Some(i) = o.targets.iter().position(|t| !t.is_none()) else {
            return;
        };
        let Some(spec) = crate::card::spec_for(&specs, i) else {
            return;
        };
        let current = o.targets[i];
        let options: Vec<Choice> = self
            .legal_targets(controller, spec, Some(source))
            .into_iter()
            .filter(|t| *t != current && *t != Target::Object(obj))
            .map(Choice::Target)
            .collect();
        if options.is_empty() {
            return;
        }
        let k = if options.len() == 1 {
            0
        } else {
            self.choose_mid(
                chooser,
                DecisionKind::CopyTarget {
                    spell: obj,
                    index: i,
                },
                options.clone(),
            )
        };
        if let Some(Choice::Target(t)) = options.get(k) {
            self.objects[obj].targets[i] = *t;
            self.cbump();
            self.emit_targeted_objects(obj);
        }
    }

    /// "Change a target of target spell or ability to this creature."
    /// (Spellskite, CR 115.7b): one of `obj`'s targets for which `new` is
    /// a legal target (judged for its controller and source) becomes
    /// `new`; `chooser` picks which when several could. A target already
    /// `new` is left alone (the ruling: nothing changes), and with no such
    /// target nothing does.
    #[cold]
    #[inline(never)]
    fn change_target_to(&mut self, obj: ObjId, chooser: PlayerId, new: Target) {
        let Some(o) = self.objects.get(obj).filter(|o| o.zone == Zone::Stack) else {
            return;
        };
        if new == Target::Object(obj) || o.targets.contains(&new) {
            return;
        }
        if let Target::Object(id) = new
            && self
                .objects
                .get(id)
                .is_none_or(|n| n.zone != Zone::Battlefield)
        {
            return;
        }
        let (controller, kind) = (o.controller, o.kind);
        let source = match (kind, o.ability) {
            (ObjKind::Ability, Some(sa)) => sa.source,
            _ => obj,
        };
        let specs: Vec<TargetSpec> = crate::state::targets_in(&self.pool, o).to_vec();
        let slots: Vec<usize> = (0..o.targets.len())
            .filter(|i| !o.targets[*i].is_none())
            .filter(|i| {
                crate::card::spec_for(&specs, *i).is_some_and(|spec| {
                    self.legal_targets(controller, spec, Some(source))
                        .contains(&new)
                })
            })
            .collect();
        let i = match slots.as_slice() {
            [] => return,
            [i] => *i,
            _ => {
                let options: Vec<Choice> = slots
                    .iter()
                    .map(|i| Choice::Target(self.objects[obj].targets[*i]))
                    .collect();
                let k = self.choose_mid(
                    chooser,
                    DecisionKind::CopyTarget {
                        spell: obj,
                        index: slots[0],
                    },
                    options,
                );
                slots.get(k).copied().unwrap_or(slots[0])
            }
        };
        self.objects[obj].targets[i] = new;
        self.cbump();
        self.emit_targeted_objects(obj);
    }

    /// CR 707.10c: the copy's controller may change each of its targets to
    /// another one legal for its spec (judged from `source`), or keep it.
    /// CR 115.7d: `chooser` may choose new targets for `obj` on the stack:
    /// each target may stay or become another legal for it (judged for its
    /// controller and source; not `obj` itself, nor a target it already
    /// has). New targets become targeted anew (CR 115.7).
    #[cold]
    #[inline(never)]
    /// With `all` (CR 115.7a, "change the targets"), unless every target is
    /// changed to another legal one, none is.
    #[allow(clippy::too_many_lines)] // one pass over the targets, kept whole
    fn choose_new_targets(&mut self, obj: ObjId, chooser: PlayerId, all: bool) {
        let Some(o) = self.objects.get(obj).filter(|o| o.zone == Zone::Stack) else {
            return;
        };
        let (controller, kind) = (o.controller, o.kind);
        let source = match (kind, o.ability) {
            (ObjKind::Ability, Some(sa)) => sa.source,
            _ => obj,
        };
        let specs: Vec<TargetSpec> = crate::state::targets_in(&self.pool, o).to_vec();
        let before = all.then(|| self.objects[obj].targets.clone());
        let mut changed = false;
        let mut kept = false;
        for i in 0..self.objects[obj].targets.len() {
            let Some(spec) = crate::card::spec_for(&specs, i) else {
                break;
            };
            let current = self.objects[obj].targets[i];
            if current.is_none() {
                continue;
            }
            // CR 115.7d: a new target must be legal and must not make an
            // unchanged target illegal ("two target creatures controlled by
            // different players"); with one target there is nothing else
            // to judge.
            let several = self.objects[obj].targets.len() > 1;
            let before_legal = several.then(|| {
                self.targets_legal(
                    controller,
                    &specs,
                    &self.objects[obj].targets,
                    Some(source),
                    None,
                    None,
                    0,
                )
            });
            let mut options = vec![Choice::Target(current)];
            options.extend(
                self.legal_targets(controller, spec, Some(source))
                    .into_iter()
                    .filter(|t| {
                        *t != current
                            && *t != Target::Object(obj)
                            && !self.objects[obj].targets.contains(t)
                    })
                    .filter(|t| {
                        let Some(before) = &before_legal else {
                            return true;
                        };
                        let mut trial = self.objects[obj].targets.clone();
                        trial[i] = *t;
                        let after = self.targets_legal(
                            controller,
                            &specs,
                            &trial,
                            Some(source),
                            None,
                            None,
                            0,
                        );
                        after.get(i).copied().unwrap_or(true)
                            && before
                                .iter()
                                .zip(&after)
                                .enumerate()
                                .all(|(j, (b, a))| j == i || !*b || *a)
                    })
                    .map(Choice::Target),
            );
            if options.len() < 2 {
                kept = true;
                if all {
                    break;
                }
                continue;
            }
            let k = self.choose_mid(
                chooser,
                DecisionKind::CopyTarget {
                    spell: obj,
                    index: i,
                },
                options.clone(),
            );
            if let Some(Choice::Target(t)) = options.get(k)
                && *t != current
            {
                self.objects[obj].targets[i] = *t;
                changed = true;
            } else {
                kept = true;
                if all {
                    break;
                }
            }
        }
        // CR 115.7a: unless every target was changed, none is.
        if let Some(before) = before
            && kept
        {
            self.objects[obj].targets = before;
            changed = false;
        }
        if changed {
            self.cbump();
            self.emit_targeted_objects(obj);
        }
    }

    fn choose_copy_targets(&mut self, copy: ObjId, controller: PlayerId, source: ObjId) {
        let specs: Vec<TargetSpec> =
            crate::state::targets_in(&self.pool, &self.objects[copy]).to_vec();
        for i in 0..self.objects[copy].targets.len() {
            let Some(spec) = crate::card::spec_for(&specs, i) else {
                break;
            };
            let current = self.objects[copy].targets[i];
            // A declined target stays declined (CR 707.10c changes targets,
            // not their number).
            if current.is_none() {
                continue;
            }
            let mut options = vec![Choice::Target(current)];
            options.extend(
                self.legal_targets(controller, spec, Some(source))
                    .into_iter()
                    .filter(|t| *t != current && !self.objects[copy].targets.contains(t))
                    .map(Choice::Target),
            );
            if options.len() < 2 {
                continue;
            }
            let k = self.choose_mid(
                controller,
                DecisionKind::CopyTarget {
                    spell: copy,
                    index: i,
                },
                options.clone(),
            );
            if let Some(Choice::Target(t)) = options.get(k) {
                self.objects[copy].targets[i] = *t;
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
    fn copy_spell_object_with(
        &mut self,
        of: ObjId,
        controller: PlayerId,
        new_targets: bool,
        except: Option<crate::card::CardRef>,
        retarget: Option<ObjId>,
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
                return Some(self.copy_ability_object(of, controller, new_targets));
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
                    return Some(self.copy_ability_from(orig, of, controller, new_targets));
                }
                _ => return None,
            },
        };
        // "This spell can't be copied." (CR 101.2).
        if self.pool.get(orig.def).uncopyable {
            return None;
        }
        let copy = self.new_object(orig.def, controller, Zone::Stack);
        self.stack.push(copy);
        {
            let o = &mut self.objects[copy];
            o.card = orig.card;
            o.except = except.or(orig.except);
            o.controller = controller;
            o.cast = orig.cast.copied();
            // CR 707.10: the copy keeps the choices made as the spell was
            // cast, an alternative cost among them (overload; blitz and
            // prowl, cast for the card's alternative cost; dash).
            o.alt = if matches!(
                orig.alt,
                AltCast::Overload | AltCast::AltCost | AltCast::Dash
            ) {
                orig.alt
            } else {
                AltCast::None
            };
            o.targets.clone_from(&orig.targets);
            if let Some(id) = retarget {
                for t in &mut o.targets {
                    if !t.is_none() {
                        *t = Target::Object(id);
                    }
                }
            }
        }
        if let Some(x) = self.x_chosen(of) {
            self.x_values.push((copy, x));
        }
        if let Some(d) = self.divisions.iter().find(|(s, _)| *s == of) {
            let d = d.1.clone();
            self.divisions.push((copy, d));
        }
        // CR 707.10: what the original's costs sacrificed or moved ("the
        // sacrificed permanent", Fatal Grudge; Fling's "the sacrificed
        // creature's power") is the copy's too.
        if !self.paid_costs.is_empty()
            && let Some((_, moved)) = self.paid_costs.iter().find(|(o, _)| *o == of)
        {
            let moved = moved.clone();
            self.paid_costs.push((copy, moved));
        }
        // CR 702.47c: text spliced onto the spell is copied with it.
        if let Some(sp) = self.splices.iter().find(|s| s.spell == of) {
            let sp = crate::state::Spliced {
                spell: copy,
                ..sp.clone()
            };
            self.splices.push(sp);
        }
        self.cbump();
        if new_targets {
            self.choose_copy_targets(copy, controller, copy);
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
                    let mut cands = self.sacrifice_candidates(caster, f, spell);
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
    /// spell, each card with its own slice of the spell's targets (from
    /// `start`, after the spell's own).
    fn apply_spliced(&mut self, ctx: &EffectCtx, sp: &crate::state::Spliced, mut start: usize) {
        let pool = std::sync::Arc::clone(&self.pool);
        for (_, d) in &sp.cards {
            let def = pool.get(*d);
            let n = def.cast_targets().len();
            let end = (start + n).min(ctx.targets.len());
            let from = start.min(end);
            let mut part = EffectCtx {
                source: ctx.source,
                controller: ctx.controller,
                targets: ctx.targets[from..end].to_vec(),
                division: Vec::new(),
                legal: ctx.legal.get(from..end).unwrap_or(&[]).to_vec(),
                trigger_obj: None,
                trigger_player: None,
                trigger_other: None,
                trigger_amount: 0,
                created: None,
                revealed: Vec::new(),
                x: 0,
                did: true,
                chosen: Chosen::None,
                couldnt: 0,
                created_tokens: SmallVec::new(),
                // A spliced card's counts are its own.
                counts: Some(*d),
                echo_free: false,
                source_left: false,
            };
            start += n;
            let effects = def.spell_ability().map_or(&[][..], |(_, e)| e);
            self.apply_effects(&mut part, effects, &[]);
        }
    }

    /// Whether a delayed triggered ability about several objects is one
    /// ability about them all: it triggers at the beginning of a step, and
    /// all it does is move them.
    fn about_a_group(&self, ability: AbilityId) -> bool {
        use crate::card::TriggerSpec;
        let AbilityDef::Triggered(t) = self.pool.ability(ability) else {
            return false;
        };
        let step = match &t.trigger {
            TriggerSpec::BeginningOfStep { .. } => true,
            TriggerSpec::OnNextTurn(inner) | TriggerSpec::Next(inner) => {
                matches!(**inner, TriggerSpec::BeginningOfStep { .. })
            }
            _ => false,
        };
        step && t.condition.is_none()
            && !t.effects.is_empty()
            && t.effects.iter().all(|e| match e {
                Effect::Exile { what }
                | Effect::Sacrifice { what }
                | Effect::ReturnToHand { what }
                | Effect::ReturnToBattlefield {
                    what,
                    attached: None,
                    ..
                } => matches!(what, Recipient::TriggeringObject | Recipient::SameObject),
                _ => false,
            })
    }

    /// CR 702.88a: a rebound spell cast from hand is exiled as it resolves;
    /// at its owner's next upkeep it may be cast free.
    fn rebound(&mut self, spell: ObjId) {
        let controller = self.objects[spell].controller;
        let new = self.move_object(spell, Zone::Exile, true);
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
        self.choose_copy_targets(copy, e.controller, copy);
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
        let new = self.move_object(spell, Zone::Exile, true);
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
            self.move_object(spell, Zone::Library, true);
            self.shuffle_library(owner);
            return;
        }
        let controller = o.controller;
        let new = self.move_object(spell, Zone::Exile, true);
        if controller != owner {
            // CR 715.3d: the spell's controller exiles it and is the
            // player who may play it, though not as an Adventure, for as
            // long as it stays exiled; its owner may not.
            if self.objects[new].zone == Zone::Exile {
                let e = self.exile_casts.get_or_insert_with(Box::default);
                e.playable.push(crate::state::PlayableExile {
                    one_of: false,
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
    pub(super) fn chosen_color_of(&self, source: ObjId) -> Option<Color> {
        self.objects.get(source).and_then(|o| o.chosen.color())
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
                let heads = self.first_flips_won(p) || self.flip_one_coin(p);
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
            ChoiceKind::OtherCreatureYouControl | ChoiceKind::CreatureYouControlAttach => {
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
            ChoiceKind::Colors => (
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
            // "choose a card name": the names of the cards in the game, in
            // name order (`choose "Lightning Bolt"` in a scenario).
            ChoiceKind::CardName { .. } | ChoiceKind::CardNameOf(_) => {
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
                let allowed = |d: &crate::card::CardDef| match kind {
                    ChoiceKind::CardName { nonland, .. } => !(nonland && d.is_land()),
                    ChoiceKind::CardNameOf(crate::card::NameKind::Creature) => d.is_creature(),
                    ChoiceKind::CardNameOf(crate::card::NameKind::Land) => d.is_land(),
                    ChoiceKind::CardNameOf(crate::card::NameKind::NotBasicLand) => {
                        !(d.is_land() && d.supertypes.contains(crate::card::Supertype::Basic))
                    }
                    ChoiceKind::CardNameOf(crate::card::NameKind::Artifact) => {
                        d.types.contains(crate::card::CardType::Artifact)
                    }
                    ChoiceKind::CardNameOf(crate::card::NameKind::NonartifactNonland) => {
                        !d.types.contains(crate::card::CardType::Artifact) && !d.is_land()
                    }
                    ChoiceKind::CardNameOf(crate::card::NameKind::NoncreatureNonland) => {
                        !d.is_creature() && !d.is_land()
                    }
                    ChoiceKind::CardNameOf(crate::card::NameKind::NonbasicLand) => {
                        d.is_land() && !d.supertypes.contains(crate::card::Supertype::Basic)
                    }
                    ChoiceKind::CardNameOf(crate::card::NameKind::OpponentsRevealedNonland) => {
                        !d.is_land()
                    }
                    _ => true,
                };
                let mut seen: Vec<(&str, ObjId, crate::card::CardRef)> = Vec::new();
                if revealed {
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
                                && allowed(d)
                                && !seen.iter().any(|(n, _, _)| *n == d.name)
                            {
                                seen.push((d.name.as_str(), id, f));
                            }
                        }
                    }
                    seen.sort_by(|a, b| a.0.cmp(b.0));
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
                                && !d.name.is_empty()
                                && !self.pool.is_face_down(f)
                                && allowed(d)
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
                    seen.extend(known.iter().map(|(_, n, r)| (*n, ObjId::default(), *r)));
                    let head = seen.len();
                    for (r, d) in self.pool.iter() {
                        if d.token
                            || d.emblem
                            || d.name.is_empty()
                            || self.pool.is_face_down(r)
                            || !allowed(d)
                        {
                            continue;
                        }
                        if names.insert(d.name.as_str()) {
                            seen.push((d.name.as_str(), ObjId::default(), r));
                        }
                    }
                    seen[head..].sort_by(|a, b| a.0.cmp(b.0));
                }
                (
                    DecisionKind::ChooseCard,
                    seen.into_iter()
                        .map(|(_, card, def)| Choice::Discard { card, def })
                        .collect(),
                )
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
        let k = if options.len() == 1 {
            0
        } else {
            // What the options stand for, where they don't say: a card
            // named is not discarded, and a named choice has its words.
            let labels: Vec<String> = match kind {
                ChoiceKind::CardName { .. } | ChoiceKind::CardNameOf(_) => options
                    .iter()
                    .map(|c| match c {
                        Choice::Discard { def, .. } => {
                            format!("name {}", self.pool.get(*def).name)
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
            self.choose_mid_labeled(p, decision, options.clone(), labels)
        };
        match options[k.min(options.len() - 1)] {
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

    /// CR 707.?: "you may have ~ enter as a copy of ...". The controller
    /// chooses among the matching permanents, or the matching cards in
    /// graveyards (Echoing Deeps), or nothing, as the permanent enters
    /// (CR 614.1c, 614.12); the copy effect is set on the object so that
    /// it enters with the copied values (and the copied card's "enters"
    /// effects). Whether it copied something.
    #[allow(clippy::too_many_lines)] // the choice, then what it carries
    pub(super) fn choose_copy_on_entering(&mut self, obj: ObjId, controller: PlayerId) -> bool {
        // The face it enters as: a back face cast transformed (Lazotep
        // Convert cast from a defeated Siege) has its own.
        let card = {
            let o = &self.objects[obj];
            if self.pool.get(o.card).enters_as_copy().is_none()
                && self.pool.get(o.card).faces.contains(&o.def)
            {
                o.def
            } else {
                o.card
            }
        };
        let Some((filter, way)) = self
            .pool
            .get(card)
            .enters_as_copy()
            .map(|(f, w)| (f.clone(), w))
        else {
            return false;
        };
        // A land that would enter as a basic land type has no rules text
        // to copy with (CR 305.7, 614.12): Vesuva under Blood Moon enters
        // untapped, as a Mountain.
        if self.pool.get(card).is_land()
            && self.type_static_sources > 0
            && crate::layers::entering_loses_rules_text(self, obj, controller)
        {
            return false;
        }
        // "Raid — If you attacked this turn, you may have ..." (Protean
        // Raider).
        if let Some(c) = way.cond
            && !self.condition_now(self.pool.condition(c), controller, obj)
        {
            return false;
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
                *id != obj && {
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
            return false;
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
        let Some(of) = candidates.get(k).copied() else {
            return false;
        };
        let (def, except, sized) = {
            let t = &self.objects[of];
            (t.def, t.except, t.sized)
        };
        let def = self.room_copy_def(def, self.objects[obj].def);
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
                self.copy_counters.push((obj, k, n));
            }
        }
        // The copying card's own exceptions (Phantasmal Image) replace
        // those of what it copies.
        // A prototyped permanent's are its prototype face's (CR 718.3b:
        // "its power and toughness are equal to this creature's power and
        // toughness", Hulking Metamorph).
        let own = self.objects[obj].def;
        let except = if own != card && self.pool.get(own).copy_except.is_some() {
            Some(own)
        } else if self.pool.get(card).copy_except.is_some() {
            Some(card)
        } else {
            except
        };
        // "... until end of turn" (Cursed Mirror): what it goes back to,
        // taken up once it is on the battlefield (`move_object_now`).
        if let Some(k) = way.counter_if_yours
            && self.objects[of].controller == controller
        {
            self.copy_counters.push((obj, k, 1));
        }
        if way.until_eot {
            let o = &self.objects[obj];
            self.copy_eot_pending.push((obj, o.def, o.except, o.sized));
        }
        let s = &mut self.objects[obj];
        s.def = def;
        s.except = except;
        s.sized = sized;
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
        true
    }

    /// `choose_copy_on_entering` for a permanent spell resolving (no
    /// permanent card with "enter tapped as a copy" is cast: those are
    /// lands, `put_onto_battlefield_with`).
    fn choose_copy_on_resolving(&mut self, spell: ObjId) {
        let controller = self.objects[spell].controller;
        self.choose_copy_on_entering(spell, controller);
    }

    /// The still-legal targets of a divided effect's group with what each
    /// was assigned (CR 601.2d).
    fn divided(ctx: &EffectCtx, to: Recipient) -> SmallVec<[(Target, u32); 4]> {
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
            .or_else(|| self.current_object(ctx.source));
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

    /// "When this creature dies, you may pay {X}. If you do, return another
    /// target Zombie creature card with mana value X from your graveyard to
    /// the battlefield." (Relentless Dead): X is chosen as the ability
    /// resolves, after its target; a target "with mana value X" that
    /// doesn't have the X paid is no longer legal (CR 608.2b).
    #[cold]
    #[inline(never)]
    fn recheck_x_targets(&self, ctx: &mut EffectCtx, x: u32) {
        let Some(def) = self
            .objects
            .get(ctx.source)
            .map(|o| o.def)
            .or_else(|| self.lki.get(&ctx.source).map(|l| l.object.def))
        else {
            return;
        };
        let pays_x = |a: &AbilityDef| {
            a.all_effects()
                .iter()
                .any(|e| matches!(e, Effect::Pay { mana, .. } if mana.has_x()))
        };
        let specs: Vec<TargetSpec> = self
            .pool
            .get(def)
            .abilities
            .iter()
            .find_map(|a| match a {
                AbilityDef::Triggered(t) if t.targets.len() == ctx.targets.len() && pays_x(a) => {
                    Some(t.targets.clone())
                }
                _ => None,
            })
            .unwrap_or_default();
        for (i, spec) in specs.iter().enumerate() {
            let f = match self.pool.base_spec(*spec) {
                TargetSpec::Filtered(f)
                | TargetSpec::GraveyardCard { filter: f, .. }
                | TargetSpec::ExileCard { filter: f, .. } => self.pool.filter(f),
                _ => continue,
            };
            if !f.status.mana_value_x {
                continue;
            }
            let Some((cmp, n)) = f.mana_value else {
                continue;
            };
            let fits = match ctx.targets.get(i) {
                Some(Target::Object(id)) => self
                    .objects
                    .get(*id)
                    .is_some_and(|o| cmp.holds(self.mana_value(o), x + u32::from(n))),
                _ => true,
            };
            if !fits && let Some(l) = ctx.legal.get_mut(i) {
                *l = false;
            }
        }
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
                    self.players_in_game()
                        .filter(|p| *p != ctx.controller)
                        .map(Target::Player),
                );
            }
            Recipient::Source => {
                // CR 400.7: once something else has moved the card out
                // of the graveyard or exile it is a new object, not this
                // one (Murderous Rider returned by Graceful Reprieve
                // before its own trigger resolves).
                if let Some(id) = self.current_object(ctx.source)
                    && !(ctx.source_left && id != ctx.source && !self.moved_this_way(id))
                    && (id == ctx.source
                        || self.moved_this_way(id)
                        || !self.left_graveyard_since(ctx.source))
                {
                    out.push(Target::Object(id));
                }
            }
            Recipient::TriggeringObject => {
                if let Some(id) = ctx.trigger_obj.and_then(|o| self.current_object(o)) {
                    out.push(Target::Object(id));
                }
                // "those cards": the others of its group.
                if let Some((first, rest)) = &self.resolving_group
                    && ctx.trigger_obj == Some(*first)
                {
                    out.extend(
                        rest.iter()
                            .filter_map(|o| self.current_object(*o))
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
            Recipient::PlayersSourceAttacked => {
                let src = ctx.source;
                out.extend(
                    self.players_in_game()
                        .filter(|p| self.player_attackers_this_turn.contains(&(src, *p)))
                        .map(Target::Player),
                );
            }
            // Hive Mind: everyone but the caster.
            Recipient::OthersThanTriggeringPlayer => {
                let t = ctx.trigger_player;
                out.extend(
                    self.players_in_game()
                        .filter(|p| Some(*p) != t)
                        .map(Target::Player),
                );
            }
            Recipient::TriggeringCard => {
                if let Some(id) = ctx
                    .trigger_obj
                    .and_then(|o| self.lki.get(&o)?.moved_to)
                    .filter(|id| self.objects.contains_key(*id))
                {
                    out.push(Target::Object(id));
                }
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
            Recipient::DefendingPlayer => {
                // CR 508.5: the player attacked, or the controller of the
                // planeswalker (the protector of the battle) attacked.
                let attacked = ctx
                    .trigger_obj
                    .and_then(|a| self.defending_player_of(a, ctx.controller))
                    .map(Target::Player);
                // If the attacker already left combat, the player it was
                // attacking is the only opponent in a two-player game.
                out.push(attacked.unwrap_or(Target::Player(self.opponent(ctx.controller))));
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
            Recipient::EachPlayer => out.extend(self.players_in_game().map(Target::Player)),
            Recipient::Declined => {
                if let Some(l) = &self.this_way {
                    out.extend(l.declined.iter().map(|p| Target::Player(*p)));
                }
            }
            Recipient::MostControl(f) => {
                let filter = self.pool.filter(f);
                let source = self.current_object(ctx.source);
                let counts: SmallVec<[(PlayerId, usize); 4]> = self
                    .players_in_game()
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
            Recipient::Accepted => {
                if let Some(l) = &self.this_way {
                    out.extend(
                        l.asked
                            .iter()
                            .filter(|p| !l.declined.contains(p))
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
                // is still the same object.
                if let Some((first, rest)) = &self.resolving_group
                    && ctx.trigger_obj == Some(*first)
                {
                    out.extend(
                        rest.iter()
                            .filter(|o| self.objects.contains_key(**o))
                            .map(|o| Target::Object(*o)),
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
            Recipient::Batch(f) => {
                // CR 603.2c: the objects entering together, from the first
                // (the triggering object) on, as many as joined the batch.
                let first = ctx.trigger_obj.and_then(|o| {
                    self.objects
                        .get(o)
                        .map(|o| o.timestamp)
                        .or_else(|| self.lki.get(&o).map(|l| l.object.timestamp))
                });
                if let Some(first) = first {
                    let mut all: SmallVec<[Target; 2]> = SmallVec::new();
                    self.group_into(ctx, f, &mut all);
                    let mut members: Vec<(crate::ids::Timestamp, ObjId)> = all
                        .into_iter()
                        .filter_map(|t| match t {
                            Target::Object(id) => Some((self.objects[id].timestamp, id)),
                            Target::Player(_) => None,
                        })
                        .filter(|(ts, _)| *ts >= first)
                        .collect();
                    members.sort_unstable();
                    let n = usize::try_from(ctx.trigger_amount.max(1)).unwrap_or(usize::MAX);
                    out.extend(
                        members
                            .into_iter()
                            .take(n)
                            .map(|(_, id)| Target::Object(id)),
                    );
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
                    self.linked_exiles
                        .iter()
                        .filter(|l| l.source == ctx.source)
                        .map(|l| Target::Object(l.card)),
                );
            }
            Recipient::ExiledCardOwner => {
                for l in &self.linked_exiles {
                    if l.source != ctx.source {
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
                    self.exiled_with(ctx.source)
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
                let source = self.current_object(ctx.source);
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
                            let mine = self.player(q).hand.len();
                            self.players_in_game()
                                .all(|p| p == q || self.player(p).hand.len() < mine)
                        }
                        crate::card::PlayerTest::LowestLife => {
                            let mine = self.player(q).life;
                            self.players_in_game().all(|p| self.player(p).life >= mine)
                        }
                        crate::card::PlayerTest::DidntDiscard(f) => {
                            let filter = self.pool.filter(f);
                            !self.this_way.as_ref().is_some_and(|l| {
                                l.moved.iter().any(|m| {
                                    m.owner == q
                                        && m.from == Zone::Hand
                                        && m.to == Zone::Graveyard
                                        && self.characteristics_or_lki(m.new).is_some_and(|c| {
                                            filter.matches(
                                                m.new,
                                                q,
                                                &c,
                                                source,
                                                Some(ctx.controller),
                                            )
                                        })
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
                let source = self.current_object(ctx.source);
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
            // "Enchanted creature and other creatures that share a creature
            // type with it" (CR 205.3m).
            Recipient::AttachedAndSharing(f) => {
                let host = self.recipients(ctx, Recipient::Attached);
                let Some(Target::Object(h)) = host.first().copied() else {
                    return out;
                };
                out.push(Target::Object(h));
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
        self.pool.get(self.objects[obj].def).abilities.iter().any(|a| {
            matches!(a, AbilityDef::Activated(ab)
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
                        self.is_legal_attachment(spec, *p)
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
            self.is_legal_attachment(spec, host)
        } else if c.has_subtype(crate::card::Subtype::EQUIPMENT) {
            // CR 702.151b: an Equipment with reconfigure attaches, and
            // stops being a creature while attached.
            (!c.is_creature() || self.pool.get(self.objects[obj].def).reconfigure)
                && (self.is_legal_attachment(TargetSpec::Creature, host)
                    || self.equips_planeswalker(obj, host))
                && self.can_be_equipped(host)
                && self.attach_only_ok(obj, host)
        } else if c.has_subtype(crate::card::Subtype::FORTIFICATION) {
            // CR 301.6: a Fortification attaches only to a land.
            !c.is_creature() && self.characteristics(host).is_some_and(|h| h.is_land())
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
            match self.attached_at.iter_mut().find(|(o, _)| *o == obj) {
                Some((_, at)) => *at = t,
                None => self.attached_at.push((obj, t)),
            }
        }
        self.cbump();
        if let Some(from) = old {
            self.emit(Event::Unattached { obj, from });
        }
        self.emit(Event::Attached { obj, to: host });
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
            AttachedTo::Source => self.current_object(ctx.source),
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
    fn attached_was(&self, ctx: &EffectCtx, a: crate::card::AttachedTo) -> Option<&[ObjId]> {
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
        let source = self.current_object(ctx.source);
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
                    Some(w) => w.contains(id),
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
                        && self.combat_with_ok(filter.combat_with, source, *id)
                        && self.block_anchor_ok(filter, ctx, *id)
                        && self.chosen_ok(filter, *id)
                        && (!filter.status.player_quals()
                            || self.player_quals_ok(&filter.status, *id, ctx.controller))
                })
                .map(Target::Object),
        );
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
            ThatPlayer::Triggering => ctx.trigger_player.map(Some),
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

    fn resolution_chosen(&self, ctx: &EffectCtx) -> Chosen {
        if ctx.chosen != Chosen::None {
            return ctx.chosen;
        }
        self.objects
            .get(ctx.source)
            .map(|o| o.chosen)
            .or_else(|| self.lki.get(&ctx.source).map(|l| l.object.chosen))
            .unwrap_or_default()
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
        if !f.chosen
            && f.same.is_none()
            && !f.status.mana_value_x
            && f.status.bound.is_none()
            && !f.enchanted_player
            && !f.status.except_your_tokens
            && !f.status.controller_combat_damaged
        {
            return std::borrow::Cow::Borrowed(f);
        }
        // "each nonland permanent ... whose controller was dealt combat
        // damage by this creature this turn" (Steel Hellkite): the players
        // the source dealt combat damage to this turn.
        if f.status.controller_combat_damaged {
            let mut g = f.clone();
            g.status.controller_combat_damaged = false;
            let source = self.current_object(ctx.source).unwrap_or(ctx.source);
            let hit: Vec<PlayerId> = self
                .players_in_game()
                .filter(|p| {
                    self.combat_damaged_players_this_turn
                        .contains(&(source, *p))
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
            let v = self.eval_num(b.n, ctx);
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
            // "named Food Fight" in an ability Food Fight grants names the
            // granting card, not the permanent that has the ability.
            if let (crate::card::SameOf::Source, Some(d)) = (same.of, ctx.counts)
                && matches!(
                    same.what,
                    crate::card::SameWhat::Name | crate::card::SameWhat::NotName
                )
            {
                return std::borrow::Cow::Owned(g.with_same(
                    Some(self.pool.def_name(d)),
                    crate::mana::ColorSet::default(),
                    None,
                    crate::card::TypeSet::default(),
                ));
            }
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
                crate::card::SameOf::Host => self.host_or_lki(ctx.source),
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
    /// player in turn order, from the controller, chooses (CR 101.4).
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
        let first = ctx.controller.index();
        let saved = ctx.controller;
        for k in 0..n {
            let p = PlayerId(u8::try_from((first + k) % n).unwrap_or(0));
            if self.player(p).lost.is_some() {
                continue;
            }
            let can = match unless {
                None => !self.player(p).hand.is_empty(),
                Some(f) => self.permanents_of(p).any(|id| {
                    self.characteristics(id)
                        .is_some_and(|c| f.matches_characteristics(&c))
                }),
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
            ctx.controller = p;
            let e = match (avoid, unless) {
                (true, None) => Effect::Discard {
                    count: crate::card::Num::N(1),
                    who: Recipient::You,
                },
                (true, Some(f)) => Effect::SacrificeChosen {
                    who: Recipient::You,
                    filter: f.clone(),
                    count: crate::card::Num::N(1),
                },
                (false, _) => Effect::LoseLife {
                    amount: crate::card::Num::N(life),
                    who: Recipient::You,
                },
            };
            self.apply_effect(ctx, &e);
            ctx.controller = saved;
        }
    }

    /// CR 608.2g: "you may cast <a card> without paying its mana cost" as
    /// the effect resolves: the card `what` names, or one from the
    /// controller's hand (or graveyard, or each opponent's graveyard,
    /// `more.from`) matching `filter` with mana value at most `max_mv`,
    /// cast as the resolution finishes. With `more.paid`, its costs are
    /// paid as usual (offered only if they can be), with `more`'s rider.
    #[allow(clippy::too_many_lines)] // one branch per way of naming the card
    fn cast_free(
        &mut self,
        ctx: &mut EffectCtx,
        what: Option<Recipient>,
        filter: Option<&crate::card::ObjFilter>,
        max_mv: Option<crate::card::Num>,
        exile: bool,
        more: crate::card::CastFreeMore,
    ) {
        use crate::card::CastFreeFrom;
        let p = ctx.controller;
        let alt = match (more.paid, exile) {
            (true, _) => AltCast::None,
            (false, true) => AltCast::FreeExile,
            (false, false) => AltCast::Free,
        };
        // "with total mana value 6 or less" (`total_mv`): what is left of
        // the total as each spell is chosen.
        let cap = std::cell::Cell::new(max_mv.map(|n| self.eval_num(n, ctx)));
        // "an instant or sorcery spell with mana value equal to the number
        // of charge counters on this artifact" (Brain in a Jar): the
        // count as the effect happens.
        let bound_filled;
        let same_filled;
        // "a spell that shares a card type with it" (Counterlash): the
        // target as it is or last existed (CR 608.2h).
        let filter = match filter {
            Some(f)
                if matches!(
                    f.same,
                    Some(crate::card::Same {
                        of: crate::card::SameOf::Target(_),
                        ..
                    })
                ) =>
            {
                let Some(crate::card::Same {
                    of: crate::card::SameOf::Target(n),
                    ..
                }) = f.same
                else {
                    unreachable!("checked")
                };
                let of = match ctx.targets.get(usize::from(n)) {
                    Some(Target::Object(id)) => Some(*id),
                    _ => None,
                };
                same_filled = self.with_same_of(f, of);
                Some(&same_filled)
            }
            f => f,
        };
        let filter = match filter {
            Some(f) if f.status.bound.is_some() => {
                let mut g = f.clone();
                let v = self.eval_num(g.status.bound.expect("a bound").n, ctx);
                GameState::fill_bound(&mut g, v);
                bound_filled = g;
                Some(&bound_filled)
            }
            f => f,
        };
        let source = ctx.source;
        // A paid cast's rider ("mana of any type can be spent", "exile it
        // instead"), registered for the cards it may cast before they are
        // judged, so the payment check sees it (`permission_rider`).
        let rider_for = |st: &Self, id: ObjId| -> crate::card::CastRider {
            let instant = st.objects.get(id).is_some_and(|o| {
                let t = st.card_types(o);
                t.contains(crate::card::CardType::Instant)
                    || t.contains(crate::card::CardType::Sorcery)
            });
            crate::card::CastRider {
                spend: more.spend,
                exile: exile && (!more.exile_instants || instant),
                bottom: more.bottom,
                ..crate::card::CastRider::default()
            }
        };
        let riding = more.paid;
        let fits = |st: &Self, id: ObjId| -> bool {
            let Some(o) = st.objects.get(id) else {
                return false;
            };
            if !matches!(o.zone, Zone::Hand | Zone::Graveyard | Zone::Exile)
                || more.owned && o.owner != p
            {
                return false;
            }
            let mv = st.mana_value(o);
            if cap
                .get()
                .is_some_and(|c| if more.exact_mv { mv != c } else { mv > c })
            {
                return false;
            }
            if let Some(f) = filter {
                let chars = st.card_characteristics(o);
                // The mana value isn't a characteristic `matches` sees.
                if !(mv_fits(f, mv)
                    && crate::card::generic_cost_fits(f, &st.pool.get(o.def).mana_cost)
                    && f.matches(id, p, &chars, Some(source), Some(p)))
                {
                    return false;
                }
                // "with dream counters on them"; "if it has the same name
                // as a spell that was cast this turn" (Twinning Glass).
                if (more.from == CastFreeFrom::Exile || f.status.same_name_cast_this_turn)
                    && !st.status_ok(f, id)
                {
                    return false;
                }
            }
            st.exile_castable(p, id, alt)
        };
        // The same for another face of the card: its Adventure, Omen or
        // split half is judged by what that spell would be (CR 715.3a,
        // 709.3a).
        let face_fits = |st: &Self, id: ObjId, face: crate::card::CardRef| -> bool {
            let Some(o) = st.objects.get(id) else {
                return false;
            };
            if face == o.def && st.pool.get(face).layout != Layout::Split {
                return fits(st, id);
            }
            if !matches!(o.zone, Zone::Hand | Zone::Graveyard | Zone::Exile)
                || more.owned && o.owner != p
            {
                return false;
            }
            let fd = st.pool.get(face);
            let mv = fd.mana_cost.mana_value();
            if cap
                .get()
                .is_some_and(|c| if more.exact_mv { mv != c } else { mv > c })
            {
                return false;
            }
            if let Some(f) = filter {
                if !(mv_fits(f, mv)
                    && crate::card::generic_cost_fits(f, &fd.mana_cost)
                    && f.matches(id, p, &st.printed(face), Some(source), Some(p)))
                {
                    return false;
                }
                // "with dream counters on them"; "if it has the same name
                // as a spell that was cast this turn" (Twinning Glass).
                if (more.from == CastFreeFrom::Exile || f.status.same_name_cast_this_turn)
                    && !st.status_ok(f, id)
                {
                    return false;
                }
            }
            st.exile_castable_as(p, id, alt, face)
        };
        let any_face = |st: &Self, id: ObjId| -> bool {
            st.objects.contains_key(id)
                && st
                    .effect_cast_faces(id)
                    .iter()
                    .any(|f| face_fits(st, id, *f))
        };
        // The cards it may cast: those `what` names, or the zone's.
        let named = what.is_some();
        let mut cards: Vec<ObjId> = match what {
            Some(r) => self
                .recipients(ctx, r)
                .into_iter()
                .filter_map(|t| match t {
                    Target::Object(id) => Some(id),
                    Target::Player(_) => None,
                })
                .collect(),
            None => match more.from {
                CastFreeFrom::Hand => self.player(p).hand.clone(),
                CastFreeFrom::Graveyard => self.player(p).graveyard.clone(),
                CastFreeFrom::HandOrGraveyard => {
                    let ps = self.player(p);
                    ps.graveyard.iter().chain(ps.hand.iter()).copied().collect()
                }
                CastFreeFrom::OpponentGraveyards => Vec::new(),
                // "from among those cards" of a revealed hand: that
                // player's hand as it is now.
                CastFreeFrom::ThatPlayersHand => {
                    let q = ctx
                        .targets
                        .iter()
                        .find_map(|t| match t {
                            Target::Player(q) => Some(*q),
                            Target::Object(_) => None,
                        })
                        .or(ctx.trigger_player);
                    q.map_or_else(Vec::new, |q| self.player(q).hand.clone())
                }
                // "from among cards you own in exile with dream counters
                // on them": every exile, held to the filter.
                CastFreeFrom::Exile => self
                    .players_in_game()
                    .flat_map(|q| self.player(q).exile.iter().copied())
                    .collect(),
            },
        };
        // "a spell from each opponent's graveyard": one from each, chosen
        // in turn.
        let groups: Vec<Vec<ObjId>> =
            if what.is_none() && more.from == CastFreeFrom::OpponentGraveyards {
                self.players_in_game()
                    .filter(|o| *o != p)
                    .map(|o| self.player(o).graveyard.clone())
                    .collect()
            } else {
                vec![std::mem::take(&mut cards)]
            };
        if riding {
            let riders: Vec<(PlayerId, ObjId, crate::card::CastRider)> = groups
                .iter()
                .flatten()
                .map(|id| (p, *id, rider_for(self, *id)))
                .collect();
            let e = self.exile_casts.get_or_insert_with(Box::default);
            e.riders = true;
            e.effect_riders.extend(riders);
        }
        let mut chosen: Vec<ObjId> = Vec::new();
        for group in groups {
            // The cast begins once this resolution is over, when the
            // resolving spell or ability has left the stack: it is no
            // target for the card ("counter target activated or triggered
            // ability", Defabricate off Bilbo, Thief in the Night).
            let resolving = self.stack.last().copied().filter(|t| {
                *t == source || self.objects[*t].ability.is_some_and(|a| a.source == source)
            });
            if resolving.is_some() {
                self.stack.pop();
            }
            let castable: Vec<ObjId> = group.into_iter().filter(|id| any_face(self, *id)).collect();
            if let Some(t) = resolving {
                self.stack.push(t);
            }
            if castable.is_empty() {
                continue;
            }
            // "up to two ... spells with total mana value 6 or less"
            // (Invoke Calamity): one after another, each within what is
            // left of the total.
            if !named && more.up_to > 1 {
                let mut left = castable;
                for _ in 0..more.up_to {
                    left.retain(|id| !chosen.contains(id) && any_face(self, *id));
                    if left.is_empty() {
                        break;
                    }
                    let mut options: Vec<Choice> = left
                        .iter()
                        .map(|id| match self.objects[*id].zone {
                            Zone::Hand => Choice::Discard {
                                card: *id,
                                def: self.objects[*id].def,
                            },
                            _ => Choice::Target(Target::Object(*id)),
                        })
                        .collect();
                    options.push(Choice::Done);
                    let k = self.choose_mid(p, DecisionKind::ChooseCard, options);
                    let Some(&card) = left.get(k) else {
                        break;
                    };
                    chosen.push(card);
                    let mut faces = self.effect_cast_faces(card);
                    faces.retain(|f| face_fits(self, card, *f));
                    let face = self.choose_cast_face(p, card, &faces);
                    // The spell's mana value: the face cast (a split
                    // card's half, an MDFC's back; CR 709.3a, 712.8).
                    if more.total_mv
                        && let Some(c) = cap.get()
                    {
                        let o = &self.objects[card];
                        let mv = if face == o.def && self.pool.get(face).layout != Layout::Split {
                            self.mana_value(o)
                        } else {
                            self.pool.get(face).mana_cost.mana_value()
                        };
                        cap.set(Some(c.saturating_sub(mv)));
                    }
                }
                // The first chosen is cast first: the last pending is.
                let e = self.exile_casts.get_or_insert_with(Box::default);
                for card in chosen.iter().rev() {
                    e.pending.push((p, *card, alt));
                }
                continue;
            }
            // A target: "you may cast it" (each target in turn).
            if named && !matches!(what, Some(Recipient::ExiledWith(_))) {
                for id in castable {
                    if self.offer_exile_cast_where(id, alt, p, &|st, f| face_fits(st, id, f)) {
                        chosen.push(id);
                    }
                }
                continue;
            }
            // "a card exiled with this", "a spell from your hand": one of
            // them, chosen, or none. A card the resolution moved (milled by
            // Jetsam) is shown as the object it was before.
            let shown = |st: &Self, id: ObjId| -> ObjId {
                st.this_way
                    .as_ref()
                    .and_then(|log| log.moved.iter().find(|m| m.new == id).map(|m| m.old))
                    .unwrap_or(id)
            };
            let mut options: Vec<Choice> = castable
                .iter()
                .map(|id| match self.objects[*id].zone {
                    Zone::Hand => Choice::Discard {
                        card: *id,
                        def: self.objects[*id].def,
                    },
                    _ => Choice::Target(Target::Object(shown(self, *id))),
                })
                .collect();
            options.push(Choice::Done);
            let k = self.choose_mid(p, DecisionKind::ChooseCard, options);
            if more.copy
                && let Some(&card) = castable.get(k)
            {
                // CR 707.12: the copy is made in exile, then may be cast.
                let def = self.objects[card].def;
                let copy = self.new_object(def, p, Zone::Exile);
                self.objects[copy].cast = self.objects[copy].cast.copied();
                self.player_mut(p).exile.push(copy);
                if self.offer_exile_cast_shown(copy, alt, p, card) {
                    chosen.push(copy);
                } else {
                    self.remove_from_game(copy);
                }
            } else if let Some(&card) = castable.get(k) {
                chosen.push(card);
                let mut faces = self.effect_cast_faces(card);
                faces.retain(|f| face_fits(self, card, *f));
                self.choose_cast_face(p, card, &faces);
                self.exile_casts
                    .get_or_insert_with(Box::default)
                    .pending
                    .push((p, card, alt));
            }
        }
        // "If you don't, ..." (Kellan, the Kid) sees whether one will be
        // cast.
        ctx.did = !chosen.is_empty();
        if riding && let Some(e) = self.exile_casts.as_mut() {
            // Only the cards that will be cast keep theirs.
            let pending = &e.pending;
            e.effect_riders
                .retain(|r| pending.iter().any(|q| q.0 == r.0 && q.1 == r.1));
        }
    }

    /// `Effect::CastAmong` (CR 608.2g): the cards it may cast are offered
    /// now, and those chosen are cast as the resolution finishes, in the
    /// order chosen. A card the resolution moved is shown in a decision
    /// as the object it was before (it existed before the resolution
    /// began).
    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)] // the effect's fields
    fn cast_among(
        &mut self,
        ctx: &mut EffectCtx,
        exiled: Option<bool>,
        count: Option<u8>,
        filter: Option<&crate::card::ObjFilter>,
        mv: Option<crate::card::Num>,
        below: bool,
        cost: crate::card::AmongCost,
    ) {
        use crate::card::AmongCost;
        // `None`: the controller's graveyard cards (Chandra Ablaze), as
        // the exiled ones otherwise.
        let graveyard = exiled.is_none();
        let exiled = exiled.unwrap_or(true);
        // "Do this only once each turn." (Planetarium of Wan Shi Tong): a
        // "you may cast" like any first "you may" (`TurnLimit::Do`).
        let once = self.doing_once.take();
        if let Some(key) = once
            && self.limited_this_turn.contains(&key)
        {
            ctx.did = false;
            return;
        }
        let p = ctx.controller;
        let alt = match cost {
            AmongCost::Free | AmongCost::PlayFree => AltCast::Free,
            AmongCost::Paid => AltCast::None,
            AmongCost::Discard => AltCast::DiscardCost,
            AmongCost::Energy => AltCast::PayEnergy,
        };
        // "You may play that card without paying its mana cost": a land is
        // played (CR 305.1: on the controller's turn, with a land play
        // left), from wherever it is.
        if cost == AmongCost::PlayFree
            && !exiled
            && let Some(card) = ctx.created.filter(|id| {
                self.objects.get(*id).is_some_and(|o| {
                    matches!(o.zone, Zone::Library | Zone::Exile | Zone::Graveyard)
                        && self.pool.get(o.def).is_land()
                })
            })
        {
            ctx.did = false;
            if self.active_player == p && self.may_play_another_land(p) {
                let k = self.choose_mid(
                    p,
                    DecisionKind::CastFromExile { card },
                    vec![Choice::Accept, Choice::Decline],
                );
                if k == 0 {
                    let from = self.objects[card].zone;
                    let new = self.put_onto_battlefield(card, p);
                    self.land_played(p, new, from);
                    ctx.did = true;
                }
            }
            return;
        }
        let cap = mv.map(|n| self.eval_num(n, ctx));
        let source = ctx.source;
        // "the exiled cards"; also the milled ones ("target opponent mills
        // five cards. You may cast an instant or sorcery spell from among
        // them", Jace's Mindseeker), still in the graveyard.
        let moved: Vec<(ObjId, ObjId, bool)> =
            self.this_way.as_ref().map_or_else(Vec::new, |log| {
                log.moved
                    .iter()
                    .filter(|m| {
                        !exiled
                            || m.is(crate::card::ThisWay::Exiled)
                            || m.is(crate::card::ThisWay::Milled)
                    })
                    .map(|m| (m.new, m.old, m.is(crate::card::ThisWay::Milled)))
                    .collect()
            });
        let shown = |id: ObjId| moved.iter().find(|(n, ..)| *n == id).map_or(id, |m| m.1);
        let cards: Vec<(ObjId, ObjId)> = if graveyard {
            self.player(p)
                .graveyard
                .iter()
                .map(|id| (*id, *id))
                .collect()
        } else if exiled {
            moved
                .iter()
                .copied()
                .filter(|(id, _, milled)| {
                    self.objects.get(*id).is_some_and(|o| {
                        o.zone
                            == if *milled {
                                Zone::Graveyard
                            } else {
                                Zone::Exile
                            }
                    })
                })
                .map(|(id, old, _)| (id, old))
                .collect()
        } else {
            ctx.created
                .filter(|id| self.objects.contains_key(*id))
                .map(|id| (id, shown(id)))
                .into_iter()
                .collect()
        };
        let fits = |st: &Self, id: ObjId| -> bool {
            let o = &st.objects[id];
            if !matches!(
                o.zone,
                Zone::Exile | Zone::Library | Zone::Hand | Zone::Graveyard
            ) {
                return false;
            }
            let mv = st.mana_value(o);
            if cap.is_some_and(|c| if below { mv >= c } else { mv > c }) {
                return false;
            }
            if let Some(f) = filter {
                let chars = st.card_characteristics(o);
                if !(mv_fits(f, mv)
                    && crate::card::generic_cost_fits(f, &st.pool.get(o.def).mana_cost)
                    && f.matches(id, p, &chars, Some(source), Some(p)))
                {
                    return false;
                }
            }
            // "by discarding a card": a card to discard (CR 118.3).
            if cost == AmongCost::Discard && st.discard_candidates(p, None, id).is_empty() {
                return false;
            }
            st.exile_castable(p, id, alt)
        };
        let castable: Vec<(ObjId, ObjId)> = cards
            .into_iter()
            .filter(|(id, _)| fits(self, *id))
            .collect();
        // Each card in turn, until as many as allowed are chosen ("up to
        // two"; one for "that card").
        let most = if exiled {
            count.map_or(usize::MAX, usize::from)
        } else {
            1
        };
        let mut chosen: Vec<(ObjId, ObjId)> = Vec::new();
        for (card, s) in castable {
            if chosen.len() >= most {
                break;
            }
            let k = self.choose_mid(
                p,
                DecisionKind::CastFromExile { card: s },
                vec![Choice::Accept, Choice::Decline],
            );
            if k == 0 {
                chosen.push((card, s));
            }
        }
        ctx.did = !chosen.is_empty();
        if chosen.is_empty() {
            return;
        }
        // The caster casts them in the order they choose (CR 608.2g): the
        // next one cast asked while two or more are left, the exile
        // order the first option.
        let mut order: Vec<ObjId> = Vec::with_capacity(chosen.len());
        while chosen.len() > 1 {
            let options: Vec<Choice> = chosen
                .iter()
                .map(|(_, s)| Choice::Discard {
                    card: *s,
                    def: self.objects.get(*s).map_or_else(
                        || {
                            self.lki
                                .get(s)
                                .map_or(crate::card::CardRef(0), |l| l.object.def)
                        },
                        |o| o.def,
                    ),
                })
                .collect();
            let k = self.choose_mid(p, DecisionKind::ChooseCard, options);
            order.push(chosen.remove(k.min(chosen.len() - 1)).0);
        }
        order.extend(chosen.into_iter().map(|(c, _)| c));
        let chosen = order;
        if let Some(key) = once {
            self.limited_this_turn.push(key);
        }
        // The last pending is cast first: the first chosen goes last.
        let e = self.exile_casts.get_or_insert_with(Box::default);
        for card in chosen.into_iter().rev() {
            e.pending.push((p, card, alt));
        }
    }

    /// `Effect::Dig::sac_first` (Birthing Ritual): "Then you may sacrifice
    /// a creature. If you do, ... where X is 1 plus the sacrificed
    /// creature's mana value." `p` chooses a creature of theirs to
    /// sacrifice, or none (`Choice::Done`); the X, the mana value as it
    /// last existed plus 1, if one was.
    #[cold]
    #[inline(never)]
    fn dig_sacrifice(&mut self, p: PlayerId) -> Option<usize> {
        let mut options: Vec<Choice> = self
            .permanents_of(p)
            .filter(|id| {
                self.characteristics(*id).is_some_and(|c| c.is_creature())
                    && self.can_be_sacrificed(*id)
            })
            .map(Choice::Sacrifice)
            .collect();
        if options.is_empty() {
            return None;
        }
        options.push(Choice::Done);
        let k = self.choose_mid(p, DecisionKind::ChooseCard, options.clone());
        let Choice::Sacrifice(id) = options[k] else {
            return None;
        };
        let mv = self.mana_value(&self.objects[id]) as usize;
        self.sacrifice(id);
        // "If you do": it left the battlefield.
        if self
            .objects
            .get(id)
            .is_some_and(|o| o.zone == Zone::Battlefield)
        {
            return None;
        }
        Some(mv + 1)
    }

    /// `Effect::Dig::per`: from `cards`, the controller takes at most one
    /// card for each card type (or each color among the permanents they
    /// control), one at a time; a card of several open kinds stands for
    /// the one they choose (Portent of Calamity's ruling: an artifact
    /// creature card may be the artifact, leaving the creature open).
    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_lines)] // one choice after another
    fn dig_per(&mut self, p: PlayerId, cards: &[ObjId], per: crate::card::DigPer) -> Vec<ObjId> {
        use crate::card::{CardType, DigPer};
        use crate::mana::Color;
        // The kinds as bits: card types by `CardType`, colors by `Color`.
        const TYPES: [CardType; 9] = [
            CardType::Artifact,
            CardType::Battle,
            CardType::Creature,
            CardType::Enchantment,
            CardType::Instant,
            CardType::Kindred,
            CardType::Land,
            CardType::Planeswalker,
            CardType::Sorcery,
        ];
        const COLORS: [Color; 5] = [
            Color::White,
            Color::Blue,
            Color::Black,
            Color::Red,
            Color::Green,
        ];
        let allowed: u16 = match per {
            DigPer::CardType => (1 << TYPES.len()) - 1,
            DigPer::YourPermanentsColor => {
                let mut bits = 0u16;
                for id in self.permanents_of(p) {
                    if let Some(c) = self.characteristics(id) {
                        for (i, col) in COLORS.iter().enumerate() {
                            if c.colors.contains(*col) {
                                bits |= 1 << i;
                            }
                        }
                    }
                }
                bits
            }
        };
        let kinds = |s: &Self, id: ObjId| -> u16 {
            let c = s.base_characteristics(&s.objects[id]);
            let mut bits = 0u16;
            match per {
                DigPer::CardType => {
                    for (i, t) in TYPES.iter().enumerate() {
                        if c.types.contains(*t) {
                            bits |= 1 << i;
                        }
                    }
                }
                DigPer::YourPermanentsColor => {
                    for (i, col) in COLORS.iter().enumerate() {
                        if c.colors.contains(*col) {
                            bits |= 1 << i;
                        }
                    }
                }
            }
            bits
        };
        let mut used = 0u16;
        let mut taken: Vec<ObjId> = Vec::new();
        loop {
            let open = allowed & !used;
            let mut options: Vec<Choice> = cards
                .iter()
                .copied()
                .filter(|id| !taken.contains(id) && kinds(self, *id) & open != 0)
                .map(|id| Choice::Target(Target::Object(id)))
                .collect();
            if options.is_empty() {
                break;
            }
            options.push(Choice::Done);
            let k = self.choose_mid(p, DecisionKind::SearchLibrary, options.clone());
            let Choice::Target(Target::Object(id)) = options[k] else {
                break;
            };
            let mine = kinds(self, id) & open;
            let bits: Vec<u16> = (0..16).filter(|i| mine & (1 << i) != 0).collect();
            let pick = if bits.len() == 1 {
                bits[0]
            } else {
                match per {
                    DigPer::CardType => {
                        let def = self.objects[id].def;
                        let opts: Vec<Choice> = (0..bits.len()).map(Choice::Mode).collect();
                        // Each option names its type ("artifact"), as the
                        // color question's do.
                        let labels = bits
                            .iter()
                            .map(|i| {
                                crate::decision::words(&format!("{:?}", TYPES[usize::from(*i)]))
                            })
                            .collect();
                        bits[self.choose_mid_labeled(
                            p,
                            DecisionKind::ChooseOption { def },
                            opts,
                            labels,
                        )]
                    }
                    DigPer::YourPermanentsColor => {
                        let opts: Vec<Choice> = bits
                            .iter()
                            .map(|i| Choice::Color(COLORS[usize::from(*i)]))
                            .collect();
                        bits[self.choose_mid(p, DecisionKind::ChooseColor, opts)]
                    }
                }
            };
            used |= 1 << pick;
            taken.push(id);
        }
        taken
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

    /// "You may play the exiled card without paying its mana cost" for a
    /// land (hideaway, CR 702.75): played as the ability resolves, on the
    /// controller's own turn with a land play left (CR 305.1, 305.2;
    /// timing otherwise ignored). Whether the cards were lands, so a
    /// spell goes on to `cast_free`.
    fn play_free_land(&mut self, ctx: &mut EffectCtx, what: Option<Recipient>) -> bool {
        let Some(r) = what else {
            return false;
        };
        let p = ctx.controller;
        let lands: Vec<ObjId> = self
            .recipients(ctx, r)
            .into_iter()
            .filter_map(|t| match t {
                Target::Object(id)
                    if self.objects.get(id).is_some_and(|o| {
                        o.zone == Zone::Exile && self.pool.get(o.def).is_land()
                    }) =>
                {
                    Some(id)
                }
                _ => None,
            })
            .collect();
        if lands.is_empty() {
            return false;
        }
        for card in lands {
            if self.active_player != p || !self.may_play_another_land(p) {
                continue;
            }
            let k = self.choose_mid(
                p,
                DecisionKind::CastFromExile { card },
                vec![Choice::Accept, Choice::Decline],
            );
            if k == 0 {
                let from = self.objects[card].zone;
                let new = self.put_onto_battlefield(card, p);
                self.land_played(p, new, from);
                ctx.did = true;
            }
        }
        true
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
        let before = self.player(p).hand.clone();
        self.apply_effect(
            ctx,
            &Effect::DrawCards {
                count: crate::card::Num::N(count),
                who: Recipient::You,
            },
        );
        let drawn: Vec<ObjId> = self
            .player(p)
            .hand
            .iter()
            .copied()
            .filter(|id| !before.contains(id))
            .collect();
        for &id in &drawn {
            self.reveal_in_hand(id);
        }
        let castable: Vec<ObjId> = drawn
            .into_iter()
            .filter(|id| self.exile_castable(p, *id, AltCast::Free))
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
            self.exile_casts
                .get_or_insert_with(Box::default)
                .pending
                .push((p, card, AltCast::Free));
        }
    }

    /// A searched card's relation to the triggering object (`ObjFilter::same`
    /// of `SameOf::Triggering`): "with lesser mana value". With no
    /// triggering object, nothing is lesser.
    fn search_rel_ok(
        &self,
        rel: Option<crate::card::Same>,
        id: ObjId,
        trigger_obj: Option<ObjId>,
    ) -> bool {
        match rel {
            Some(crate::card::Same {
                of: crate::card::SameOf::Triggering,
                what: crate::card::SameWhat::LesserManaValue,
            }) => {
                let mv = |x: ObjId| {
                    self.objects
                        .get(x)
                        .or_else(|| self.lki.get(&x).map(|l| &l.object))
                        .map(|o| self.mana_value(o))
                };
                matches!((mv(id), trigger_obj.and_then(mv)), (Some(a), Some(b)) if a < b)
            }
            _ => true,
        }
    }

    /// Search `p`'s library (CR 701.19) for `count` cards matching
    /// `filter` and put them where `to` says, then shuffle. With `may`,
    /// declining before anything is found is not searching at all, and
    /// the library isn't shuffled. With `reveal`, a card put into a hand
    /// is known to every player (CR 701.20) until it moves.
    #[allow(clippy::too_many_arguments)] // the search's parts
    fn search_library(
        &mut self,
        ctx: &mut EffectCtx,
        p: PlayerId,
        filter: &crate::card::ObjFilter,
        count: crate::card::Num,
        to: SearchTo,
        may: bool,
        reveal: bool,
        parts: (bool, Option<&str>, Option<&crate::card::SearchMore>),
    ) {
        // "Search target opponent's library" (Bribery): whose library;
        // the searcher still chooses, and controls what they put onto the
        // battlefield. With no such player left, nothing is searched.
        // "For each player, search that player's library for a nonland
        // card and exile it, then that player shuffles." (Jace, Architect
        // of Thought): each library in turn.
        let libraries: SmallVec<[PlayerId; 2]> = match parts.2.and_then(|m| m.library) {
            None => smallvec::smallvec![p],
            Some(r) => self
                .recipients(ctx, r)
                .into_iter()
                .filter_map(|t| match t {
                    Target::Player(q) => Some(q),
                    Target::Object(_) => None,
                })
                .take(if r == Recipient::EachPlayer {
                    usize::MAX
                } else {
                    1
                })
                .collect(),
        };
        for lp in libraries {
            self.search_library_of(ctx, p, lp, filter, count, to, may, reveal, parts);
        }
    }

    /// `search_library` through `lp`'s library.
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)] // one arm per destination
    fn search_library_of(
        &mut self,
        ctx: &mut EffectCtx,
        p: PlayerId,
        lp: PlayerId,
        filter: &crate::card::ObjFilter,
        count: crate::card::Num,
        to: SearchTo,
        may: bool,
        reveal: bool,
        (graveyard, name, more): (bool, Option<&str>, Option<&crate::card::SearchMore>),
    ) {
        let to = &to;
        // "If an opponent searched their library this turn" (CR 701.23).
        self.log_event(crate::card::TurnEvent::Searched, p, 1);
        // Judged per card against the triggering object (`search_rel_ok`);
        // `chosen_filter` drops it.
        let rel = filter.same;
        let filter = self.chosen_filter(filter, ctx).into_owned();
        let empty = crate::card::SearchMore::default();
        let more = more.unwrap_or(&empty);
        // The search's own card(s), then one card for each further slot
        // ("a black card, a green card, and a blue card").
        let mut slots: SmallVec<[(crate::card::ObjFilter, Option<&str>, u32); 2]> =
            smallvec::smallvec![(filter, name, self.eval_num(count, ctx))];
        for (f, n) in &more.slots {
            slots.push((self.chosen_filter(f, ctx).into_owned(), n.as_deref(), 1));
        }
        // "that player searches the top four cards of that library
        // instead" (Aven Mindcensor).
        let top_limit = self.search_limit(p);
        // "an Aura card that could enchant that creature" (Sovereigns of
        // Lost Alara): the host, if it is still on the battlefield.
        let enchant_host: Option<Option<ObjId>> = match more.attach {
            Some(r) if more.could_enchant => Some(
                self.recipients(ctx, r)
                    .into_iter()
                    .find_map(|t| match t {
                        Target::Object(h) => Some(h),
                        Target::Player(_) => None,
                    })
                    .filter(|h| {
                        self.objects
                            .get(*h)
                            .is_some_and(|o| o.zone == Zone::Battlefield)
                    }),
            ),
            _ => None,
        };
        let mut found: Vec<ObjId> = Vec::new();
        let mut declined = false;
        for (filter, name, n) in &slots {
            for _ in 0..*n {
                // One option per distinct card (copies are alike) in each
                // zone searched.
                let mut seen = Vec::new();
                let mut options = Vec::new();
                let ps = self.player(lp);
                let graveyard_cards = if graveyard {
                    ps.graveyard.as_slice()
                } else {
                    &[]
                };
                // "search your graveyard, hand, and/or library".
                let hand_cards = if more.hand { ps.hand.as_slice() } else { &[] };
                for id in ps
                    .library
                    .iter()
                    .rev()
                    .take(top_limit)
                    .chain(graveyard_cards.iter().rev())
                    .chain(hand_cards.iter())
                {
                    if found.contains(id) {
                        continue;
                    }
                    let o = &self.objects[*id];
                    let c = self.zone_characteristics(*id, o);
                    let card_name = &self.pool.get(o.def).name;
                    if filter.matches(*id, p, &c, Some(ctx.source), Some(p))
                        && self.status_ok(filter, *id)
                        // "When that creature dies this turn, search your
                        // library for a creature card with lesser mana
                        // value" (Rushed Rebirth): than the triggering
                        // object as it last existed.
                        && (rel.is_none() || self.search_rel_ok(rel, *id, ctx.trigger_obj))
                        // "a card named Heart-Piercer Bow or Vial of
                        // Dragonfire": the names joined by `|`.
                        && name.is_none_or(|n| n.split('|').any(|n| card_name == n))
                        // "with different names" (CR 201.2).
                        && !(more.different_names
                            && found
                                .iter()
                                .any(|f| &self.pool.get(self.objects[*f].def).name == card_name))
                        // "with total mana value 6 or less" (Protean Hulk).
                        && more.total_mv.is_none_or(|t| {
                            let sum: u32 = found
                                .iter()
                                .map(|f| self.mana_value(&self.objects[*f]))
                                .sum();
                            sum + self.mana_value(o) <= u32::from(t)
                        })
                        // "with different powers" (Threats Undetected).
                        && !(more.different_powers
                            && found.iter().any(|f| {
                                self.base_characteristics(&self.objects[*f]).power == c.power
                            }))
                        && !seen.contains(&(o.def, o.zone))
                        && enchant_host.is_none_or(|h| {
                            h.zip(self.pool.get(o.def).enchant())
                                .is_some_and(|(h, s)| {
                                    self.is_legal_attachment(s, h)
                                        && self.other_aura_ok(s, *id, h)
                                        // "can't be enchanted by" an Aura
                                        // of a protected quality (CR
                                        // 303.4a, 702.16c).
                                        && !self.characteristics(h).is_some_and(|hc| {
                                            hc.protected_from(
                                                &c,
                                                self.objects[h].controller != p,
                                                &self.pool,
                                                false,
                                                0,
                                            )
                                        })
                                })
                        })
                    {
                        seen.push((o.def, o.zone));
                        options.push(Choice::Target(Target::Object(*id)));
                    }
                }
                if options.is_empty() {
                    break;
                }
                options.push(Choice::Decline);
                let k = self.choose_mid(p, DecisionKind::SearchLibrary, options.clone());
                if let Choice::Target(Target::Object(id)) = options[k] {
                    found.push(id);
                } else {
                    declined = true;
                    break;
                }
            }
            // Declining the only slot ends the search; with several, the
            // next slot's card may still be found.
            if declined && slots.len() == 1 {
                break;
            }
        }
        // "may search": declining at once is choosing not to search.
        if may && declined && found.is_empty() {
            return;
        }
        // "If you search your library this way, shuffle." (and/or
        // graveyard): searched if a card was found there, or if none was
        // found at all.
        let from_library = !(graveyard || more.hand)
            || more.all
            || found.is_empty()
            || found.iter().any(|id| {
                self.objects
                    .get(*id)
                    .is_some_and(|o| o.zone == Zone::Library)
            });
        // "Whenever an opponent searches their library" (CR 701.19).
        // "Whenever an opponent searches their library": not another
        // player's library.
        if from_library && lp == p {
            self.emit(Event::Searched { player: p });
            // "If you search your library this way, shuffle." / "When you
            // search your library this way, ..." (Prishe's Wanderings).
            if p == ctx.controller
                && let Some(log) = &mut self.this_way
            {
                log.searched = true;
            }
        }
        let mut top = Vec::new();
        // Cultivate: the searcher chooses the one that goes onto the
        // battlefield tapped; the other goes to the hand (one found
        // goes where they choose).
        // "up to three basic land cards ... Put two of them onto the
        // battlefield tapped and the other into your hand" (Viewpoint
        // Synchronization): all but one of the most the search finds go
        // onto the battlefield, chosen one at a time; with no more found
        // than that, the searcher may stop.
        let mut to_fields: SmallVec<[ObjId; 2]> = SmallVec::new();
        if matches!(
            to,
            SearchTo::BattlefieldAndHand | SearchTo::HandAndGraveyard
        ) && !found.is_empty()
        {
            let most = match count {
                crate::card::Num::N(n)
                    if *to == SearchTo::BattlefieldAndHand && more.field_all_but_one && n > 2 =>
                {
                    n as usize - 1
                }
                _ => 1,
            };
            for _ in 0..most.min(found.len()) {
                let mut options: Vec<Choice> = found
                    .iter()
                    .filter(|id| !to_fields.contains(id))
                    .map(|id| Choice::Target(Target::Object(*id)))
                    .collect();
                if found.len() <= most {
                    options.push(Choice::Decline);
                }
                let k = self.choose_mid(p, DecisionKind::SearchLibrary, options.clone());
                if let Choice::Target(Target::Object(id)) = options[k] {
                    to_fields.push(id);
                } else {
                    break;
                }
            }
        }
        let to_field = to_fields.first().copied();
        // Gifts Ungiven: "Target opponent chooses two of those cards. Put
        // the chosen cards into your graveyard and the rest into your
        // hand." The found cards are revealed, so the chooser knows them.
        let mut picked: SmallVec<[ObjId; 4]> = SmallVec::new();
        if let Some(pick) = &more.pick
            && !found.is_empty()
        {
            let chooser = match pick.by {
                None => Some(self.opponent(p)),
                Some(r) => self.recipients(ctx, r).into_iter().find_map(|t| match t {
                    Target::Player(q) => Some(q),
                    Target::Object(_) => None,
                }),
            };
            for id in &found {
                self.reveal_in_library(*id);
            }
            let n = pick.n as usize;
            if found.len() <= n {
                picked.extend(found.iter().copied());
            } else if let Some(chooser) = chooser {
                let mut rest = found.clone();
                while picked.len() < n {
                    let options: Vec<Choice> = rest
                        .iter()
                        .map(|id| Choice::Target(Target::Object(*id)))
                        .collect();
                    let k = self.choose_mid(chooser, DecisionKind::ChooseCard, options.clone());
                    if let Choice::Target(Target::Object(id)) = options[k] {
                        rest.retain(|c| *c != id);
                        picked.push(id);
                    }
                }
            }
        }
        // "Search your library for a Dragon permanent card and put it into
        // your graveyard. If you do, ... becomes a copy of that card"
        // (Scion of the Ur-Dragon): "if you do" is whether a card was put
        // there, and "that card" the card.
        if *to == SearchTo::Graveyard && more.slots.is_empty() {
            ctx.did = !found.is_empty();
        }
        // `SearchMore::split_cond`: judged once, as the cards are put.
        let cond_holds = more.split_cond.is_some_and(|(c, _, _)| {
            let c = self.pool.condition(c).clone();
            self.condition_for(&c, p, ctx.source, ctx.trigger_obj)
        });
        for id in found {
            let to = match more.pick.as_ref() {
                Some(pick) if picked.contains(&id) => &pick.chosen,
                _ => to,
            };
            let to = match to {
                SearchTo::BattlefieldAndHand if to_fields.contains(&id) => {
                    &SearchTo::Battlefield { tapped: true }
                }
                SearchTo::BattlefieldAndHand => &SearchTo::Hand,
                // Fork in the Road: the chosen one into the hand.
                SearchTo::HandAndGraveyard if to_field == Some(id) => &SearchTo::Hand,
                SearchTo::HandAndGraveyard => &SearchTo::Graveyard,
                // Guidelight Pathmaker: "Put it onto the battlefield if its
                // mana value is 2 or less. Otherwise, put it into your
                // hand."
                other => match &more.split {
                    Some((f, alt))
                        if {
                            let o = &self.objects[id];
                            let c = self.zone_characteristics(id, o);
                            // "If this spell's additional cost was paid and
                            // the revealed card is the chosen type"
                            // (Celestial Reunion): the type the behold chose,
                            // none without it.
                            let f = &*self.with_source_chosen(f, ctx.source);
                            f.matches(id, p, &c, Some(ctx.source), Some(p)) && self.status_ok(f, id)
                        } =>
                    {
                        alt
                    }
                    _ => other,
                },
            };
            // "Put that card into your hand if you control an Assassin.
            // Otherwise, put that card on top of your library." (Loyal
            // Inventor); "You may put that card onto the battlefield tapped
            // if you control a land named Wastes." (Ruin in Their Wake).
            let to = match &more.split_cond {
                Some((_, alt, may)) if cond_holds => {
                    let def = self.objects[id].def;
                    if !*may
                        || self.choose_mid(
                            p,
                            DecisionKind::YouMay { def },
                            vec![Choice::Accept, Choice::Decline],
                        ) == 0
                    {
                        alt
                    } else {
                        to
                    }
                }
                _ => to,
            };
            match to {
                SearchTo::Hand | SearchTo::BattlefieldAndHand | SearchTo::HandAndGraveyard => {
                    let new = self.move_object(id, Zone::Hand, true);
                    if reveal {
                        self.reveal_in_hand(new);
                    }
                }
                SearchTo::Battlefield { tapped } => {
                    // "search your library for a card named Gigantiform,
                    // put it onto the battlefield": an Aura is attached to
                    // what you choose (CR 303.4f), or stays in the library
                    // with nothing to enchant (CR 303.4g).
                    // "put it onto the battlefield attached to this
                    // creature" / "to target player" (CR 303.4f): that host,
                    // if the card can be attached to it; an Aura that can't
                    // stays where it is (CR 303.4g).
                    let mut host_player = None;
                    let host = if let Some(r) = more.attach {
                        let spec = self.pool.get(self.objects[id].def).enchant();
                        let mut obj = None;
                        for t in self.recipients(ctx, r) {
                            match t {
                                Target::Player(q) if self.player(q).lost.is_none() => {
                                    host_player = Some(q);
                                }
                                Target::Object(h) => {
                                    // CR 400.7: the same object, still there.
                                    obj = self
                                        .objects
                                        .get(h)
                                        .is_some_and(|o| o.zone == Zone::Battlefield)
                                        .then_some(h);
                                }
                                Target::Player(_) => {}
                            }
                        }
                        let legal = match (spec, obj, host_player) {
                            // CR 303.4f, 702.16c: a player it could enchant.
                            (Some(TargetSpec::Player), _, Some(q)) => {
                                !self.player_shielded_from_aura(q, id, p)
                            }
                            (None, _, _) => true,
                            (Some(s), Some(h), _) => self.is_legal_attachment(s, h),
                            (Some(_), _, _) => false,
                        };
                        if !legal {
                            continue;
                        }
                        if spec != Some(TargetSpec::Player) {
                            host_player = None;
                        }
                        obj
                    } else {
                        let Ok(host) = self.aura_host_for(id, p) else {
                            continue;
                        };
                        host
                    };
                    self.aura_hosted = true;
                    // "under target player's control" (Yavimaya Dryad).
                    let p = match more.under {
                        Some(r) => self
                            .recipients(ctx, r)
                            .into_iter()
                            .find_map(|t| match t {
                                Target::Player(q) if self.player(q).lost.is_none() => Some(q),
                                _ => None,
                            })
                            .unwrap_or(p),
                        None => p,
                    };
                    let new = self.put_onto_battlefield_with(
                        id,
                        p,
                        super::replace::Enter {
                            tapped: *tapped,
                            // "with a stun counter on it" (CR 122.6).
                            counters: more.counters.map(|(k, n)| (k, self.eval_num(n, ctx))),
                            ..super::replace::Enter::default()
                        },
                    );
                    if let Some(h) = host
                        && self
                            .objects
                            .get(new)
                            .is_some_and(|o| o.zone == Zone::Battlefield)
                        && self.objects.contains_key(h)
                    {
                        self.objects[new].attached_to = Some(h);
                        self.cbump();
                    }
                    // An Aura with "Enchant player" (a Curse): its player.
                    if let Some(q) = host_player
                        && self
                            .objects
                            .get(new)
                            .is_some_and(|o| o.zone == Zone::Battlefield)
                    {
                        self.objects[new].targets.clear();
                        self.objects[new].targets.push(Target::Player(q));
                        self.cbump();
                    }
                    ctx.created = Some(new);
                }
                SearchTo::TopOfLibrary => top.push(id),
                // "Shuffle the chosen cards into your library": a card from
                // the graveyard is put there; the shuffle follows.
                SearchTo::Library => {
                    if self
                        .objects
                        .get(id)
                        .is_some_and(|o| o.zone != Zone::Library)
                    {
                        self.move_object(id, Zone::Library, true);
                    }
                }
                SearchTo::Graveyard => {
                    let new = self.move_object(id, Zone::Graveyard, true);
                    ctx.created = Some(new);
                }
                // "Search your library for a ... card ..., exile that card,
                // then shuffle. You may cast that card without paying its
                // mana cost." (Bring to Light): "that card" after it.
                SearchTo::Exile => {
                    let new = self.move_object(id, Zone::Exile, true);
                    if let Some(log) = self.this_way.as_mut() {
                        log.searched_exile = Some(new);
                    }
                    ctx.created = Some(new);
                }
                SearchTo::ExileFaceDown => {
                    let new = self.move_object(id, Zone::Exile, true);
                    self.turn_face_down_in_exile(new, crate::card::ExileFace::Look, p);
                    // "the exiled card" (CR 607.2a): linked to the spell.
                    if self.objects.get(new).is_some_and(|o| o.zone == Zone::Exile) {
                        self.link_exile(ctx.source, new, false);
                    }
                    ctx.created = Some(new);
                }
                SearchTo::HandOrBattlefield => {
                    let def = self.source_def(ctx);
                    let card = self.name_of(id).to_string();
                    let k = self.choose_mid_labeled(
                        p,
                        DecisionKind::ChooseOption { def },
                        vec![Choice::Mode(0), Choice::Mode(1)],
                        vec![
                            format!("put {card} into your hand"),
                            format!("put {card} onto the battlefield"),
                        ],
                    );
                    if k == 0 {
                        let new = self.move_object(id, Zone::Hand, true);
                        if reveal {
                            self.reveal_in_hand(new);
                        }
                    } else {
                        let new = self.put_onto_battlefield_with(
                            id,
                            p,
                            super::replace::Enter {
                                counters: more.counters.map(|(k, n)| (k, self.eval_num(n, ctx))),
                                ..super::replace::Enter::default()
                            },
                        );
                        ctx.created = Some(new);
                    }
                }
                SearchTo::HandOrGraveyard => {
                    let def = self
                        .objects
                        .get(ctx.source)
                        .map(|o| o.def)
                        .or_else(|| self.lki.get(&ctx.source).map(|l| l.object.def))
                        .unwrap_or_default();
                    let card = self.name_of(id).to_string();
                    let k = self.choose_mid_labeled(
                        p,
                        DecisionKind::ChooseOption { def },
                        vec![Choice::Mode(0), Choice::Mode(1)],
                        vec![
                            format!("put {card} into your hand"),
                            format!("put {card} into your graveyard"),
                        ],
                    );
                    let zone = if k == 0 { Zone::Hand } else { Zone::Graveyard };
                    let new = self.move_object(id, zone, true);
                    if reveal && zone == Zone::Hand {
                        self.reveal_in_hand(new);
                    }
                }
            }
        }
        if from_library && !more.no_shuffle {
            self.shuffle_library(lp);
        }
        for id in top {
            let lib = &mut self.player_mut(p).library;
            lib.retain(|x| *x != id);
            lib.push(id);
        }
    }

    /// `Effect::RevealEachUnlessLife` (Sword-Point Diplomacy). The cards
    /// go by library order, not an order the controller chooses (its
    /// ruling).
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
            let d = self.objects[id].def;
            self.emit(Event::Revealed { obj: id, def: d });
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
                self.move_object(id, Zone::Hand, false);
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
        self.current_object(ctx.source)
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
    fn apply_spell_grants(&mut self, spell: ObjId, new: ObjId) {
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
        }
    }

    /// Player `p` gains `keywords` until end of turn, or until the
    /// controller's next turn inside "until your next turn" (CR 611.2b).
    fn grant_player(
        &mut self,
        ctx: &EffectCtx,
        p: PlayerId,
        keywords: KeywordSet,
        protection: Option<crate::card::AbilityId>,
    ) {
        let duration = match self.lasting {
            Some(crate::card::Lasting::YourNextTurn) => Duration::UntilYourNextTurn(ctx.controller),
            Some(crate::card::Lasting::Forever) => Duration::Permanent,
            _ => Duration::UntilEndOfTurn,
        };
        self.player_grants.push(crate::state::PlayerGrant {
            player: p,
            keywords,
            protection,
            flash_for: None,
            hexproof_from: None,
            duration,
        });
        self.bump();
        // Protection may leave an Aura on the player illegally attached
        // (CR 702.16c, 704.5m).
        if protection.is_some() || keywords.intersects(crate::card::KeywordSet::PROTECTION) {
            self.sba_touch();
        }
    }

    /// Store an effect on one object for `duration` (CR 611.2a, 611.2c):
    /// until end of turn, or indefinitely.
    fn effect_on(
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
        // CR 603.2c: each instruction is its own event for "one or more"
        // triggers ("discard a card, then ... discards a card": two).
        // What a card joins with "and" is one event, kept as several
        // instructions of one kind (`GameState::batch_kind`).
        let kind = match effect {
            Effect::CreateToken { .. } => 1,
            Effect::Exile { .. } => 2,
            Effect::ReturnToHand { .. } => 3,
            _ => 0,
        };
        if kind == 0 || kind != self.batch_kind {
            self.batch_from = self.next_timestamp;
        }
        self.batch_kind = kind;
        if !self.damage_run {
            self.damage_from = self.next_timestamp;
        }
        self.shield_batch.clear();
        let outer = self.effect_controller.replace(ctx.controller);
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
        // CR 120.3f: what one instruction deals at once by one source gains
        // life once (lifelink).
        let damage = self.begin_simultaneous_damage();
        self.apply_effect_now(ctx, effect);
        self.end_simultaneous_damage(damage);
        if !self.held_keep {
            self.release_enters();
        }
        if !holding {
            self.held_enters = None;
        }
        // An instruction inside this one set its own kind.
        self.batch_kind = kind;
        self.effect_controller = outer;
        // CR 702.131b: a permanent's ascend gives the city's blessing any
        // time its controller has ten permanents, so the next instruction
        // sees it (Ocelot Pride).
        if self.battlefield.len() >= 10 {
            self.ascend_permanents();
        }
    }

    #[allow(clippy::too_many_lines, clippy::many_single_char_names)]
    fn apply_effect_now(&mut self, ctx: &mut EffectCtx, effect: &Effect) {
        match effect {
            Effect::DealDamage { amount, to } => self.deal_damage_effect(ctx, *amount, *to),
            Effect::Pump {
                power,
                toughness,
                to,
            } => self.pump_effect(ctx, *power, *toughness, *to),
            Effect::Destroy { to } => self.destroy_effect(ctx, *to),
            Effect::GainLife { amount, who } => self.gain_life_effect(ctx, *amount, *who),
            Effect::LoseLife { amount, who } => self.lose_life_effect(ctx, *amount, *who),
            Effect::LoseGame { who } => self.lose_game_effect(ctx, *who),
            Effect::LoseHalfLife { who } => self.lose_half_life_effect(ctx, *who),
            Effect::DrawCards { count, who } => self.draw_cards_effect(ctx, *count, *who),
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
            Effect::ReturnToHand { what } => self.return_to_hand_effect(ctx, *what),
            Effect::RemoveCounters { kind, count, to } => {
                self.remove_counters_effect(ctx, *kind, *count, *to);
            }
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
            Effect::DestroyNoRegen { to } => self.destroy_no_regen_effect(ctx, *to),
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
            Effect::ChangeTargetToThis { what, .. } => {
                self.change_target_to_this_effect(ctx, *what);
            }
            Effect::ChangeTargetTo { what, to } => self.change_target_to_effect(ctx, *what, *to),
            Effect::NewTargets { what, how } => self.new_targets_effect(ctx, *what, *how),
            Effect::CounterUnlessPays {
                to,
                mana,
                x,
                dest,
                discard,
            } => self.counter_unless_pays_effect(ctx, *to, mana, *x, *dest, *discard),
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
            Effect::Meld { partner, into } => {
                self.meld(ctx.source, ctx.controller, partner, into);
            }
            Effect::Flip { what } => self.flip_effect(ctx, *what),
            Effect::Transform { what } => self.transform_effect(ctx, *what),
            Effect::AddMana(mana) => self.add_mana_effect(ctx, mana),
            Effect::AddManaOneOf(mana) => self.add_mana_one_of_effect(ctx, mana),
            Effect::AddManaTimes { mana, count } => self.add_mana_times_effect(ctx, *mana, *count),
            Effect::AddManaProduced => self.add_mana_produced_effect(ctx),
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
            Effect::GrantAbility { ability, to } => self.grant_ability_effect(ctx, *ability, *to),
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
            Effect::AdditionalPhases { combats, main } => {
                self.additional_phases_effect(*combats, *main);
            }
            // The restriction is on the combat phase this resolution
            // added (at the front of the queue): kept with how many
            // queued phases come after it, which phases added later
            // (in front of it) don't change.
            Effect::AddedCombatAttackers(f) => {
                let after = self.extra_phases.len().saturating_sub(1);
                self.pending_combat_attackers = Some((f.clone(), after));
            }
            Effect::ExtraSteps {
                step,
                n,
                after_phase,
            } => self.extra_steps_effect(ctx, *step, *n, *after_phase),
            Effect::ChooseSkipThisTurn { who } => self.choose_skip_this_turn_effect(ctx, *who),
            Effect::SkipNextUntap { to } => self.skip_next_untap_effect(ctx, *to),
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
            Effect::PutInLibrary { what, place } => self.put_in_library_effect(ctx, *what, *place),
            Effect::PutInGraveyard { what } => self.put_in_graveyard_effect(ctx, *what),
            Effect::CantBeTargeted { what, ban } => self.cant_be_targeted_effect(ctx, *what, *ban),
            Effect::PlayerChooses { who, filter } => self.player_chooses_effect(ctx, *who, filter),
            Effect::ChooseFor(spec) => self.choose_for(ctx, spec),
            Effect::Balance(kinds) => self.balance(kinds),
            Effect::PermanentPilesSacrifice { who } => {
                self.permanent_piles_sacrifice_effect(ctx, *who);
            }
            Effect::ThreePilesRandomSacrifice => self.three_piles_random_sacrifice(ctx.controller),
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
            Effect::SacrificeChosen { who, filter, count }
            | Effect::ReturnChosen { who, filter, count }
            | Effect::ExileChosen { who, filter, count } => {
                self.sacrifice_chosen_effect(ctx, *who, filter, *count, effect);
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
            Effect::FlipCoins(n) => self.flip_coins_effect(ctx, *n),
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
            Effect::RollDie { sides, rows } => self.roll_die_effect(ctx, *sides, rows),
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
            Effect::Reflexive(ability) => self.reflexive_effect(ctx, *ability),
            Effect::OpponentChoosesGraveyardRepeat { who, mana } => {
                self.opponent_chooses_graveyard_repeat_effect(ctx, *who, mana);
            }
            Effect::BounceEachUnlessPays { what, mana } => {
                self.bounce_each_unless_pays_effect(ctx, *what, mana);
            }
            Effect::UnlessPays { .. } | Effect::UnlessPaysCost { .. } if ctx.echo_free => {
                ctx.echo_free = false;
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
            Effect::Exile { what } => self.exile_effect(ctx, *what),
            Effect::ExileUntilHost { what, host } => {
                self.exile_until_host_effect(ctx, *what, *host);
            }
            Effect::ExileLinked { what, until } => self.exile_linked_effect(ctx, *what, *until),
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
            Effect::AddPoison { count, who } => self.add_poison_effect(ctx, *count, *who),
            Effect::Proliferate { times } => self.proliferate_effect(ctx, *times),
            Effect::BecomeStage(stage) => self.become_stage(ctx.source, *stage),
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
            } => self.copy_spells(ctx, *what, *times, *new_targets, *except),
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
            Effect::ExileOnLeave { what } => self.exile_on_leave_effect(ctx, *what),
            Effect::PunishEach { life, unless } => self.punish_each(ctx, *life, unless.as_ref()),
            Effect::DrawCastOne { count } => self.draw_cast_one(ctx, *count),
            Effect::CastAmong { .. } => self.cast_among_effect(ctx, effect),
            Effect::ExileUntilTotal { who, total } => self.exile_until_total(ctx, *who, *total),
            Effect::CastFree { .. } => self.cast_free_effect(ctx, effect),
            Effect::Hideaway { count } => self.hideaway(ctx, *count),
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
            Effect::LookAtTop { count, who, looker } => {
                self.look_at_top_effect(ctx, *count, *who, *looker);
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
                self.token_pt = Some(i32::try_from(self.eval_num(*n, ctx)).unwrap_or(i32::MAX));
            }
            Effect::CreatedPt { power, toughness } => {
                self.created_pt_effect(ctx, *power, *toughness);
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
            Effect::PlotOnResolve { what } => self.plot_on_resolve_effect(ctx, *what),
            Effect::Suspect { what, on } => self.suspect_effect(ctx, *what, *on),
            Effect::BlightBy { who, n } => self.blight_by_effect(ctx, *who, *n),
            Effect::DoublePt {
                to,
                toughness,
                triple,
            } => self.double_pt_effect(ctx, *to, *toughness, *triple),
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
            Effect::Forage => self.forage_effect(ctx),
            Effect::ReturnTransformed => self.return_transformed_effect(ctx),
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
            Effect::CreatedAttack | Effect::EnteredAttack | Effect::CreatedAttackOpponent => {
                self.created_attack_effect(ctx, effect);
            }
            Effect::EnterAttacking => self.enter_attacking_effect(ctx),
            Effect::CreateTokenCopy { .. } => self.create_token_copy_effect(ctx, effect),
        }
    }

    /// CR 303.4f: an Aura put onto the battlefield other than by
    /// resolving is attached to an object `chooser` chooses that it could
    /// enchant: `Ok(Some(host))`; `Ok(None)` for a card that isn't an
    /// Aura; `Err(())` when there is nothing to enchant (it stays where it
    /// is, CR 303.4g).
    pub(super) fn aura_host_for(
        &mut self,
        card: ObjId,
        chooser: PlayerId,
    ) -> Result<Option<ObjId>, ()> {
        self.aura_host_among(card, chooser, false)
    }

    /// `aura_host_for`, with `creatures_only` ("Only creatures can be
    /// enchanted this way.", Retether) offering only creatures.
    pub(super) fn aura_host_among(
        &mut self,
        card: ObjId,
        chooser: PlayerId,
        creatures_only: bool,
    ) -> Result<Option<ObjId>, ()> {
        let Some(spec) = self.pool.get(self.objects[card].def).enchant() else {
            return Ok(None);
        };
        // Not a permanent entering at the same time (CR 303.4f: one on
        // the battlefield; Living End returning an Aura with creatures).
        let together = self.entering_together();
        let options: Vec<Choice> = self
            .battlefield
            .iter()
            .copied()
            .filter(|h| self.is_legal_attachment_for(spec, *h, chooser))
            // "Enchant creature with another Aura attached to it"
            // (Daybreak Coronet) is a restriction too (CR 303.4f).
            .filter(|h| self.other_aura_ok(spec, card, *h))
            .filter(|h| !together || !self.entered_together(*h))
            .filter(|h| !creatures_only || self.is_creature_on_battlefield(*h))
            .map(|h| Choice::Target(Target::Object(h)))
            .collect();
        if options.is_empty() {
            return Err(());
        }
        let k = self.choose_mid(chooser, DecisionKind::ChooseCard, options.clone());
        match options[k] {
            Choice::Target(Target::Object(h)) => Ok(Some(h)),
            _ => Ok(None),
        }
    }

    /// Proliferate (CR 701.34a): `p` chooses any number of permanents and
    /// players that have a counter, one at a time with "done", and each
    /// chosen gets one more counter of each kind it has. Unanswered, the
    /// engine's pick stands: `p`'s own permanents with a counter other
    /// than stun or one that lowers power and toughness, opponents'
    /// permanents with such a counter, `p` with energy and opponents
    /// with poison.
    fn proliferate(&mut self, p: PlayerId) {
        let wanted = |k: CounterKind, mine: bool| {
            if k == CounterKind::Stun || k.pt().is_some_and(|(p, t)| p + t < 0) {
                !mine
            } else {
                mine
            }
        };
        // The candidates, the engine's picks first: (choice, default).
        let mut cands: Vec<(Target, bool)> = Vec::new();
        for id in &self.battlefield {
            let o = &self.objects[*id];
            if o.counters.iter().any(|(_, n)| *n > 0) {
                let mine = o.controller == p;
                let pick = o.counters.iter().any(|(k, n)| *n > 0 && wanted(*k, mine));
                cands.push((Target::Object(*id), pick));
            }
        }
        for q in self.players_in_game() {
            let ps = self.player(q);
            if ps.poison > 0 || ps.energy > 0 {
                let pick = if q == p { ps.energy > 0 } else { ps.poison > 0 };
                cands.push((Target::Player(q), pick));
            }
        }
        cands.sort_by_key(|(_, pick)| !pick);
        let mut chosen: SmallVec<[Target; 8]> = SmallVec::new();
        while !cands.is_empty() {
            // The next default pick is the first option; once none is
            // left, "done" is.
            let picks = cands.iter().filter(|(_, pick)| *pick).count();
            let mut options: Vec<Choice> = cands.iter().map(|(t, _)| Choice::Target(*t)).collect();
            options.insert(picks, Choice::Done);
            let k = self.choose_mid(p, DecisionKind::ChooseCard, options);
            if k == picks {
                break;
            }
            let i = if k > picks { k - 1 } else { k };
            chosen.push(cands.remove(i).0);
        }
        for t in chosen {
            match t {
                Target::Object(id) => {
                    let kinds: SmallVec<[CounterKind; 2]> = self.objects[id]
                        .counters
                        .iter()
                        .filter(|(_, n)| *n > 0)
                        .map(|(k, _)| *k)
                        .collect();
                    for k in kinds {
                        self.add_counters(id, k, 1);
                    }
                }
                Target::Player(q) => {
                    if self.player(q).poison > 0 {
                        self.add_poison_by(q, 1, Some(p));
                    }
                    if self.player(q).energy > 0 && !self.player_cant_get_counters(q) {
                        let n = self.counters_to_player(Some(p), q, 1, true);
                        if n > 0 {
                            self.player_mut(q).energy += n;
                            self.bump();
                            self.emit(Event::Acted {
                                player: q,
                                obj: None,
                                action: crate::card::KeywordAction::GetEnergy,
                                n,
                            });
                        }
                    }
                }
            }
        }
    }

    /// The creature `id` explores (CR 701.44).
    /// Clash with an opponent (CR 701.23): `p` and an opponent each reveal
    /// the top card of their library, then each, starting with the active
    /// player (CR 101.4), puts theirs on the top or bottom. `p` wins if
    /// their card's mana value is greater than the opponent's (or the
    /// opponent revealed nothing, CR 701.23b, c).
    pub(super) fn clash(&mut self, p: PlayerId) -> bool {
        let mut opp = self.next_player(p);
        while opp != p && self.player(opp).lost.is_some() {
            opp = self.next_player(opp);
        }
        let mut revealed: SmallVec<[(PlayerId, ObjId, u32); 2]> = SmallVec::new();
        for who in [p, opp] {
            if who == p && !revealed.is_empty() {
                continue;
            }
            if let Some(top) = self.player(who).library.last().copied() {
                let def = self.objects[top].def;
                self.emit(Event::Revealed { obj: top, def });
                revealed.push((who, top, self.mana_value(&self.objects[top])));
            }
        }
        let mine = revealed.iter().find(|r| r.0 == p).map(|r| r.2);
        let theirs = revealed.iter().find(|r| r.0 != p).map(|r| r.2);
        let won = match (mine, theirs) {
            (Some(m), Some(t)) => m > t,
            (Some(_), None) => opp != p,
            (None, _) => false,
        };
        // "Whenever you clash" (CR 701.23): both players clash; each won
        // if their card's mana value was higher.
        let theirs_won = match (mine, theirs) {
            (Some(m), Some(t)) => t > m,
            (None, Some(_)) => true,
            _ => false,
        };
        revealed.sort_by_key(|r| r.0 != self.active_player);
        for (who, card, _) in revealed {
            let def = self.objects[card].def;
            let top = self.choose_mid(
                who,
                DecisionKind::TopOrBottom { def },
                vec![Choice::Accept, Choice::Decline],
            ) == 0;
            if !top {
                let lib = &mut self.player_mut(who).library;
                if let Some(i) = lib.iter().position(|c| *c == card) {
                    let c = lib.remove(i);
                    lib.insert(0, c);
                }
            }
        }
        // CR 701.23d: abilities that trigger on clashing trigger after it.
        for (who, w) in [(p, won), (opp, theirs_won)] {
            self.emit(Event::Acted {
                player: who,
                obj: None,
                action: crate::card::KeywordAction::Clash,
                n: u32::from(w),
            });
            if w {
                self.emit(Event::Acted {
                    player: who,
                    obj: None,
                    action: crate::card::KeywordAction::ClashWon,
                    n: 1,
                });
            }
            // No opponent to clash with: only the controller clashed.
            if opp == p {
                break;
            }
        }
        won
    }

    /// CR 701.63a: `id` endures `n`: its controller chooses `n` +1/+1
    /// counters on it (`choose "1"`) or an `n`/`n` white Spirit token
    /// (`choose "2"`). One that has left the battlefield gets no
    /// counters; its last controller creates the token. Endure 0 does
    /// nothing (CR 701.63b).
    #[cold]
    #[inline(never)]
    fn endure(&mut self, ctx: &mut EffectCtx, id: ObjId, n: u32, token: crate::card::CardRef) {
        if n == 0 {
            return;
        }
        let here = self
            .objects
            .get(id)
            .filter(|o| o.zone == Zone::Battlefield)
            .map(|o| o.controller);
        let Some(p) = here.or_else(|| self.lki.get(&id).map(|l| l.object.controller)) else {
            return;
        };
        let def = self
            .objects
            .get(ctx.source)
            .or_else(|| self.lki.get(&ctx.source).map(|l| &l.object))
            .map_or(token, |o| o.def);
        let counters = here.is_some()
            && self.choose_mid(
                p,
                DecisionKind::ChooseOption { def },
                vec![Choice::Mode(0), Choice::Mode(1)],
            ) == 0;
        if counters {
            self.add_counters(id, CounterKind::PlusOnePlusOne, n);
            return;
        }
        // CR 614.1a: token-creation replacement effects apply.
        for (d, k) in self.tokens_to_create(p, token, 1) {
            for _ in 0..k {
                let new = self.create_token_with(d, p, false);
                // An X/X Spirit: the 0/0 made that size.
                if d == token
                    && self.objects.contains_key(new)
                    && self
                        .pool
                        .get(token)
                        .printed
                        .is_some_and(|c| u32::try_from(c.power).ok() != Some(n))
                {
                    let size = i32::try_from(n).unwrap_or(i32::MAX);
                    self.effect_on(
                        ctx,
                        new,
                        smallvec::smallvec![Modification::SetPt {
                            power: PtValue::Fixed(size),
                            toughness: PtValue::Fixed(size),
                        }],
                        Duration::Permanent,
                    );
                }
                ctx.created = Some(new);
            }
        }
    }

    /// Whether the card revealed was a land card ("explores a land card").
    fn explore(&mut self, ctx: &EffectCtx, id: ObjId) -> bool {
        self.before_connive_or_explore(id, true);
        let Some(o) = self.objects.get(id) else {
            return false;
        };
        let p = o.controller;
        let Some(top) = self.player(p).library.last().copied() else {
            // CR 701.44b: nothing revealed is a nonland card.
            self.add_counters(id, CounterKind::PlusOnePlusOne, 1);
            return false;
        };
        let land = self.pool.get(self.objects[top].def).is_land();
        let top_def = self.objects[top].def;
        self.emit(Event::Revealed {
            obj: top,
            def: top_def,
        });
        if land {
            // The revealed land is known in its new hand too.
            let new = self.move_object(top, Zone::Hand, false);
            if let Some(o) = self.objects.get_mut(new)
                && o.zone == Zone::Hand
            {
                o.revealed = u8::MAX;
            }
            return true;
        }
        self.add_counters(id, CounterKind::PlusOnePlusOne, 1);
        // A nonland card left on top stays known there (CR 701.20).
        self.objects[top].revealed = u8::MAX;
        let def = self.objects[top].def;
        let k = self.choose_mid(
            p,
            DecisionKind::YouMay { def },
            vec![Choice::Accept, Choice::Decline],
        );
        if k == 0
            && self
                .objects
                .get(top)
                .is_some_and(|o| o.zone == Zone::Library)
        {
            self.move_object(top, Zone::Graveyard, false);
        }
        let _ = ctx;
        false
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
        if srcs.len() > 1 {
            for id in srcs {
                if !dest.contains(&id) {
                    self.move_counters_from(ctx, Some(id), &dest, kind, count, from);
                }
            }
            return;
        }
        let src = srcs.first().copied();
        self.move_counters_from(ctx, src, &dest, kind, count, from);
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
            None if from == Recipient::Source => match self.lki.get(&ctx.source) {
                Some(l) => l.object.counters.clone(),
                None => return,
            },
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

    /// Reveal a card where it is in a library (CR 701.20): every player
    /// knows it until it moves or the library is shuffled
    /// (`GameObject::revealed`, kept by `determinize`).
    /// `Effect::DigSplit`: the top `count` cards of a library, one to each
    /// pile in turn, then the rest.
    #[allow(clippy::too_many_arguments)]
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
        // Cards kept on top go back last, so they end up on top.
        let mut on_top: Vec<ObjId> = Vec::new();
        let put = |s: &mut Self, id: ObjId, d: SplitDest, on_top: &mut Vec<ObjId>| match d {
            SplitDest::Hand => {
                s.move_object(id, Zone::Hand, false);
            }
            SplitDest::Graveyard => {
                s.move_object(id, Zone::Graveyard, false);
            }
            SplitDest::Bottom => {
                s.move_object(id, Zone::Library, false);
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

    /// `Effect::Piles` (CR 700.3): the separator puts cards in the first
    /// pile one at a time (`choose "X"`, then `choose done` in a scenario;
    /// the rest make the second pile), then the chooser picks a pile
    /// (`choose "1"` or `"2"`): it goes to the controller's hand, the
    /// other to their graveyard, or as `form` says (`PileForm`).
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)] // one pile form after another
    fn piles(
        &mut self,
        form: crate::card::PileForm,
        ctx: &mut EffectCtx,
        count: crate::card::Num,
        reveal: bool,
        face_down: bool,
        separator: Option<crate::card::Recipient>,
        opponent_chooses: bool,
    ) {
        use crate::card::PileForm;
        let shown = |pairs: &[(ObjId, ObjId)], id: ObjId| {
            pairs.iter().find(|(a, _)| *a == id).map_or(id, |(_, s)| *s)
        };
        let me = ctx.controller;
        let separator = match separator {
            None => me,
            Some(r) => match self.recipients(ctx, r).first() {
                Some(Target::Player(p)) => *p,
                _ => return,
            },
        };
        let n = self.eval_num(count, ctx) as usize;
        let top = |st: &Self, n: usize| -> Vec<ObjId> {
            st.player(me)
                .library
                .iter()
                .rev()
                .take(n)
                .copied()
                .collect()
        };
        // Each card the resolution moved is shown in a decision as the
        // object it was before (it existed before the resolution began):
        // (object, shown).
        let mut shown_as: Vec<(ObjId, ObjId)> = Vec::new();
        let mut cards: Vec<ObjId> = match form {
            // "those cards": what the resolution exiled, still in exile.
            PileForm::ExiledToBattlefield => {
                shown_as = self.this_way.as_ref().map_or_else(Vec::new, |log| {
                    log.moved
                        .iter()
                        .filter(|m| m.is(crate::card::ThisWay::Exiled))
                        .map(|m| (m.new, m.old))
                        .filter(|(id, _)| {
                            self.objects.get(*id).is_some_and(|o| o.zone == Zone::Exile)
                        })
                        .collect()
                });
                shown_as.iter().map(|(id, _)| *id).collect()
            }
            PileForm::TwoFaceDown => top(self, n.saturating_mul(2)),
            _ => top(self, n),
        };
        // "Exile the top five cards of your library" (the exiled cards are
        // new objects, CR 400.7); the two face-down piles are exiled face
        // down, their controller looking at them (CR 406.3).
        if matches!(form, PileForm::TwoFaceDown | PileForm::PlayFree) {
            let moved: Vec<(ObjId, ObjId)> = cards
                .into_iter()
                .map(|id| (self.move_object(id, Zone::Exile, false), id))
                .collect();
            shown_as = moved
                .into_iter()
                .filter(|(id, _)| self.objects.get(*id).is_some_and(|o| o.zone == Zone::Exile))
                .collect();
            cards = shown_as.iter().map(|(id, _)| *id).collect();
            if form == PileForm::TwoFaceDown {
                for id in &cards {
                    self.turn_face_down_in_exile(*id, crate::card::ExileFace::Look, me);
                }
            }
        }
        let (first, second) = if form == PileForm::TwoFaceDown {
            // The first three exiled are one pile, the next three the other;
            // their controller turns a pile of their choice face up.
            let second = cards.split_off(n.min(cards.len()));
            let def = self.source_def(ctx);
            let k = self.choose_mid(
                me,
                DecisionKind::ChooseOption { def },
                vec![Choice::Mode(0), Choice::Mode(1)],
            );
            let up = if k == 0 { &cards } else { &second };
            for id in up.clone() {
                if let Some(o) = self.objects.get_mut(id) {
                    o.marks &= !crate::state::OBJ_FACE_DOWN_EXILE;
                }
                self.reveal_in_library(id);
            }
            (cards, second)
        } else {
            // The separator looks at them (CR 700.3: a pile is known to the
            // player who made it).
            // Cards exiled face up are seen by every player (CR 406.3).
            let public =
                reveal || matches!(form, PileForm::ExiledToBattlefield | PileForm::PlayFree);
            let bits = 1u8 << separator.index().min(7);
            for id in &cards {
                if public {
                    self.reveal_in_library(*id);
                } else {
                    self.objects[*id].revealed |= bits;
                }
            }
            let mut first: Vec<ObjId> = Vec::new();
            let mut second = cards;
            while !second.is_empty() {
                let mut options: Vec<Choice> = second
                    .iter()
                    .map(|id| Choice::Target(Target::Object(shown(&shown_as, *id))))
                    .collect();
                options.push(Choice::Done);
                let k = self.choose_mid(separator, DecisionKind::ChooseCard, options);
                match second.get(k).copied() {
                    Some(id) => {
                        second.retain(|c| *c != id);
                        first.push(id);
                    }
                    None => break,
                }
            }
            // "a face-down pile and a face-up pile": the second pile is
            // revealed to every player.
            if face_down && !reveal {
                for id in &second {
                    self.reveal_in_library(*id);
                }
            }
            (first, second)
        };
        let chooser = if opponent_chooses {
            self.opponent(me)
        } else {
            me
        };
        let def = self.source_def(ctx);
        let k = self.choose_mid(
            chooser,
            DecisionKind::ChooseOption { def },
            vec![Choice::Mode(0), Choice::Mode(1)],
        );
        let (chosen, rest) = if k == 0 {
            (first, second)
        } else {
            (second, first)
        };
        match form {
            PileForm::HandGraveyard | PileForm::TwoFaceDown => {
                for id in chosen {
                    self.move_object(id, Zone::Hand, false);
                }
                for id in rest {
                    self.move_object(id, Zone::Graveyard, false);
                }
            }
            // "Put a card from the chosen pile into your hand, then put all
            // other cards revealed this way on the bottom of your library
            // in any order."
            PileForm::OneToHandRestBottom => {
                let mut others = rest;
                if !chosen.is_empty() {
                    let options: Vec<Choice> = chosen
                        .iter()
                        .map(|id| Choice::Target(Target::Object(*id)))
                        .collect();
                    let k = if chosen.len() == 1 {
                        0
                    } else {
                        self.choose_mid(me, DecisionKind::ChooseCard, options)
                    };
                    let pick = chosen[k.min(chosen.len() - 1)];
                    others.extend(chosen.iter().copied().filter(|id| *id != pick));
                    self.move_object(pick, Zone::Hand, false);
                }
                self.put_on_bottom_in_order(me, others);
            }
            PileForm::HandBottom => {
                for id in chosen {
                    self.move_object(id, Zone::Hand, false);
                }
                self.put_on_bottom_in_order(me, rest);
            }
            // "onto the battlefield under your control and the rest into
            // their owners' graveyards".
            PileForm::ExiledToBattlefield => {
                for id in chosen {
                    self.put_onto_battlefield(id, me);
                }
                for id in rest {
                    self.move_object(id, Zone::Graveyard, false);
                }
            }
            // "You may play lands and cast spells from one of those piles
            // ... without paying its mana cost": cast as the effect
            // finishes (CR 608.2g); a land on the controller's turn with a
            // land play left (CR 305.1).
            PileForm::PlayFree => {
                for card in chosen {
                    let Some(o) = self.objects.get(card) else {
                        continue;
                    };
                    if o.zone != Zone::Exile {
                        continue;
                    }
                    if self.pool.get(o.def).is_land() {
                        if self.active_player != me || !self.may_play_another_land(me) {
                            continue;
                        }
                        let k = self.choose_mid(
                            me,
                            DecisionKind::CastFromExile {
                                card: shown(&shown_as, card),
                            },
                            vec![Choice::Accept, Choice::Decline],
                        );
                        if k == 0 {
                            let from = self.objects[card].zone;
                            let new = self.put_onto_battlefield(card, me);
                            self.land_played(me, new, from);
                        }
                    } else {
                        let s = shown(&shown_as, card);
                        self.offer_exile_cast_shown(card, AltCast::Free, me, s);
                    }
                }
            }
        }
    }

    /// Put `cards` on the bottom of `p`'s library "in any order": `p`
    /// picks each next card to go under the ones before.
    fn put_on_bottom_in_order(&mut self, p: PlayerId, mut cards: Vec<ObjId>) {
        while !cards.is_empty() {
            let k = if cards.len() == 1 {
                0
            } else {
                let options: Vec<Choice> = cards
                    .iter()
                    .map(|id| Choice::Target(Target::Object(*id)))
                    .collect();
                self.choose_mid(p, DecisionKind::ChooseCard, options)
            };
            let id = cards.remove(k.min(cards.len() - 1));
            let new = self.move_object(id, Zone::Library, false);
            // The player who ordered them knows them there.
            if let Some(o) = self.objects.get_mut(new)
                && o.zone == Zone::Library
            {
                o.revealed |= 1 << p.index().min(7);
            }
        }
    }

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
        };
        let mut cards = cards;
        if random {
            rand::seq::SliceRandom::shuffle(cards.as_mut_slice(), &mut self.rng);
        }
        let mut last = None;
        for id in cards {
            let Some(o) = self.objects.get(id) else {
                continue;
            };
            // "it" may be a card the previous effect moved elsewhere
            // ("Draw a card and reveal it"); revealed cards move only from
            // their library.
            if !matches!(
                what,
                CardSet::It | CardSet::ItUnlessCast | CardSet::RestOfExiled | CardSet::OtherExiled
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
                    if let Some(h) = host
                        && self
                            .objects
                            .get(new)
                            .is_some_and(|o| o.zone == Zone::Battlefield)
                        && self.objects.contains_key(h)
                    {
                        self.objects[new].attached_to = Some(h);
                        self.cbump();
                    }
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
                let v = self.eval_num(b.n, ctx);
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
        } else {
            let Some(Target::Object(id)) = ctx.targets.get(usize::from(n)).copied() else {
                return false;
            };
            id
        };
        // "If that creature was cast for its warp cost": the permanent
        // still on the battlefield, kept how it was cast.
        if filter.status.warped
            && !self.objects.get(id).is_some_and(|o| {
                o.zone == Zone::Battlefield && o.alt == crate::state::AltCast::Warp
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
        // "If it was dealt damage this turn": the damage marked on it, as
        // it last existed if it has left (CR 608.2h).
        if filter.damaged {
            let damaged = |o: &crate::state::GameObject| o.damage > 0 || o.deathtouch_damage;
            let on_battlefield = self
                .objects
                .get(id)
                .is_some_and(|o| o.zone == Zone::Battlefield);
            let was = if on_battlefield {
                damaged(&self.objects[id])
            } else {
                self.lki.get(&id).is_some_and(|l| damaged(&l.object))
            };
            if !was {
                return false;
            }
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
            if !cmp.holds(self.mana_value(obj), u32::from(k)) {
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
            more.extend(self.planeswalkers_of(q).map(Target::Object));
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
        !mana.has_x()
            && (*life == 0 || self.payable_life(p) >= i32::try_from(*life).unwrap_or(i32::MAX))
            && self.can_pay(p, &mana.requirements(0))
    }

    /// Apply a resolving object's effects in order. For a "both" mode
    /// (CR 700.2), the second mode's effects see their own targets.
    pub(super) fn apply_effects(
        &mut self,
        ctx: &mut EffectCtx,
        effects: &[Effect],
        splits: &[(usize, usize)],
    ) {
        // "deals 2 damage to any target and 1 damage to another target"
        // (Arc Trail): damage instructions in a row are dealt at once, one
        // life gain for a lifelink source (CR 120.3f).
        let deals = |e: &Effect| {
            matches!(
                e,
                Effect::DealDamage { .. }
                    | Effect::DealDamageDivided { .. }
                    | Effect::DealDamageEvenly { .. }
            )
        };
        let mut run: Option<bool> = None;
        // "Return target creature card ... to the battlefield. That creature
        // is a black Zombie in addition to its other colors and types": the
        // second part applies as the permanent enters (CR 611.2e), so its
        // enters event waits for it (`GameState::held_enters`).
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
        for (i, effect) in effects.iter().enumerate() {
            if held.is_none() && enters_as(i) {
                held = Some((self.held_enters.is_some(), self.held_keep));
                if !self.held_keep {
                    self.release_enters();
                }
                if self.held_enters.is_none() {
                    self.held_enters = Some(Vec::new());
                }
                self.held_keep = true;
            }
            if !deals(effect) {
                if let Some(began) = run.take() {
                    self.end_simultaneous_damage(began);
                    self.damage_run = false;
                }
            } else if run.is_none() && effects.get(i + 1).is_some_and(deals) {
                run = Some(self.begin_simultaneous_damage());
                self.damage_from = self.next_timestamp;
                self.damage_run = true;
            }
            // A spree mode's third part sees the targets from its own
            // start (CR 702.172a).
            match splits.iter().rev().find(|(e, _)| i >= *e).copied() {
                Some((_, t)) => {
                    let mut second = EffectCtx {
                        source: ctx.source,
                        controller: ctx.controller,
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
                        chosen: ctx.chosen,
                        couldnt: ctx.couldnt,
                        created_tokens: std::mem::take(&mut ctx.created_tokens),
                        counts: ctx.counts,
                        echo_free: false,
                        source_left: false,
                    };
                    self.apply_effect(&mut second, effect);
                    ctx.created = second.created;
                    ctx.created_tokens = second.created_tokens;
                    ctx.revealed = second.revealed;
                    ctx.did = second.did;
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
        }
        if let Some(began) = run {
            self.end_simultaneous_damage(began);
            self.damage_run = false;
        }
    }

    /// Store a replacement or prevention effect until end of turn (CR 614.3,
    /// 615.3). One aimed at a spell's target is locked to that target
    /// (CR 611.2c) and is not created if the target became illegal.
    /// A regeneration shield on `id` until end of turn (CR 701.15): a
    /// stored replacement of its destruction, used once.
    fn regenerate(&mut self, ctx: &EffectCtx, id: ObjId) {
        let def = self
            .objects
            .get(ctx.source)
            .map(|o| o.def)
            .or_else(|| self.lki.get(&ctx.source).map(|l| l.object.def))
            .expect("a resolving spell or its last known information exists");
        let timestamp = self.tick();
        self.replacements.push(ReplacementEffect {
            next_batch: false,
            used_in: None,
            source: Some(ctx.source),
            def,
            controller: ctx.controller,
            timestamp,
            duration: Duration::UntilEndOfTurn,
            ability: crate::card::ReplacementAbility {
                replaces: Replaces::Destroy {
                    to: Affects::Target(0),
                },
                replacement: Replacement::Regenerate,
                then: Vec::new(),
                condition: None,
                joined: false,
                may: false,
            },
            target: Some(Target::Object(id)),
            remaining: 1,
            chosen: None,
            redirect: None,
            then_targets: Vec::new(),
        });
        self.bump();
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

    /// "Each player exiles all creature cards from their graveyard, then
    /// sacrifices all creatures they control, then puts all cards they
    /// exiled this way onto the battlefield." (Living End): every player
    /// takes each step, in turn order, before any player takes the next
    /// (CR 101.4); what each moved "this way" stays their own. The players
    /// take a step at once (CR 101.4): what they put onto the battlefield
    /// enters as one event (`GameState::held_enters`, CR 603.6a, 614.12),
    /// and what they sacrifice is chosen first and then leaves as one
    /// event (CR 603.10a: Blood Artist sees it all die, and a Kalitas
    /// sacrificed with them still exiles an opponent's creatures; its
    /// Zombies, made as they die, aren't sacrificed).
    #[cold]
    #[inline(never)]
    fn each_player_steps(&mut self, ctx: &mut EffectCtx, players: &[PlayerId], effects: &[Effect]) {
        // Each player's own "this way" record and the resolution's
        // per-player words ("the revealed card", "it", "if they do").
        struct Theirs {
            moved: Vec<crate::state::Moved>,
            revealed: Vec<ObjId>,
            created: Option<ObjId>,
            created_tokens: SmallVec<[ObjId; 2]>,
            did: bool,
        }
        let base: Vec<crate::state::Moved> = self
            .this_way
            .as_ref()
            .map_or_else(Vec::new, |l| l.moved.clone());
        let n = base.len();
        let mut theirs: Vec<Theirs> = players
            .iter()
            .map(|_| Theirs {
                moved: base.clone(),
                revealed: ctx.revealed.clone(),
                created: ctx.created,
                created_tokens: ctx.created_tokens.clone(),
                did: ctx.did,
            })
            .collect();
        let swap = |st: &mut Self, ctx: &mut EffectCtx, t: &mut Theirs| {
            if let Some(l) = &mut st.this_way {
                std::mem::swap(&mut l.moved, &mut t.moved);
            }
            std::mem::swap(&mut ctx.revealed, &mut t.revealed);
            std::mem::swap(&mut ctx.created, &mut t.created);
            std::mem::swap(&mut ctx.created_tokens, &mut t.created_tokens);
            std::mem::swap(&mut ctx.did, &mut t.did);
        };
        let keep = self.held_keep;
        for e in effects {
            // The step before has happened.
            if !keep {
                self.release_enters();
            }
            self.held_keep = true;
            if let Effect::Sacrifice { what } = e {
                let mut chosen: SmallVec<[SmallVec<[Target; 2]>; 4]> = SmallVec::new();
                for (i, p) in players.iter().enumerate() {
                    ctx.controller = *p;
                    swap(self, ctx, &mut theirs[i]);
                    chosen.push(self.sacrificed_by(ctx, *what));
                    swap(self, ctx, &mut theirs[i]);
                }
                self.batch_from = self.next_timestamp;
                let together = self.begin_together(chosen.iter().map(SmallVec::len).sum());
                for (i, p) in players.iter().enumerate() {
                    ctx.controller = *p;
                    swap(self, ctx, &mut theirs[i]);
                    for t in &chosen[i] {
                        if let Target::Object(id) = *t
                            && self
                                .objects
                                .get(id)
                                .is_some_and(|o| o.zone == Zone::Battlefield)
                        {
                            self.sacrifice(id);
                        }
                    }
                    swap(self, ctx, &mut theirs[i]);
                }
                self.end_together(together);
            } else {
                for (i, p) in players.iter().enumerate() {
                    ctx.controller = *p;
                    swap(self, ctx, &mut theirs[i]);
                    self.apply_effect(ctx, e);
                    swap(self, ctx, &mut theirs[i]);
                }
            }
            self.held_keep = keep;
        }
        if !keep {
            self.release_enters();
        }
        if let Some(last) = theirs.last_mut() {
            ctx.revealed = std::mem::take(&mut last.revealed);
            ctx.created = last.created;
            ctx.created_tokens = std::mem::take(&mut last.created_tokens);
            ctx.did = last.did;
        }
        if let Some(l) = &mut self.this_way {
            let mut all = base;
            for t in theirs {
                all.extend(t.moved.into_iter().skip(n));
            }
            l.moved = all;
        }
    }

    #[allow(clippy::too_many_lines)] // one case per way an effect is locked
    fn create_replacement(&mut self, ctx: &EffectCtx, r: &crate::card::ReplacementAbility) {
        // A group of targets: one effect per still-legal target, locked to
        // it, a divided shield holding that target's share (CR 601.2d).
        if let Replaces::Damage {
            to: Affects::Targets(first, count),
            ..
        }
        | Replaces::Damage {
            from: Some(Affects::Targets(first, count)),
            ..
        } = r.replaces
        {
            let first = usize::from(first);
            let end = ctx
                .targets
                .len()
                .min(first.saturating_add(usize::from(count)));
            for i in first..end {
                if !ctx.legal.get(i).copied().unwrap_or(false) {
                    continue;
                }
                let share = if count == u8::MAX && !ctx.division.is_empty() {
                    let n = ctx.division.get(i - first).copied().unwrap_or(0);
                    if n == 0 {
                        continue;
                    }
                    Some(n)
                } else {
                    None
                };
                self.store_replacement(ctx, r, Some(ctx.targets[i]), share);
            }
            return;
        }
        // "Prevent the next 1 damage that would be dealt to each creature
        // you control this turn." (Samite Censer-Bearer): a shield for each
        // permanent the group holds as it resolves, locked to it (CR
        // 615.7, 611.2c), not one shared by all of them. ("... to you
        // and/or permanents you control", Divine Deflection, is one.)
        if let Replaces::Damage {
            from: None,
            to: Affects::Objects(f),
            combat,
        } = &r.replaces
            && matches!(r.replacement, Replacement::PreventNext(_))
            && !f.enchanted
            && r.then.is_empty()
        {
            let locked: Vec<ObjId> = self
                .battlefield
                .iter()
                .copied()
                .filter(|id| self.filter_matches(f, *id, ctx.source, ctx.controller))
                .collect();
            let each = crate::card::ReplacementAbility {
                replaces: Replaces::Damage {
                    from: None,
                    to: Affects::Target(0),
                    combat: *combat,
                },
                ..r.clone()
            };
            for id in locked {
                self.store_replacement(ctx, &each, Some(Target::Object(id)), None);
            }
            return;
        }
        // "Prevent the next 1 damage that would be dealt to target creature
        // and each other creature that shares a color with it this turn."
        // (Wojek Apothecary): a shield for the target and one for each
        // object of the group as it resolves, each locked to it (CR 615.7,
        // 611.2c).
        if let Replaces::Damage {
            to: Affects::TargetAndGroup(t, g),
            ..
        } = r.replaces
        {
            for x in self.recipients(ctx, crate::card::Recipient::TargetAndGroup(t, g)) {
                self.store_replacement(ctx, r, Some(x), None);
            }
            return;
        }
        // "Prevent the next 1 damage that would be dealt to each creature
        // and each player this turn." (Kitsune Palliator): a shield for
        // each player, locked to them.
        if let Replaces::Damage {
            from: None,
            to: Affects::Players(who),
            combat,
        } = &r.replaces
            && matches!(r.replacement, Replacement::PreventNext(_))
            && r.then.is_empty()
        {
            let each = crate::card::ReplacementAbility {
                replaces: Replaces::Damage {
                    from: None,
                    to: Affects::Target(0),
                    combat: *combat,
                },
                ..r.clone()
            };
            let players: Vec<_> = self
                .players_in_game()
                .filter(|p| match who {
                    crate::card::Who::Any => true,
                    crate::card::Who::You => *p == ctx.controller,
                    crate::card::Who::Opponents => *p != ctx.controller,
                })
                .collect();
            for p in players {
                self.store_replacement(ctx, &each, Some(Target::Player(p)), None);
            }
            return;
        }
        // "If a creature dealt damage this way would die this turn" (CR
        // 608.2c): one effect locked to each permanent dealt damage so far.
        if let Replaces::Dies {
            to: Affects::DamagedThisWay | Affects::PermanentsDamagedThisWay,
        } = r.replaces
        {
            let damaged = self
                .this_way
                .as_ref()
                .map_or_else(Vec::new, |log| log.damaged.clone());
            for id in damaged {
                self.store_replacement(ctx, r, Some(Target::Object(id)), None);
            }
            return;
        }
        // "until your next turn, if a source would deal damage to that
        // player or a permanent that player controls" (Lightning, Army of
        // One): locked to the triggering player.
        if let Replaces::Damage {
            to: Affects::TriggerPlayerAnd,
            ..
        } = r.replaces
        {
            if let Some(p) = ctx.trigger_player {
                self.store_replacement(ctx, r, Some(Target::Player(p)), None);
            }
            return;
        }
        // The one target the effect is locked to (CR 608.2b: an illegal
        // target means that part of the spell does nothing).
        let target = match &r.replaces {
            Replaces::Damage {
                to: Affects::Target(i),
                ..
            }
            | Replaces::Damage {
                from: Some(Affects::Target(i) | Affects::OtherThanTarget(_, i)),
                ..
            }
            | Replaces::DamageToAndBy {
                what: Affects::Target(i),
                ..
            }
            | Replaces::Dies {
                to: Affects::Target(i),
            } => {
                if !ctx.legal.get(*i).copied().unwrap_or(false) {
                    return;
                }
                ctx.targets.get(*i).copied()
            }
            // "Until end of turn, if target player would draw a card"
            // (Plagiarize).
            Replaces::Draw {
                target: Some(i), ..
            } => {
                let i = usize::from(*i);
                if !ctx.legal.get(i).copied().unwrap_or(false) {
                    return;
                }
                ctx.targets.get(i).copied()
            }
            _ => None,
        };
        self.store_replacement(ctx, r, target, None);
    }

    /// Store `r` until end of turn, locked to `target`; `share` is a
    /// divided shield's part (CR 601.2d).
    fn store_replacement(
        &mut self,
        ctx: &EffectCtx,
        r: &crate::card::ReplacementAbility,
        target: Option<Target>,
        share: Option<u32>,
    ) {
        // CR 614.9 and 608.2b: a redirection to a target that became
        // illegal does nothing.
        let redirect = match r.replacement {
            Replacement::Redirect {
                to: crate::card::RedirectTo::Target(i),
                ..
            } => {
                if !ctx.legal.get(i).copied().unwrap_or(false) {
                    return;
                }
                ctx.targets.get(i).copied()
            }
            // "Choose a creature or planeswalker you control." (Gideon's
            // Sacrifice): with none, the effect does nothing.
            Replacement::Redirect {
                to: crate::card::RedirectTo::ChosenCreatureOrPlaneswalker,
                ..
            } => match self.choose_own_creature_or_planeswalker(ctx) {
                Some(id) => Some(Target::Object(id)),
                None => return,
            },
            _ => None,
        };
        // CR 609.7a: a source of the controller's choice is chosen as the
        // effect is created.
        let chosen = match &r.replaces {
            Replaces::Damage {
                from: Some(Affects::Chosen(f)),
                ..
            } => match self.choose_damage_source(ctx, f) {
                Some(id) => Some(id),
                None => return,
            },
            _ => None,
        };
        let remaining = match r.replacement {
            Replacement::PreventNext(n) => self.eval_num(n, ctx),
            Replacement::Redirect {
                next: Some(crate::card::REDIRECT_NEXT_X),
                ..
            } => ctx.x,
            Replacement::Redirect { next: Some(n), .. } => n,
            Replacement::PreventNextTime | Replacement::DestroyNextTime => 1,
            _ => 0,
        };
        let remaining = share.unwrap_or(remaining);
        let def = self
            .objects
            .get(ctx.source)
            .map(|o| o.def)
            .or_else(|| self.lki.get(&ctx.source).map(|l| l.object.def))
            .expect("a resolving spell or its last known information exists");
        let timestamp = self.tick();
        let duration = self.lasting_or(Duration::UntilEndOfTurn, ctx, ctx.source);
        // "Prevent all damage that sources of the color of your choice
        // would deal this turn" (Prismatic Strands): the color chosen as
        // the spell resolved (CR 608.2d), locked into the effect.
        let mut ability = r.clone();
        // "{X}, {T}: If a source you control would deal noncombat damage
        // ... this turn, it deals that much damage plus X instead." (Taii
        // Wakeen): X as the ability resolved.
        if ability.replacement == Replacement::PlusCount(crate::card::Num::X) {
            ability.replacement = Replacement::PlusN {
                n: ctx.x,
                to_that: false,
            };
        }
        if ctx.chosen != crate::state::Chosen::None {
            ability.replaces.fill_chosen(ctx.chosen, &self.pool);
        }
        // "If damage is prevented this way, Divine Deflection deals that
        // much damage to any target." (CR 615.5): the targets chosen as
        // the spell was cast, for the effects that follow.
        // "Prevent the next X damage that would be dealt to target creature
        // this turn. If damage is prevented this way, Acolyte's Reward
        // deals that much damage to any target.": a shield locked to its
        // first target keeps the others too.
        let single = matches!(
            ability.replaces,
            Replaces::Damage {
                to: Affects::Target(_),
                ..
            }
        );
        let then_targets = if (target.is_none() || single) && !r.then.is_empty() {
            ctx.targets
                .iter()
                .enumerate()
                .map(|(i, t)| (*t, ctx.legal.get(i).copied().unwrap_or(false)))
                .collect()
        } else {
            Vec::new()
        };
        self.replacements.push(ReplacementEffect {
            next_batch: false,
            used_in: None,
            source: Some(ctx.source),
            def,
            controller: ctx.controller,
            timestamp,
            duration,
            ability,
            target,
            remaining,
            chosen,
            redirect,
            then_targets,
        });
        self.bump();
    }

    /// The controller chooses a creature or planeswalker they control (not
    /// a target): `None` if they control none.
    fn choose_own_creature_or_planeswalker(&mut self, ctx: &EffectCtx) -> Option<ObjId> {
        let cands: Vec<ObjId> = self
            .battlefield
            .iter()
            .copied()
            .filter(|id| {
                self.objects[*id].controller == ctx.controller
                    && self
                        .characteristics(*id)
                        .is_some_and(|c| c.is_creature() || c.is_planeswalker())
            })
            .collect();
        match cands.len() {
            0 => None,
            1 => Some(cands[0]),
            _ => {
                let options: Vec<Choice> = cands.iter().map(|id| Choice::Sacrifice(*id)).collect();
                let k = self.choose_mid(ctx.controller, DecisionKind::ChooseCard, options);
                cands.get(k).copied()
            }
        }
    }

    /// CR 609.7a: the controller chooses a source of damage matching `f`:
    /// a permanent or a spell on the stack. `None` if there is none.
    fn choose_damage_source(
        &mut self,
        ctx: &EffectCtx,
        f: &crate::card::ObjFilter,
    ) -> Option<ObjId> {
        let f = self.chosen_filter(f, ctx);
        let spells = self
            .stack
            .iter()
            .copied()
            .filter(|id| self.objects.get(*id).is_some_and(|o| o.ability.is_none()));
        let cands: Vec<ObjId> = self
            .battlefield
            .iter()
            .copied()
            .chain(spells)
            .filter(|id| {
                let Some(o) = self.objects.get(*id) else {
                    return false;
                };
                self.characteristics(*id).is_some_and(|c| {
                    f.matches(
                        *id,
                        o.controller,
                        &c,
                        Some(ctx.source),
                        Some(ctx.controller),
                    )
                })
            })
            .collect();
        match cands.len() {
            0 => None,
            1 => Some(cands[0]),
            _ => {
                // Offered like other objects an effect acts on as it
                // resolves: a permanent, or a card (a spell on the stack).
                let options: Vec<Choice> = cands
                    .iter()
                    .map(|id| match self.objects[*id].zone {
                        Zone::Battlefield => Choice::Sacrifice(*id),
                        _ => Choice::Discard {
                            card: *id,
                            def: self.objects[*id].def,
                        },
                    })
                    .collect();
                let k = self.choose_mid(ctx.controller, DecisionKind::ChooseCard, options);
                cands.get(k).copied()
            }
        }
    }
}

/// What a resolving spell or ability knows while its effects apply.
pub(super) struct EffectCtx {
    /// The spell, or the ability's source (by the id it had when it
    /// triggered).
    pub source: ObjId,
    pub controller: PlayerId,
    pub targets: Vec<Target>,
    /// Per target of a variable group: the damage or counters the caster
    /// divided onto it (CR 601.2d); empty if nothing is divided.
    pub division: Vec<u32>,
    /// Per target: still legal on resolution (CR 608.2b).
    pub legal: Vec<bool>,
    pub trigger_obj: Option<ObjId>,
    pub trigger_player: Option<PlayerId>,
    /// The triggering event's amount, for "that much".
    pub trigger_amount: u32,
    /// `StackAbility::trigger_other`: "that Aura" of an Aura-attached
    /// trigger.
    pub trigger_other: Option<ObjId>,
    /// The object the most recent effect of this resolution created or
    /// moved (a token, an exiled card), for "sacrifice it" clauses that
    /// follow (`Recipient::CreatedObject`).
    pub created: Option<ObjId>,
    /// The tokens the most recent token-creating effect of this resolution
    /// created ("those tokens", `Recipient::CreatedTokens`).
    pub created_tokens: SmallVec<[ObjId; 2]>,
    /// The cards revealed this way, in the order revealed, still in their
    /// library ("Put all cards revealed this way into your hand",
    /// `Effect::RevealUntil`).
    pub revealed: Vec<ObjId>,
    /// X of the resolving spell (CR 107.3); 0 for abilities.
    pub x: u32,
    /// Whether the last optional action ("you may pay {1}") happened, for
    /// "If you do"; true until one is declined, so "if you do" after a
    /// mandatory action ("Sacrifice this creature. If you do, ...")
    /// follows it.
    pub did: bool,
    /// What the controller chose as this resolution went ("Choose a
    /// creature type.", CR 608.2d), for the filters and effects that refer
    /// to it later in the resolution.
    pub chosen: Chosen,
    /// Players who couldn't do what the last per-player effect asked
    /// ("each opponent discards a card. For each opponent who can't, you
    /// draw a card"): those with too few cards in hand to discard.
    pub couldnt: u32,
    /// The definition whose counts `Num::Count` indexes when not the
    /// source's: an ability another card granted it (Galuf's Final Act's
    /// "equal to its power"), or a spliced card.
    pub counts: Option<crate::card::CardRef>,
    /// An activated ability's source left its zone before the ability
    /// began to resolve (in response, or by its own cost): "this" is a
    /// new object the ability can't find (CR 400.7), so
    /// `Recipient::Source` doesn't follow it (w28-rules-15).
    pub source_left: bool,
    /// "You may pay {0} rather than pay the echo cost for permanents you
    /// control." (Thick-Skinned Goblin, CR 118.9): set as an echo
    /// trigger resolves for a controller with such a permanent, and the
    /// echo cost is then paid with nothing.
    pub echo_free: bool,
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
