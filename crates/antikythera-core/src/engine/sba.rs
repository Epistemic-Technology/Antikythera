//! State-based actions (CR 704) and the game-over check.

use std::collections::HashMap;

use smallvec::SmallVec;

use crate::card::{CardRef, CounterKind, Subtype, TargetSpec};
use crate::decision::{Choice, DecisionKind};
use crate::event::Event;
use crate::ids::{ObjId, PlayerId};
use crate::state::{Flow, GameResult, GameState, Lookback, LossReason, Zone};

impl GameState {
    /// CR 611.2b: end the effects whose duration is linked to an object
    /// that is no longer on the battlefield, tapped, or under the same
    /// control. Whether any ended.
    #[cold]
    #[inline(never)]
    pub(super) fn expire_linked(&mut self) -> bool {
        use crate::state::Duration;
        let holds = |st: &GameState, d: Duration| {
            let on = |id| st.objects.get(id).filter(|o| o.zone == Zone::Battlefield);
            match d {
                Duration::WhileOnBattlefield(id) => on(id).is_some(),
                Duration::WhileTapped(id) => on(id).is_some_and(|o| o.tapped),
                Duration::WhileControlled(id, p) => on(id).is_some_and(|o| o.controller == p),
                Duration::WhileTappedControlled(id, p) => {
                    on(id).is_some_and(|o| o.tapped && o.controller == p)
                }
                Duration::WhileCounter(id, k) => on(id).is_some_and(|o| o.counters(k) > 0),
                Duration::WhileAttached(aura, host) => {
                    on(aura).is_some_and(|o| o.attached_to == Some(host))
                }
                Duration::WhileEnchanted(id) => {
                    on(id).is_some()
                        && st.battlefield.iter().any(|a| {
                            st.objects[*a].attached_to == Some(id)
                                && st
                                    .characteristics(*a)
                                    .is_some_and(|c| c.has_subtype(crate::card::Subtype::AURA))
                        })
                }
                // "Until this card is cast from exile": over once it has
                // gone from exile to the stack (it may have resolved since
                // the last check); a card that left exile another way can
                // never be (CR 400.7), so the effect lasts (Masked
                // Bandits's ruling).
                Duration::WhileInExile(id) => {
                    st.objects.get(id).is_some_and(|o| o.zone == Zone::Exile)
                        || !st.lki.get(&id).and_then(|l| l.moved_to).is_some_and(|n| {
                            st.objects
                                .get(n)
                                .or_else(|| st.lki.get(&n).map(|l| &l.object))
                                .is_some_and(|o| o.zone == Zone::Stack)
                        })
                }
                _ => true,
            }
        };
        let before = self.effects.len() + self.replacements.len() + self.rules.len();
        let mut live = 0u32;
        let effects = std::mem::take(&mut self.effects);
        self.effects = effects
            .into_iter()
            .filter(|e| holds(self, e.duration))
            .inspect(|e| live += u32::from(e.duration.linked()))
            .collect();
        let replacements = std::mem::take(&mut self.replacements);
        self.replacements = replacements
            .into_iter()
            .filter(|e| holds(self, e.duration))
            .inspect(|e| live += u32::from(e.duration.linked()))
            .collect();
        let rules = std::mem::take(&mut self.rules);
        self.rules = rules
            .into_iter()
            .filter(|e| holds(self, e.duration))
            .inspect(|e| live += u32::from(e.duration.linked()))
            .collect();
        self.linked_durations = live;
        if self.effects.len() + self.replacements.len() + self.rules.len() == before {
            return false;
        }
        self.bump();
        self.cbump();
        true
    }

    /// CR 702.95e: unpair creatures no longer both creatures on the
    /// battlefield under one controller. Whether any pair broke.
    #[cold]
    #[inline(never)]
    fn unpair(&mut self) -> bool {
        let before = self.pairs.len();
        // Judged with the pairs still in place (the characteristics
        // depend on them).
        let kept: Vec<(ObjId, ObjId)> = self
            .pairs
            .iter()
            .copied()
            .filter(|&(a, b)| {
                let ok = |id: ObjId| {
                    self.objects
                        .get(id)
                        .is_some_and(|o| o.zone == Zone::Battlefield)
                        && self.characteristics(id).is_some_and(|c| c.is_creature())
                };
                ok(a) && ok(b) && self.objects[a].controller == self.objects[b].controller
            })
            .collect();
        self.pairs = kept;
        if self.pairs.len() == before {
            return false;
        }
        self.cbump();
        true
    }

    // ----- state-based actions and game end ------------------------------------------

    /// CR 704.3: perform all applicable state-based actions simultaneously,
    /// repeating until none apply. Returns whether any were performed.
    ///
    /// Skipped when nothing a state-based action looks at has changed
    /// (`sba_dirty`); in debug builds the skipped check runs anyway and
    /// must find nothing, which catches a change that forgot to mark it.
    /// A bestowed Aura stops being one (CR 702.103f): an enchantment
    /// creature again, attached to nothing.
    fn unbestow(&mut self, id: ObjId) {
        // The board counts follow the definition it has now.
        let (old_flags, old_legend) = {
            let o = &self.objects[id];
            (self.flags_of(o), self.pool.get(o.def).is_legendary())
        };
        self.count_sources(old_flags, old_legend, false);
        let o = &mut self.objects[id];
        o.def = o.card;
        let (flags, legend) = {
            let o = &self.objects[id];
            (self.flags_of(o), self.pool.get(o.def).is_legendary())
        };
        self.count_sources(flags, legend, true);
        let o = &mut self.objects[id];
        let was_attached = o.attached_to.take();
        self.cbump();
        if let Some(from) = was_attached {
            self.emit(Event::Unattached { obj: id, from });
        }
    }

    pub(super) fn sba_loop(&mut self) -> bool {
        // CR 309.6 waits on a room ability leaving the stack, which marks
        // nothing.
        if !self.sba_dirty && self.desig.dungeon != [None; 4] && self.dungeon_at_bottom() {
            self.sba_dirty = true;
        }
        if !self.sba_dirty {
            #[cfg(debug_assertions)]
            {
                let acted = self.sba_loop_inner();
                debug_assert!(
                    !acted,
                    "a state-based action applied after a change that did not mark sba_dirty"
                );
                self.sba_dirty = false;
                return acted;
            }
            #[cfg(not(debug_assertions))]
            return false;
        }
        let acted = self.sba_loop_inner();
        // The last pass found nothing, and nothing has changed since.
        self.sba_dirty = false;
        acted
    }

    /// `lose_instead` for a loss found by a check of state-based actions
    /// that also puts the creatures `dying` into graveyards (CR
    /// 704.5f-h). With Lich's Mirror's replacement, one of them `p` owns
    /// would be both shuffled away and put there, and Exquisite Archangel,
    /// if it is one, both exiled and put there: their rulings have the
    /// player choose (the replacement by default). What is to go to the
    /// graveyard is left for the check to put there.
    fn lose_instead_in_check(&mut self, p: PlayerId, dying: &[ObjId]) -> bool {
        let Some((source, kind)) = self.loss_replacement(p) else {
            return false;
        };
        let shuffles = kind == crate::card::PlayerStaticKind::ShuffleInsteadOfLosing;
        let def = self.objects[source].def;
        let mut spared: Vec<ObjId> = Vec::new();
        for &id in dying {
            let Some(o) = self.objects.get(id) else {
                continue;
            };
            let both = if shuffles { o.owner == p } else { id == source };
            if !both {
                continue;
            }
            let k = self.choose_mid(
                o.controller,
                DecisionKind::YouMay { def },
                vec![Choice::Accept, Choice::Decline],
            );
            if k == 1 {
                spared.push(id);
            }
        }
        self.lose_instead_sparing(p, source, kind, &spared);
        true
    }

    #[allow(clippy::too_many_lines)] // one block per state-based action
    fn sba_loop_inner(&mut self) -> bool {
        /// Passes of state-based actions in one check before the game is
        /// called a loop. A real cascade (each death ending an effect
        /// that kept another creature alive) is at most a pass per
        /// permanent.
        const MAX_SBA_PASSES: u32 = 10_000;
        let mut any = false;
        let mut passes = 0u32;
        loop {
            // What a cost or the pass before put there at once.
            if !self.bottomed.is_empty() {
                self.order_bottomed();
            }
            if !self.graved.is_empty() {
                self.order_graved();
            }
            // CR 704.3: each pass's actions happen at once, one event.
            self.batch_from = self.next_timestamp;
            self.batch_kind = 0;
            // Control-changing effects are continuous (CR 611.1); their
            // consequences are settled before anything else is checked.
            self.sync_control();
            if self.hands_may_be_revealed() {
                self.note_shown_hands();
            }
            let mut acted = false;
            // CR 611.2b: "for as long as ..." effects whose object left,
            // untapped, or changed control have ended.
            if self.linked_durations > 0 && self.expire_linked() {
                self.sync_control();
            }
            if self.top_play_sources > 0
                || !self.top_grants.is_empty()
                || !self.shared_tops.is_empty()
            {
                self.note_seen_tops();
            }
            if !self.phased_out.is_empty() {
                self.expire_phase_locks();
            }
            // Copy effects lasting while their source is there or attached
            // (Secret Invasion, Assimilation Aegis).
            if !self.temp_copies.is_empty() && self.expire_linked_copies() {
                acted = true;
            }
            // Metamorphic Alteration, before what it copies is judged.
            if !self.locked_copies.is_empty() && self.apply_locked_copies() {
                acted = true;
            }
            if self.combat.is_some() {
                self.drop_noncreatures_from_combat();
            }
            // CR 702.131b, 702.195a: counted before anything here leaves
            // (a tenth permanent the legend rule removes).
            if self.mark_sources > 0 && self.count_designations() {
                acted = true;
            }
            // CR 704.3: everything is judged on the game as the check
            // begins, then done as one event.
            // 704.5a, 704.5b, 704.5c
            let mut losing: Vec<(PlayerId, LossReason)> = Vec::new();
            for i in 0..self.num_players() {
                let p = PlayerId(u8::try_from(i).unwrap_or(0));
                let ps = self.player(p);
                if ps.lost.is_some()
                    || (ps.life <= 0 || ps.drew_from_empty_library || ps.poison >= 10)
                        && self.cant_lose(p)
                {
                    // CR 704.5b: only a draw since the last check counts;
                    // this one is spent while the player can't lose.
                    if ps.drew_from_empty_library && ps.lost.is_none() {
                        self.player_mut(p).drew_from_empty_library = false;
                    }
                    continue;
                }
                let reason = if ps.life <= 0 && !self.no_zero_life_loss(p) {
                    Some(LossReason::LifeZeroOrLess)
                } else if ps.drew_from_empty_library {
                    Some(LossReason::DrewFromEmptyLibrary)
                } else if ps.poison >= 10 {
                    Some(LossReason::Poison)
                } else {
                    None
                };
                losing.extend(reason.map(|r| (p, r)));
            }
            // CR 702.103f: a bestowed Aura whose permanent is gone is
            // already a creature when the rest is judged (a creature that
            // counts creatures, Crusader of Odric).
            {
                let loose: Vec<ObjId> = self
                    .battlefield
                    .iter()
                    .copied()
                    .filter(|id| {
                        let o = &self.objects[*id];
                        o.def != o.card
                            && self.pool.get(o.card).bestow_face
                                == Some(self.pool.unchanged_text(o.def))
                            && o.attached_player().is_none()
                            && o.attached_to.is_none_or(|h| {
                                self.objects
                                    .get(h)
                                    .is_none_or(|h| h.zone != Zone::Battlefield)
                            })
                    })
                    .collect();
                for id in loose {
                    self.unbestow(id);
                    acted = true;
                }
            }
            let mut to_graveyard = Vec::new();
            let mut to_destroy = Vec::new();
            let mut annihilate = Vec::new();
            let mut unattach = Vec::new();
            let mut unbestow = Vec::new();
            let mut roles: Vec<(ObjId, PlayerId, u64, ObjId)> = Vec::new();
            // 704.5d: tokens that left the battlefield cease to exist. They
            // are listed as they leave (`move_object_now`), so only the
            // battlefield itself needs a walk.
            let objects = &self.objects;
            let tokens_gone: Vec<ObjId> = self
                .stray_tokens
                .drain(..)
                .filter(|id| {
                    objects
                        .get(*id)
                        .is_some_and(|o| o.zone != Zone::Battlefield)
                })
                .collect();
            // One current borrow of the characteristics for the walk.
            let chars = self.battlefield_chars();
            for id in self.battlefield.iter().copied() {
                let o = &self.objects[id];
                debug_assert_eq!(o.zone, Zone::Battlefield);
                // 704.5q: +1/+1 and -1/-1 counters annihilate.
                let plus = o.counters(CounterKind::PlusOnePlusOne);
                let minus = o.counters(CounterKind::MinusOneMinusOne);
                if plus > 0 && minus > 0 {
                    annihilate.push((id, plus.min(minus)));
                }
                let def = self.pool.get(o.def);
                // Read once: the Aura checks below both want it. (CR
                // 704.5p: one that isn't an Aura now, whatever its card,
                // isn't judged as one.)
                let enchant = def.enchant().filter(|_| {
                    chars
                        .get(id, o)
                        .is_none_or(|c| c.has_subtype(Subtype::AURA))
                });
                // CR 303.4d: an Aura that's also a creature can't enchant
                // anything.
                let creature = enchant.is_some()
                    && chars
                        .get(id, o)
                        .is_some_and(crate::state::Characteristics::is_creature);
                // 704.5m: an Aura not legally attached goes to its owner's
                // graveyard.
                if let Some(spec) = enchant
                    // "Enchant creature you control" (Spirit Loop) is
                    // judged against the Aura's controller (CR 303.4c).
                    && !o.attached_to.is_some_and(|t| {
                        !creature && self.is_legal_attachment_for(spec, t, o.controller)
                            && self.other_aura_ok(spec, id, t)
                            && !self.protected_attachment_by_others(id, t)
                    })
                    // "Enchant player" (CR 303.4, 702.5): attached to a
                    // player still in the game.
                    // "Enchant opponent" (Psychic Possession): an opponent
                    // of the Aura's controller.
                    && !o.attached_player().is_some_and(|p| {
                        !creature
                            && (spec == TargetSpec::Player
                                || (spec == TargetSpec::Opponent && p != o.controller))
                            && self.player(p).lost.is_none()
                            // CR 702.16c: not enchanted by anything a
                            // player it has protection from controls, nor
                            // of a color (Seht's Tiger), name (Runed Halo)
                            // or card type it has protection from.
                            && !self.player_shielded_from_aura(p, id, o.controller)
                    })
                {
                    // CR 702.103f: a bestowed Aura not attached (or
                    // attached illegally) becomes unattached and is an
                    // enchantment creature again, staying put.
                    if self.pool.get(o.card).bestow_face == Some(self.pool.unchanged_text(o.def)) {
                        unbestow.push(id);
                        continue;
                    }
                    to_graveyard.push(id);
                    continue;
                }
                // 704.5z: Roles, gathered here as legally attached Auras.
                if let (Some(_), Some(host)) = (enchant, o.attached_to)
                    && chars
                        .get(id, o)
                        .is_some_and(|c| c.has_subtype(Subtype::ROLE))
                {
                    // By their timestamps, a new one for each attaching
                    // (CR 613.7e): the newest stays (CR 303.7a).
                    roles.push((host, o.controller, self.effect_timestamp(id), id));
                }
                let Some(c) = chars.get(id, o) else {
                    continue;
                };
                // By what it is now, not by its card: a copy effect may
                // have made it something else (Saheeli, Sublime Artificer).
                if enchant.is_none()
                    && let Some(t) = o.attached_to
                    && !c.has_subtype(Subtype::AURA)
                {
                    let legal = if c.is_creature() {
                        // CR 301.5c, 704.5p: a creature isn't attached to
                        // anything, though it is an Equipment.
                        false
                    } else if c.has_subtype(Subtype::EQUIPMENT) {
                        // 704.5n: an Equipment attached to something it
                        // cannot equip becomes unattached.
                        self.is_legal_attachment(TargetSpec::Creature, t)
                            && !self.protected_attachment(id, t)
                            && self.can_be_equipped(t)
                            && self.attach_only_ok(id, t)
                    } else {
                        // CR 301.6, 704.5n: so does a Fortification
                        // attached to anything but a land; 704.5p: and
                        // what is none of these.
                        // Nor may it have protection from the
                        // Fortification (CR 702.16d).
                        c.has_subtype(Subtype::FORTIFICATION)
                            && !self.protected_attachment(id, t)
                            && self
                                .objects
                                .get(t)
                                .and_then(|h| chars.get(t, h))
                                .is_some_and(crate::state::Characteristics::is_land)
                    };
                    if !legal {
                        unattach.push(id);
                    }
                }
                // 704.5p: what enchanted a player and is no longer an Aura.
                if enchant.is_none()
                    && def.enchant().is_none()
                    && o.def != o.card
                    && o.attached_player().is_some()
                    && !c.has_subtype(Subtype::AURA)
                {
                    unattach.push(id);
                }
                // 704.5i: a planeswalker with no loyalty goes to the graveyard.
                if c.is_planeswalker()
                    && o.counters(CounterKind::Loyalty) == 0
                    && !self.keeps_zero_loyalty(o.controller)
                {
                    to_graveyard.push(id);
                    continue;
                }
                // CR 310.7, 310.8 (704.5v): a battle with no defense goes
                // to the graveyard; a Siege waits while its defeat trigger
                // (or any other ability from it) hasn't left the stack.
                if c.is_battle()
                    && o.counters(CounterKind::Defense) == 0
                    && !(c.has_subtype(Subtype::SIEGE) && self.ability_waiting_from(id))
                {
                    to_graveyard.push(id);
                    continue;
                }
                if !c.is_creature() {
                    continue;
                }
                if c.toughness <= 0 {
                    to_graveyard.push(id);
                } else if o.damage >= self.lethal_damage(id, c) || o.deathtouch_damage {
                    // Judged before anything leaves in this check.
                    to_destroy.push((id, !c.has(crate::card::Keyword::Indestructible)));
                }
            }
            drop(chars);
            // 704.5z (CR 303.7a): of the Roles one player controls on one
            // permanent, all but the newest go to the graveyard.
            if roles.len() >= 2 {
                roles.sort_unstable();
                for w in roles.windows(2) {
                    if w[0].0 == w[1].0 && w[0].1 == w[1].1 {
                        to_graveyard.push(w[0].3);
                    }
                }
            }
            // 704.5j: the legend rule.
            // One it removes that another action here also puts into the
            // graveyard moves once (CR 704.3: they happen at once).
            let mut legends_gone = self.legend_rule_victims();
            legends_gone.retain(|(id, _)| !to_graveyard.contains(id));
            // 704.5k: the world rule.
            if self.pool.worlds && self.any_world() {
                for id in self.world_rule_victims() {
                    if !to_graveyard.contains(&id) && !legends_gone.iter().any(|(l, _)| *l == id) {
                        to_graveyard.push(id);
                    }
                }
            }
            // 704.5s (CR 714.4): Sagas past their final chapter.
            let mut sagas = if self.saga_count > 0 {
                self.finished_sagas()
            } else {
                Vec::new()
            };
            sagas.retain(|id| {
                !to_graveyard.contains(id) && !legends_gone.iter().any(|(l, _)| l == id)
            });
            // 702.145, 702.179a: daybound and start your engines!.
            let marked = if self.mark_sources > 0 {
                self.designation_marks()
            } else {
                SmallVec::new()
            };
            // The zone changes below are simultaneous: leaves-the-battlefield
            // triggers see the battlefield as it is now (CR 603.10a), and so
            // does last known information (CR 704.8).
            let replaced = !losing.is_empty() && self.player_static_sources > 0;
            if replaced
                || !to_graveyard.is_empty()
                || !to_destroy.is_empty()
                || !legends_gone.is_empty()
                || !sagas.is_empty()
            {
                self.lookback = Some(self.snapshot_battlefield());
            }
            if !losing.is_empty() {
                let dying: Vec<ObjId> = self
                    .battlefield
                    .iter()
                    .copied()
                    .filter(|id| {
                        to_destroy.contains(&(*id, true))
                            || (to_graveyard.contains(id)
                                && self.characteristics(*id).is_some_and(|c| c.is_creature()))
                    })
                    .collect();
                for (p, reason) in losing {
                    acted = true;
                    // A replaced loss (Exquisite Archangel, Lich's Mirror)
                    // changed the game: the next pass looks again, a loss
                    // it didn't cure (ten poison counters, a draw from an
                    // empty library among Lich's Mirror's seven) coming
                    // then.
                    if self.lose_instead_in_check(p, &dying) {
                        continue;
                    }
                    self.player_mut(p).lost = Some(reason);
                    // "each opponent" in a static no longer counts them.
                    self.cbump();
                    self.emit(Event::PlayerLost { player: p, reason });
                }
            }
            for id in tokens_gone {
                self.remove_from_zone_list(id);
                self.objects.remove(id);
                // A graveyard it sat in feeds characteristics (threshold),
                // off the board.
                self.off_board_bump();
                self.sba_touch();
                acted = true;
            }
            for (id, def) in legends_gone {
                if !self.is_in(id, Zone::Battlefield) {
                    continue;
                }
                self.emit(Event::LegendRule { obj: id, def });
                self.move_object(id, Zone::Graveyard, true);
                acted = true;
            }
            for id in to_graveyard {
                // Lich's Mirror has shuffled it away.
                if !self.is_in(id, Zone::Battlefield) {
                    continue;
                }
                // An Aura whose host has left goes as attached to nothing
                // (CR 704.5m; Followed Footsteps' rulings).
                if let Some(host) = self.objects[id].attached_to
                    && !self.objects.contains_key(host)
                {
                    self.unattached_from.push((id, host));
                }
                self.move_object(id, Zone::Graveyard, true);
                acted = true;
            }
            // As in `destroy_together`: those another of them saves first.
            if to_destroy.len() > 1 && self.replacement_sources > 0 {
                to_destroy.sort_by_cached_key(|(id, _)| {
                    !self.destruction_replaced_by_another(*id, true, true)
                });
            }
            for (id, can_be) in to_destroy {
                // Already gone by the legend rule or a replaced loss above.
                if !self.objects.contains_key(id) {
                    continue;
                }
                let damage = self.objects[id].damage;
                if can_be {
                    self.destroy_by_rule(id);
                }
                if self.objects.get(id).is_some_and(|o| o.damage < damage) {
                    // Replaced (umbra armor, regeneration): its damage is
                    // gone and something else may have left, so the next
                    // pass looks again (an Aura that was its toughness).
                    acted = true;
                } else if self.objects.contains_key(id) {
                    // Indestructible: the creature stays, with its damage
                    // (CR 702.12b). Nothing changed, so this is not an
                    // action, or the loop would never end; the deathtouch
                    // flag is cleared so it is not re-examined either.
                    self.objects[id].deathtouch_damage = false;
                } else {
                    acted = true;
                }
            }
            for id in sagas {
                if self.is_in(id, Zone::Battlefield) {
                    self.sacrifice(id);
                    acted = true;
                }
            }
            // Unattached with the rest: what died of this check died
            // equipped (CR 704.8).
            for id in unattach {
                if !self.is_in(id, Zone::Battlefield) {
                    continue;
                }
                let from = self.objects[id].attached_to.take();
                if from.is_none() {
                    self.objects[id].targets.clear();
                }
                self.cbump();
                if let Some(from) = from {
                    self.unattached_from.push((id, from));
                    self.emit(Event::Unattached { obj: id, from });
                }
                acted = true;
            }
            for id in unbestow {
                if !self.is_in(id, Zone::Battlefield) {
                    continue;
                }
                self.unbestow(id);
                acted = true;
            }
            // 704.5q, after the deaths of the same check (CR 704.3: they
            // are simultaneous): a creature dying now dies with its
            // counters, so one with a +1/+1 counter doesn't come back with
            // undying.
            for (id, n) in annihilate {
                if !self
                    .objects
                    .get(id)
                    .is_some_and(|o| o.zone == Zone::Battlefield)
                {
                    continue;
                }
                let o = &mut self.objects[id];
                o.remove_counters(CounterKind::PlusOnePlusOne, n);
                o.remove_counters(CounterKind::MinusOneMinusOne, n);
                self.cbump();
                // "Whenever a +1/+1 counter is removed from this creature"
                // sees these too.
                for kind in [CounterKind::PlusOnePlusOne, CounterKind::MinusOneMinusOne] {
                    self.emit(Event::CountersRemoved { obj: id, kind, n });
                }
                acted = true;
            }
            self.lookback = None;
            // CR 702.95e: a pair breaks when either leaves the battlefield,
            // stops being a creature, or changes controller.
            if !self.pairs.is_empty() && self.unpair() {
                acted = true;
            }
            if !marked.is_empty() && self.designation_sba(&marked) {
                acted = true;
            }
            // 704.5t (CR 309.6): a dungeon whose marker is on its last room.
            if self.desig.dungeon != [None; 4] && self.dungeon_sba() {
                acted = true;
            }
            // CR 610.3: what lasted until one of those left ends now.
            self.end_untils();
            if !acted {
                break;
            }
            any = true;
            // CR 104.4b: state-based actions that keep undoing each other
            // (through replacement effects) never use the stack, so the
            // resolution cap doesn't see them. The game is a draw.
            passes += 1;
            if passes >= MAX_SBA_PASSES {
                self.resolutions_this_turn = crate::state::MAX_RESOLUTIONS_PER_TURN;
                break;
            }
        }
        any
    }

    /// CR 714.4 (704.5s): a Saga with lore counters at least its final
    /// chapter number, and no chapter ability of its own waiting to leave
    /// the stack, is sacrificed by its controller: those Sagas.
    #[cold]
    #[inline(never)]
    fn finished_sagas(&self) -> Vec<ObjId> {
        self.battlefield
            .iter()
            .copied()
            .filter(|id| {
                let o = &self.objects[*id];
                if self.pool.get(o.def).final_chapter == 0 {
                    return false;
                }
                // CR 714.2d: the greatest chapter number among the chapter
                // abilities it has now. With none it is not sacrificed
                // (CR 714.4: "a Saga permanent with one or more chapter
                // abilities"): Urza's Saga under Blood Moon stays, as a
                // Mountain.
                let last = self.final_chapter_now(*id);
                last.is_some_and(|last| o.counters(CounterKind::Lore) >= last)
                    && !self.chapter_waiting_from(*id)
            })
            .collect()
    }

    /// A Saga's final chapter number (CR 714.2d): the greatest among the
    /// chapter abilities it has now; `None` with none, when it gets no
    /// lore counters and isn't sacrificed (CR 714.3c, 714.4: Urza's Saga
    /// under Blood Moon).
    pub(super) fn final_chapter_now(&self, id: ObjId) -> Option<u32> {
        let c = self.characteristics(id)?;
        c.abilities
            .iter()
            .filter_map(|a| match self.pool.ability(*a) {
                crate::card::AbilityDef::Triggered(t) => match t.trigger {
                    crate::card::TriggerSpec::Chapter(mask) if mask != 0 => {
                        Some(u16::BITS - 1 - mask.leading_zeros())
                    }
                    _ => None,
                },
                _ => None,
            })
            .max()
    }

    /// Whether a chapter ability of `source` has triggered but not left
    /// the stack (CR 714.4).
    fn chapter_waiting_from(&self, source: ObjId) -> bool {
        let chapter = |a: crate::card::AbilityId| {
            matches!(
                self.pool.ability(a),
                crate::card::AbilityDef::Triggered(t)
                    if matches!(t.trigger, crate::card::TriggerSpec::Chapter(_))
            )
        };
        self.pending_triggers
            .iter()
            .any(|t| t.ability.source == source && chapter(t.ability.ability))
            || self.stack.iter().any(|s| {
                self.objects[*s]
                    .ability
                    .is_some_and(|a| a.source == source && chapter(a.ability))
            })
    }

    /// Whether a triggered ability from `source` has triggered but not
    /// left the stack (CR 310.7, 309.6).
    pub(super) fn ability_waiting_from(&self, source: ObjId) -> bool {
        self.pending_triggers
            .iter()
            .any(|t| t.ability.source == source)
            || self
                .stack
                .iter()
                .any(|s| self.objects[*s].ability.is_some_and(|a| a.source == source))
    }

    /// Whether the world rule (`world_rule_victims`) has anything to judge
    /// or to forget: most games with a world card in the pool never see one.
    /// A permanent has the supertype by its definition alone, a copy by the
    /// copied one.
    fn any_world(&mut self) -> bool {
        let world = |c: &crate::card::CardDef| c.supertypes.contains(crate::card::Supertype::World);
        if !self.world_since.is_empty()
            || self
                .battlefield
                .iter()
                .any(|id| world(self.pool.get(self.objects[*id].def)))
        {
            return true;
        }
        debug_assert!(self.battlefield.iter().all(|id| {
            self.characteristics(*id)
                .is_none_or(|c| !c.supertypes.contains(crate::card::Supertype::World))
        }));
        self.worlds_at_once.clear();
        self.worlds_judged = self.next_timestamp;
        false
    }

    /// CR 704.5k: every world permanent but the one that has had the
    /// supertype for the shortest time, or all of them if that is a tie
    /// (they entered, or became copies of a world permanent, at once).
    #[cold]
    #[inline(never)]
    fn world_rule_victims(&mut self) -> Vec<ObjId> {
        let at_once = std::mem::take(&mut self.worlds_at_once);
        let known = std::mem::take(&mut self.world_since);
        let judged = std::mem::replace(&mut self.worlds_judged, self.next_timestamp);
        let entered_at = |st: &Self, id: ObjId| st.objects.get(id).map_or(0, |o| o.timestamp);
        let all: Vec<ObjId> = self
            .battlefield
            .iter()
            .copied()
            .filter(|id| {
                self.characteristics(*id)
                    .is_some_and(|c| c.supertypes.contains(crate::card::Supertype::World))
            })
            .collect();
        // When those that were there already and have become world
        // permanents since the last check did.
        let mut became = None;
        let mut worlds: Vec<(ObjId, u64)> = Vec::with_capacity(all.len());
        for id in all {
            let own = entered_at(self, id);
            let since = if let Some((_, t)) = known.iter().find(|(k, _)| *k == id) {
                *t
            } else if own < judged {
                *became.get_or_insert_with(|| self.tick())
            } else if at_once.contains(&id) {
                at_once
                    .iter()
                    .map(|x| entered_at(self, *x))
                    .max()
                    .unwrap_or(own)
            } else {
                own
            };
            worlds.push((id, since));
        }
        // One phased out has it all the while (CR 702.26d).
        let mut since = worlds.clone();
        since.extend(
            known
                .iter()
                .filter(|(k, _)| self.is_in(*k, Zone::PhasedOut)),
        );
        self.world_since = since;
        if worlds.len() < 2 {
            return Vec::new();
        }
        let last = worlds.iter().map(|(_, t)| *t).max();
        let tie = worlds.iter().filter(|(_, t)| Some(*t) == last).count() > 1;
        worlds
            .into_iter()
            .filter(|(_, t)| tie || Some(*t) != last)
            .map(|(id, _)| id)
            .collect()
    }

    /// The names of the permanent `id`, for the legend rule: none if it is
    /// face down (CR 708.2a) or a Room with no door unlocked (CR 709.5),
    /// two if it is a Room with both unlocked (CR 201.2a).
    fn legend_names(&self, id: ObjId) -> SmallVec<[&str; 2]> {
        let Some(c) = self.characteristics(id) else {
            return SmallVec::new();
        };
        let o = &self.objects[id];
        let locked = self
            .pool
            .get(o.def)
            .doors
            .as_deref()
            .is_some_and(|d| d.unlocked(o.def) == [false, false])
            && c.name == self.pool.def_name(o.def);
        match self.name_key(&c) {
            Some(n) if !locked => self
                .pool
                .name_text(n)
                .split(" // ")
                .filter(|n| !n.is_empty())
                .collect(),
            _ => SmallVec::new(),
        }
    }

    /// CR 704.5j: for each player controlling two or more legendary
    /// permanents with the same name, that player chooses one to keep; the
    /// rest are returned, to go to their owners' graveyards.
    fn legend_rule_victims(&mut self) -> Vec<(ObjId, CardRef)> {
        if self.legendary_count < 2 && !self.renamed {
            return Vec::new();
        }
        let mut out = Vec::new();
        for i in 0..self.num_players() {
            let p = PlayerId(u8::try_from(i).unwrap_or(0));
            // "The "legend rule" doesn't apply to permanents you control."
            if self.legend_rule_off(p) {
                continue;
            }
            let mut by_name: HashMap<&str, Vec<ObjId>> = HashMap::new();
            for id in self.permanents_of(p) {
                // "Except it isn't legendary" (CR 707.9b): a copy
                // exception can take the supertype away, or add it.
                // An effect can make a permanent legendary or name it
                // ("becomes a legendary creature named Mileva, the
                // Stalwart"): then its characteristics decide.
                let legendary = if self.renamed {
                    self.characteristics(id)
                        .is_some_and(|c| c.supertypes.contains(crate::card::Supertype::Legendary))
                } else {
                    self.legend_of(&self.objects[id])
                        && (self.objects[id].except.is_none()
                            || self.characteristics(id).is_some_and(|c| {
                                c.supertypes.contains(crate::card::Supertype::Legendary)
                            }))
                };
                if legendary && !self.legend_rule_exempt(id) {
                    // "except his name is Chameleon, Master of Disguise":
                    // the copy's own name (CR 707.9b). Permanents with no
                    // name share none (CR 201.2a).
                    for name in self.legend_names(id) {
                        by_name.entry(name).or_default().push(id);
                    }
                }
            }
            let mut groups: Vec<(&str, Vec<ObjId>)> =
                by_name.into_iter().filter(|(_, g)| g.len() >= 2).collect();
            // Deterministic order for the questions.
            groups.sort_by_key(|(name, g)| (self.objects[g[0]].timestamp, *name));
            let groups: Vec<Vec<ObjId>> = groups.into_iter().map(|(_, g)| g).collect();
            for mut group in groups {
                // One with two names may have gone for the other already.
                group.retain(|id| !out.iter().any(|(gone, _)| gone == id));
                if group.len() < 2 {
                    continue;
                }
                // "If there are exactly two permanents named Brothers
                // Yamazaki on the battlefield, the legend rule doesn't apply
                // to them.": them, so one of the two having the ability is
                // enough.
                if group.len() == 2
                    && group.iter().any(|id| {
                        self.characteristics(*id)
                            .is_some_and(|c| c.has(crate::card::Keyword::LegendPair))
                    })
                {
                    let name = self.current_name(group[0]);
                    let named = self
                        .battlefield
                        .iter()
                        .filter(|id| self.current_name(**id) == name)
                        .count();
                    if named == 2 {
                        continue;
                    }
                }
                let options = group
                    .iter()
                    .enumerate()
                    .map(|(age, id)| Choice::KeepLegend {
                        obj: *id,
                        def: self.objects[*id].def,
                        age,
                    })
                    .collect();
                let keep = self.choose_mid(p, DecisionKind::LegendRule, options);
                for (k, id) in group.into_iter().enumerate() {
                    if k != keep {
                        out.push((id, self.objects[id].def));
                    }
                }
            }
        }
        out
    }

    /// The battlefield as it is now, for look-back trigger detection.
    pub(super) fn snapshot_battlefield(&self) -> Vec<Lookback> {
        // Sized up front: a filtered iterator would grow it push by push.
        let mut out = Vec::with_capacity(self.battlefield.len());
        let granted = self.trigger_grants_exist();
        out.extend(self.battlefield.iter().filter_map(|id| {
            let o = &self.objects[*id];
            Some(Lookback {
                id: *id,
                controller: o.controller,
                tapped: o.tapped,
                characteristics: self.characteristics(*id)?,
                except: o.except,
                granted,
                graveyard_exile_lost: self.has_graveyard_exile(o)
                    && self.printed_abilities_lost(*id),
            })
        }));
        out
    }

    /// One more spell or ability resolves this turn. At the cap, another
    /// 500 may if a player in the game has less life than at any count
    /// before (CR 104.4b: only a loop that can't end is a draw). One at 0
    /// or less who hasn't lost (Platinum Angel) won't lose by falling
    /// further.
    pub(super) fn count_resolution(&mut self) {
        use crate::state::{MAX_CAP_EXTENSIONS, MAX_RESOLUTIONS_PER_TURN};
        const HALF: u32 = MAX_RESOLUTIONS_PER_TURN / 2;
        self.resolutions_this_turn += 1;
        if self.resolutions_this_turn == HALF {
            self.falling_life.0 = 0;
            for (low, p) in self.falling_life.1.iter_mut().zip(&self.players) {
                *low = p.life;
            }
        } else if self.resolutions_this_turn == MAX_RESOLUTIONS_PER_TURN
            && self.falling_life.0 < MAX_CAP_EXTENSIONS
        {
            let mut fell = false;
            for (low, p) in self.falling_life.1.iter_mut().zip(&self.players) {
                if p.lost.is_none() && p.life > 0 && p.life < *low {
                    *low = p.life;
                    fell = true;
                }
            }
            if fell {
                self.falling_life.0 += 1;
                self.resolutions_this_turn = HALF;
            }
        }
    }

    pub(super) fn check_game_over(&mut self) -> Option<GameResult> {
        if let Some(r) = self.result {
            return Some(r);
        }
        // The first player still in, and whether there is another: a plain
        // loop, since this runs at every turn of the main loop (collecting
        // `players_in_game` allocated, and its iterator stayed out of line).
        let mut first = None;
        let mut others = false;
        for (i, ps) in self.players.iter().enumerate() {
            if ps.lost.is_none() {
                if first.is_some() {
                    others = true;
                    break;
                }
                first = Some(PlayerId(u8::try_from(i).unwrap_or(0)));
            }
        }
        let result = match first {
            // CR 104.4b: a loop is a draw (see the constant).
            _ if self.resolutions_this_turn >= crate::state::MAX_RESOLUTIONS_PER_TURN => {
                GameResult::Draw
            }
            None => GameResult::Draw,
            Some(winner) if !others => GameResult::Win { winner },
            Some(_) => return None,
        };
        self.result = Some(result);
        self.flow = Flow::GameOver;
        self.emit(Event::GameOver { result });
        Some(result)
    }
}
