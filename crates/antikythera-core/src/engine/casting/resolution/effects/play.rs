//! Effects that let a player cast or play cards, or stop them: permissions
//! and prohibitions for the turn, casting as the effect resolves, cost
//! changes for coming spells, and suspend, cascade and their kin.

use crate::card::{BanUntil, CounterKind, Effect, ExileCast, Layout, Num, ObjFilter, Recipient};
use crate::decision::{Choice, DecisionKind};
use crate::engine::casting::{EffectCast, EffectCtx, mv_fits};
use crate::event::Event;
use crate::ids::{ObjId, PlayerId};
use crate::state::{AltCast, Duration, GameState, IfUncast, ObjKind, Target, Zone};
use smallvec::SmallVec;

impl GameState {
    /// The face-up cards in exile whose owner `who` accepts.
    fn face_up_exile(&self, who: impl Fn(PlayerId) -> bool) -> Vec<ObjId> {
        self.players
            .iter()
            .flat_map(|ps| ps.exile.iter().copied())
            .filter(|id| {
                let o = &self.objects[*id];
                who(o.owner) && o.marks & crate::state::OBJ_FACE_DOWN_EXILE == 0
            })
            .collect()
    }

    /// `Effect::SuspendSpell`.
    pub(in crate::engine::casting) fn suspend_spell_effect(&mut self, ctx: &EffectCtx, n: u32) {
        // CR 702.62: exiled with time counters, it is suspended
        // (its owner casts it free as the last is removed), with
        // suspend or not.
        let Some(spell) = ctx.trigger_obj.filter(|s| {
            self.objects
                .get(*s)
                .is_some_and(|o| o.zone == Zone::Stack && o.kind == ObjKind::Card)
        }) else {
            return;
        };
        let new = self.exile_from_stack(spell);
        if let Some(o) = self.objects.get_mut(new) {
            o.alt = AltCast::Suspended;
            o.add_counters(CounterKind::Time, n);
            self.suspended_count += 1;
        }
    }

    /// `Effect::SuspendCard`.
    pub(in crate::engine::casting) fn suspend_card_effect(
        &mut self,
        ctx: &EffectCtx,
        what: Recipient,
        n: u32,
    ) {
        for t in self.recipients(ctx, what) {
            let Target::Object(id) = t else {
                continue;
            };
            // "When this creature dies, exile it ...": the card in
            // the graveyard, not one that has moved on (CR 400.7).
            let Some(id) = self.current_object_from_battlefield(id) else {
                continue;
            };
            let Some(o) = self.objects.get(id) else {
                continue;
            };
            if matches!(o.zone, Zone::Stack | Zone::Library | Zone::Command) {
                continue;
            }
            let new = if o.zone == Zone::Exile {
                id
            } else {
                self.move_object(id, Zone::Exile, true)
            };
            self.make_suspended(new, n);
        }
    }

    /// `Effect::SuspendSelf`.
    pub(in crate::engine::casting) fn suspend_self_effect(&mut self, ctx: &EffectCtx, n: u32) {
        // CR 702.62a: the spell, exiled with time counters by its
        // own effect, is suspended.
        let spell = ctx.source;
        if !self
            .objects
            .get(spell)
            .is_some_and(|o| o.zone == Zone::Stack && o.kind == ObjKind::Card)
        {
            return;
        }
        let new = self.exile_from_stack(spell);
        if let Some(o) = self.objects.get_mut(new) {
            o.alt = AltCast::Suspended;
            o.add_counters(CounterKind::Time, n);
            self.suspended_count += 1;
        }
    }

    /// `Effect::CastBan`.
    pub(in crate::engine::casting) fn cast_ban_effect(
        &mut self,
        ctx: &EffectCtx,
        who: Recipient,
        spells: &ObjFilter,
        until: BanUntil,
    ) {
        // CR 611.2b: "this turn", "until your next turn", "until the
        // end of your next turn", "during that player's next turn".
        let turn = self.turn_number;
        for t in self.recipients(ctx, who) {
            if let Target::Player(p) = t {
                let (duration, starts) = match until {
                    crate::card::BanUntil::EndOfTurn => (Duration::UntilEndOfTurn, None),
                    crate::card::BanUntil::YourNextTurn => {
                        (Duration::UntilYourNextTurn(ctx.controller), None)
                    }
                    crate::card::BanUntil::EndOfYourNextTurn => {
                        (Duration::UntilEndOfYourNextTurn(ctx.controller, turn), None)
                    }
                    crate::card::BanUntil::TheirNextTurn => {
                        (Duration::UntilEndOfYourNextTurn(p, turn), Some(turn))
                    }
                };
                self.cast_bans.push(crate::state::CastBanEffect {
                    player: p,
                    spells: spells.clone(),
                    duration,
                    starts,
                });
            }
        }
        self.bump();
    }

    /// `Effect::ExtraLandPlays`.
    pub(in crate::engine::casting) fn extra_land_plays_effect(&mut self, ctx: &EffectCtx, n: u32) {
        // CR 305.2: additional land plays this turn.
        let p = ctx.controller;
        let n = if n == crate::card::EXTRA_LANDS_X {
            ctx.x
        } else {
            n
        };
        self.player_mut(p).extra_land_plays += n;
    }

    /// `Effect::SpellsThisTurn`.
    pub(in crate::engine::casting) fn spells_this_turn_effect(
        &mut self,
        ctx: &EffectCtx,
        effect: &Effect,
    ) {
        let Effect::SpellsThisTurn {
            spells,
            less,
            grant,
            next,
        } = effect
        else {
            unreachable!("not `Effect::SpellsThisTurn`")
        };
        // CR 611.2a: X is fixed as the effect begins (Rowan, Scion
        // of War's ruling).
        let less = self.eval_num(*less, ctx);
        // "Until your next turn, instant and sorcery spells you
        // cast cost {1} less to cast." (CR 611.2b).
        let until_turn_of =
            (self.lasting == Some(crate::card::Lasting::YourNextTurn)).then_some(ctx.controller);
        self.turn_spell_changes.push(crate::state::TurnSpellChange {
            player: ctx.controller,
            spells: spells.clone(),
            less,
            more: 0,
            grant: grant.clone(),
            next: *next,
            until_turn_of,
        });
    }

    /// `Effect::SpellsMoreThisTurn`.
    pub(in crate::engine::casting) fn spells_more_this_turn_effect(
        &mut self,
        ctx: &EffectCtx,
        who: Recipient,
        more: u32,
        spells: &ObjFilter,
    ) {
        let until_turn_of =
            (self.lasting == Some(crate::card::Lasting::YourNextTurn)).then_some(ctx.controller);
        for t in self.recipients(ctx, who) {
            if let Target::Player(p) = t {
                self.turn_spell_changes.push(crate::state::TurnSpellChange {
                    player: p,
                    spells: spells.clone(),
                    less: 0,
                    more,
                    grant: None,
                    next: false,
                    until_turn_of,
                });
            }
        }
    }

    /// `Effect::BanChosenName`.
    pub(in crate::engine::casting) fn ban_chosen_name_effect(
        &mut self,
        ctx: &EffectCtx,
        opponents: bool,
        lands: bool,
    ) {
        if let Some(name) = self.resolution_chosen(ctx).card_ref() {
            self.name_rules.push(crate::state::NameRule {
                name,
                named: crate::card::NameId::NONE,
                until: ctx.controller,
                opponents,
                lands,
                only: None,
            });
            self.bump();
        }
    }

    /// `Effect::BanOwnerName`.
    pub(in crate::engine::casting) fn ban_owner_name_effect(
        &mut self,
        ctx: &EffectCtx,
        what: Recipient,
    ) {
        // CR 608.2h: the name and owner as it last existed, after
        // it was returned to a hand.
        for t in self.recipients(ctx, what) {
            let Target::Object(id) = t else {
                continue;
            };
            // Its name then, which an effect may have given it
            // (Witness Protection, CR 201.1).
            let Some((owner, def, named)) = self
                .objects
                .get(id)
                .map(|o| {
                    let named = self
                        .characteristics(id)
                        .map_or(crate::card::NameId::NONE, |c| c.name);
                    (o.owner, o.def, named)
                })
                .or_else(|| {
                    self.lki
                        .get(&id)
                        .map(|l| (l.object.owner, l.object.def, l.characteristics.name))
                })
            else {
                continue;
            };
            let rule = crate::state::NameRule {
                name: def,
                named,
                until: ctx.controller,
                opponents: false,
                lands: false,
                only: Some(owner),
            };
            self.name_rules.push(rule);
            self.bump();
        }
    }

    /// `Effect::GrantFlashback`.
    pub(in crate::engine::casting) fn grant_flashback_effect(
        &mut self,
        ctx: &EffectCtx,
        to: Recipient,
        harmonize: bool,
        free: bool,
        embalm: bool,
    ) {
        for t in self.recipients(ctx, to) {
            if let Target::Object(id) = t
                && self
                    .objects
                    .get(id)
                    .is_some_and(|o| o.zone == Zone::Graveyard)
            {
                let now = self.tick();
                self.grave_grant_times.push((id, now));
                if embalm {
                    self.granted_embalm.push(id);
                } else if harmonize {
                    self.granted_harmonize.push(id);
                } else {
                    self.granted_flashback.push(id);
                    if free {
                        self.granted_flashback_free.push(id);
                    }
                }
            }
        }
    }

    /// `Effect::GrantGraveyardCast`, `Effect::GrantFlashbackAll`, `Effect::GrantGraveyardPlay`.
    pub(in crate::engine::casting) fn grant_graveyard_cast_effect(
        &mut self,
        ctx: &EffectCtx,
        filter: &ObjFilter,
        effect: &Effect,
    ) {
        // CR 611.2c: the cards in the graveyard as it resolves.
        let p = ctx.controller;
        let cards: Vec<ObjId> = self
            .player(p)
            .graveyard
            .iter()
            .copied()
            .filter(|id| {
                let o = &self.objects[*id];
                filter.matches(
                    *id,
                    o.owner,
                    &self.zone_characteristics(*id, o),
                    Some(ctx.source),
                    Some(p),
                )
            })
            .collect();
        let now = self.tick();
        self.grave_grant_times
            .extend(cards.iter().map(|id| (*id, now)));
        if matches!(effect, Effect::GrantFlashbackAll(_)) {
            self.granted_flashback.extend(cards);
        } else if matches!(effect, Effect::GrantGraveyardPlay(_)) {
            let (lands, spells): (Vec<ObjId>, Vec<ObjId>) = cards
                .into_iter()
                .partition(|id| self.pool.get(self.objects[*id].def).is_land());
            // A modal double-faced card's land face may be played too.
            let backs: Vec<ObjId> = spells
                .iter()
                .copied()
                .filter(|id| self.land_back(*id).is_some())
                .collect();
            self.granted_graveyard_play.extend(lands);
            self.granted_graveyard_play.extend(backs);
            self.granted_graveyard_cast.extend(spells);
            self.bump();
        } else {
            self.granted_graveyard_cast.extend(cards);
        }
    }

    /// `Effect::RevealRandomLandOrCast`.
    pub(in crate::engine::casting) fn reveal_random_land_or_cast_effect(
        &mut self,
        ctx: &mut EffectCtx,
        who: Recipient,
    ) {
        // Wild Evocation.
        for t in self.recipients(ctx, who) {
            let Target::Player(p) = t else {
                continue;
            };
            let n = self.player(p).hand.len();
            if n == 0 {
                continue;
            }
            let k = rand::Rng::random_range(&mut self.rng, 0..n);
            let card = self.player(p).hand[k];
            self.reveal_in_hand(card);
            ctx.created = Some(card);
            if self.base_characteristics(&self.objects[card]).is_land() {
                ctx.created = Some(self.put_onto_battlefield(card, p));
                continue;
            }
            let faces = self.castable_faces(p, card, AltCast::Free);
            if !faces.is_empty() && !self.declines_hidden_cost(p, card, &faces) {
                // "casts it ... if able": no choice offered but the face.
                self.choose_cast_face(p, card, &faces);
                self.exile_casts
                    .get_or_insert_with(Box::default)
                    .pending
                    .push((p, card, AltCast::Free));
            }
        }
    }

    /// `Effect::CastAmong`.
    pub(in crate::engine::casting) fn cast_among_effect(
        &mut self,
        ctx: &mut EffectCtx,
        effect: &Effect,
    ) {
        let Effect::CastAmong {
            exiled,
            discarded,
            graveyard,
            count,
            filter,
            mv,
            below,
            cost,
        } = effect
        else {
            unreachable!("not `Effect::CastAmong`")
        };
        if *discarded {
            // "the discarded card": the resolution's last discard,
            // as "that card" (CR 608.2g).
            ctx.created = self.this_way.as_ref().and_then(|log| {
                log.moved
                    .iter()
                    .rev()
                    .find(|m| m.is(crate::card::ThisWay::Discarded))
                    .map(|m| m.new)
            });
        }
        // "from your graveyard": the controller's graveyard cards.
        let exiled = if *graveyard { None } else { Some(*exiled) };
        self.cast_among(ctx, exiled, *count, filter.as_ref(), *mv, *below, *cost);
    }

    /// `Effect::CastFree`.
    pub(in crate::engine::casting) fn cast_free_effect(
        &mut self,
        ctx: &mut EffectCtx,
        effect: &Effect,
    ) {
        let Effect::CastFree {
            what,
            filter,
            max_mv,
            exile,
            play,
            more,
        } = effect
        else {
            unreachable!("not `Effect::CastFree`")
        };
        let alt = if *exile {
            AltCast::FreeExile
        } else {
            AltCast::Free
        };
        if *play && self.play_free_land(ctx, *what, alt) {
            return;
        }
        // "the exiled card's owner may cast that card" (Spell
        // Queller): each card's owner is offered it.
        if more.by_owner
            && let Some(r) = *what
        {
            let cards: Vec<ObjId> = self
                .recipients(ctx, r)
                .into_iter()
                .filter_map(|t| match t {
                    Target::Object(id) => Some(id),
                    Target::Player(_) => None,
                })
                .collect();
            let mut owners: SmallVec<[PlayerId; 2]> = SmallVec::new();
            for id in cards {
                if let Some(o) = self.objects.get(id)
                    && !owners.contains(&o.owner)
                {
                    owners.push(o.owner);
                }
            }
            let controller = ctx.controller;
            let mut did = false;
            // Each owner casts only their own cards (`owned`).
            let mut mine = *more;
            mine.owned = true;
            for owner in owners {
                ctx.controller = owner;
                self.cast_free(ctx, Some(r), filter.as_ref(), *max_mv, *exile, mine);
                did |= ctx.did;
            }
            ctx.controller = controller;
            ctx.did = did;
            return;
        }
        self.cast_free(ctx, *what, filter.as_ref(), *max_mv, *exile, *more);
    }

    /// `Effect::MayPlayCard`.
    #[allow(clippy::too_many_lines)] // one kind of permission after another
    pub(in crate::engine::casting) fn may_play_card_effect(
        &mut self,
        ctx: &EffectCtx,
        effect: &Effect,
    ) {
        let Effect::MayPlayCard {
            until,
            cast,
            free,
            what,
            adventure,
            rider,
            owner,
            more_opponents,
            spells,
            one,
            two,
        } = effect
        else {
            unreachable!("not `Effect::MayPlayCard`")
        };
        let you = ctx.controller;
        if self.permission_over(ctx, *until) {
            return;
        }
        // "You may cast target Zombie creature card from your
        // graveyard this turn": the targets, where they are.
        let cards: SmallVec<[ObjId; 2]> = match what {
            Some(r) => self
                .recipients(ctx, *r)
                .into_iter()
                .filter_map(|t| match t {
                    // "Exile up to X target creatures. For each of
                    // those cards, ...": where this resolution moved
                    // them (CR 400.7).
                    Target::Object(id) if !self.objects.contains_key(id) => self.current_object(id),
                    Target::Object(id) => Some(id),
                    Target::Player(_) => None,
                })
                .filter(|id| {
                    self.objects
                        .get(*id)
                        .is_some_and(|o| matches!(o.zone, Zone::Graveyard | Zone::Exile))
                })
                .collect(),
            // "Mill a card. You may play that card this turn." with more
            // than one milled (Bruvac the Grandiloquent): any of them.
            None if ctx.milled.len() > 1 && ctx.milled.last().copied() == ctx.created => ctx
                .milled
                .iter()
                .copied()
                .filter(|id| {
                    self.objects
                        .get(*id)
                        .is_some_and(|o| matches!(o.zone, Zone::Exile | Zone::Graveyard))
                })
                .collect(),
            // The card exiled, or the one card milled ("Mill a
            // card. You may play that card this turn.").
            None => ctx
                .created
                .filter(|id| {
                    self.objects
                        .get(*id)
                        .is_some_and(|o| matches!(o.zone, Zone::Exile | Zone::Graveyard))
                })
                .into_iter()
                .collect(),
        };
        // CR 712.21c: "you may cast that card" of a melded permanent exiled
        // finds both cards.
        let mut parts: SmallVec<[ObjId; 3]> = SmallVec::new();
        for id in &cards {
            parts.extend(self.merged_siblings(&ctx.targets, *id));
        }
        parts.retain(|id| !cards.contains(id));
        let cards = cards.into_iter().chain(parts);
        // Each resolution's cards are a permission of their own.
        let group = cards.clone().next().filter(|_| *one);
        for id in cards {
            // "You may cast red spells from among them": only
            // those (CR 601.3), each way judged as the spell it
            // would be (CR 715.3a-b: Stomp is an instant spell).
            let faces = match spells.as_deref() {
                Some(f) => {
                    let Some(faces) = self.permitted_faces(f, id, ctx.source, you) else {
                        continue;
                    };
                    faces
                }
                None => crate::state::PlayableExile::FACES_ALL,
            };
            // "its owner may play it": each card's owner's (CR
            // 108.3), "until the end of their next turn" theirs.
            let p = if *owner { self.objects[id].owner } else { you };
            // "Until your next turn": the controller's.
            let own_ends = if *until == crate::card::PlayUntil::UntilYourNextTurn {
                u8::try_from(you.index()).unwrap_or(0)
            } else if self.active_player == p {
                2
            } else {
                1
            };
            let mut rider = *rider;
            // "A spell cast by an opponent this way costs {2} more".
            if *more_opponents && p == you {
                rider.more = 0;
            }
            // "until you exile another card with this creature":
            // the card is exiled with the source, ending the
            // permission for the card before it.
            if *until == crate::card::PlayUntil::UntilAnotherExiled
                && self.objects[id].zone == Zone::Exile
            {
                self.link_exile(ctx.source, id, false);
            }
            let e = self.exile_casts.get_or_insert_with(Box::default);
            e.riders |= !rider.is_none();
            e.playable.push(crate::state::PlayableExile {
                one_of: group,
                two: *two,
                card: id,
                player: p,
                until: *until,
                cond: None,
                own_ends,
                cast_only: *cast,
                free: *free,
                source: ctx.source,
                adventure: *adventure,
                faces,
                rider,
            });
        }
    }

    /// `Effect::CastExiled`.
    pub(in crate::engine::casting) fn cast_exiled_effect(
        &mut self,
        ctx: &EffectCtx,
        kind: ExileCast,
    ) {
        // CR 702.94a: a miracle card is cast from the hand.
        let from = if kind == crate::card::ExileCast::Miracle {
            Zone::Hand
        } else {
            Zone::Exile
        };
        let Some(card) = self
            .source_now(ctx)
            .filter(|c| self.objects[*c].zone == from)
        else {
            return;
        };
        let alt = match kind {
            crate::card::ExileCast::Miracle => {
                // The card's own miracle, or the one it was given.
                if let Some(e) = &mut self.exile_casts {
                    for m in &mut e.miracle_granted {
                        if m.0 == card {
                            m.2 = ctx.trigger_amount == 1;
                        }
                    }
                }
                self.offer_exile_cast(card, AltCast::Miracle);
                return;
            }
            crate::card::ExileCast::Madness => AltCast::Madness,
            crate::card::ExileCast::Free => AltCast::Free,
            crate::card::ExileCast::Suspend => {
                if self.suspend_land_face(card).is_some() {
                    self.play_suspended(card);
                    return;
                }
                AltCast::Suspend
            }
            crate::card::ExileCast::Transformed => {
                // CR 310.12b: "you" (the Siege's controller) may
                // cast it transformed.
                let d = self.pool.get(self.objects[card].def);
                if d.layout == Layout::Transform
                    && let Some(back) = d.faces.first().copied()
                    && self.offer_exile_cast_as(card, AltCast::Free, ctx.controller, back, card)
                {
                    self.exile_casts
                        .get_or_insert_with(Box::default)
                        .transformed
                        .push((card, back));
                }
                return;
            }
        };
        self.objects[card].alt = AltCast::None;
        let cast = self.offer_exile_cast(card, alt);
        if kind == crate::card::ExileCast::Madness {
            if cast {
                self.if_uncast(card, IfUncast::Madness);
            } else {
                self.decline_madness(card);
            }
        }
    }

    /// `Effect::SuspendTick`.
    pub(in crate::engine::casting) fn suspend_tick_effect(&mut self, ctx: &EffectCtx) {
        let Some(card) = self
            .source_now(ctx)
            .filter(|c| self.objects[*c].zone == Zone::Exile)
        else {
            return;
        };
        if self.objects[card].alt != AltCast::Suspended {
            return;
        }
        self.remove_exiled_counters(card, CounterKind::Time, 1);
    }

    /// `Effect::Discover`.
    pub(in crate::engine::casting) fn discover_effect(&mut self, ctx: &EffectCtx, n: Num) {
        let n = self.eval_num(n, ctx);
        self.cascade(ctx, Some(n));
        // "Whenever you discover" (CR 701.57).
        self.emit(Event::Discovered {
            player: ctx.controller,
            value: n,
        });
    }

    /// `Effect::BecomePlotted`.
    pub(in crate::engine::casting) fn become_plotted_effect(
        &mut self,
        ctx: &EffectCtx,
        what: Recipient,
    ) {
        for t in self.recipients(ctx, what) {
            if let Target::Object(id) = t
                && let Some(card) = self.current_object(id)
                && self.objects[card].zone == Zone::Exile
                && self.objects[card].alt != AltCast::Plotted
            {
                self.mark_plotted(card);
            }
        }
    }

    /// `Effect::ExileOnResolve`.
    pub(in crate::engine::casting) fn exile_on_resolve_effect(
        &mut self,
        ctx: &EffectCtx,
        what: Recipient,
        then: crate::card::AbilityId,
    ) {
        for t in self.recipients(ctx, what) {
            // A spell still on the stack, not a copy (CR 707.10a).
            if let Target::Object(spell) = t
                && self.objects.get(spell).is_some_and(|o| {
                    o.zone == Zone::Stack && o.ability.is_none() && !o.cast.copy()
 // "instead of putting it into your graveyard": a card
 // another player owns goes to theirs.
 && o.owner == ctx.controller
                })
            {
                let objects = &self.objects;
                self.exile_then_on_resolve
                    .retain(|e| objects.get(e.spell).is_some_and(|o| o.zone == Zone::Stack));
                self.exile_then_on_resolve
                    .push(crate::state::ExileThenOnResolve {
                        spell,
                        source: ctx.source,
                        controller: ctx.controller,
                        then,
                    });
            }
        }
    }

    /// `Effect::RevealDrawOrPay`: Zur's Weirding, in place of the
    /// triggering player's draw.
    pub(in crate::engine::casting) fn reveal_draw_or_pay_effect(
        &mut self,
        ctx: &EffectCtx,
        life: u32,
    ) {
        let Some(drawer) = ctx.trigger_player else {
            return;
        };
        // With no card to reveal, nobody can pay; the player draws from an
        // empty library (CR 704.5b).
        if let Some(card) = self.player(drawer).library.last().copied() {
            let def = self.objects[card].def;
            self.emit(Event::Revealed { obj: card, def });
            let by = self.source_def(ctx);
            let cost = i32::try_from(life).unwrap_or(i32::MAX);
            // Each other player in turn order (CR 101.4), until one pays.
            let mut p = self.active_player;
            for _ in 0..self.num_players() {
                if p != drawer
                    && self.player(p).lost.is_none()
                    && self.payable_life(p) >= cost
                    && self.choose_mid(
                        p,
                        crate::decision::DecisionKind::YouMay { def: by },
                        vec![
                            crate::decision::Choice::Decline,
                            crate::decision::Choice::Accept,
                        ],
                    ) == 1
                {
                    self.pay_life(p, cost);
                    self.move_object(card, Zone::Graveyard, true);
                    return;
                }
                p = self.next_player(p);
            }
        }
        self.draw_n(drawer, 1);
    }

    /// `Effect::PlotOnResolve`.
    pub(in crate::engine::casting) fn plot_on_resolve_effect(
        &mut self,
        ctx: &EffectCtx,
        what: Recipient,
    ) {
        for t in self.recipients(ctx, what) {
            if let Target::Object(id) = t
                && let Some(o) = self.objects.get_mut(id)
                && o.zone == Zone::Stack
            {
                o.marks |= crate::state::OBJ_PLOT_ON_RESOLVE;
            }
        }
    }

    /// `Effect::MayCastThisFromExile`.
    pub(in crate::engine::casting) fn may_cast_this_from_exile_effect(&mut self, ctx: &EffectCtx) {
        // CR 702.185a: the warped permanent is exiled; its owner may
        // cast it from exile on a later turn.
        // CR 601.3: "You may cast this card for as long as it remains
        // exiled."
        if let Some(card) = self.source_in_exile(ctx) {
            self.exile_casts
                .get_or_insert_with(Box::default)
                .playable
                .push(crate::state::PlayableExile {
                    one_of: None,
                    two: false,
                    card,
                    player: ctx.controller,
                    until: crate::card::PlayUntil::Forever,
                    cond: None,
                    own_ends: 0,
                    cast_only: true,
                    free: false,
                    source: ObjId::default(),
                    adventure: false,
                    faces: crate::state::PlayableExile::FACES_ALL,
                    rider: crate::card::CastRider::default(),
                });
        }
    }

    /// `Effect::WarpExile`.
    pub(in crate::engine::casting) fn warp_exile_effect(&mut self, ctx: &EffectCtx) {
        for t in self.recipients(ctx, crate::card::Recipient::SameObject) {
            let Target::Object(id) = t else {
                continue;
            };
            if !self
                .objects
                .get(id)
                .is_some_and(|o| o.zone == Zone::Battlefield)
            {
                continue;
            }
            let owner = self.objects[id].owner;
            let new = self.move_object(id, Zone::Exile, false);
            if self.objects.get(new).is_some_and(|o| o.zone == Zone::Exile) {
                self.objects[new].marks |= crate::state::OBJ_WARPED;
                self.exile_casts
                    .get_or_insert_with(Box::default)
                    .playable
                    .push(crate::state::PlayableExile {
                        one_of: None,
                        two: false,
                        card: new,
                        player: owner,
                        until: crate::card::PlayUntil::Forever,
                        cond: None,
                        own_ends: crate::state::WARP_LATER,
                        cast_only: true,
                        free: false,
                        source: ObjId::default(),
                        adventure: false,
                        faces: crate::state::PlayableExile::FACES_ALL,
                        rider: crate::card::CastRider::default(),
                    });
            }
        }
    }

    /// `Effect::ExilePlayable`.
    #[allow(clippy::too_many_lines)]
    pub(in crate::engine::casting) fn exile_playable_effect(
        &mut self,
        ctx: &EffectCtx,
        effect: &Effect,
    ) {
        let Effect::ExilePlayable {
            count,
            until,
            choose,
            from,
            face_down,
            cond,
            rider,
            by,
            cast_only,
            spell,
            dig,
            dig_graveyard,
        } = effect
        else {
            unreachable!("not `Effect::ExilePlayable`")
        };
        // "Its controller looks at the top card of that opponent's
        // library ... They may play that card": that player's.
        let p = match by {
            Some(w) => match self.recipients(ctx, *w).first() {
                Some(Target::Player(q)) => *q,
                _ => return,
            },
            None => ctx.controller,
        };
        // "Target opponent exiles the top card of their library":
        // their library; the permission is still the controller's.
        let lib = match from {
            Some(w) => match self.recipients(ctx, *w).first() {
                Some(Target::Player(q)) => *q,
                _ => return,
            },
            None => p,
        };
        // "Until the end of your next turn": through this turn too
        // when it's already the controller's. "Until your next
        // turn" (Nivix, Aerie of the Firemind): the player whose
        // turn ends it.
        let own_ends = if *until == crate::card::PlayUntil::UntilYourNextTurn {
            u8::try_from(p.index()).unwrap_or(0)
        } else if self.active_player == p {
            2
        } else {
            1
        };
        let n = self.eval_num(*count, ctx) as usize;
        let looked = if *dig > 0 { usize::from(*dig) } else { n };
        let mut top: Vec<ObjId> = self
            .player(lib)
            .library
            .iter()
            .rev()
            .take(looked)
            .copied()
            .collect();
        // "look at the top nine cards ..., exile two of them face
        // down, then put the rest on the bottom of their library
        // in a random order": the player chooses, one at a time.
        let mut rest: Vec<ObjId> = Vec::new();
        if *dig > 0 {
            let bits = 1u8 << p.index().min(7);
            for id in &top {
                self.objects[*id].revealed |= bits;
            }
            let mut chosen: Vec<ObjId> = Vec::new();
            while chosen.len() < n && !top.is_empty() {
                let k = if top.len() + chosen.len() <= n {
                    0
                } else {
                    let options: Vec<Choice> = top
                        .iter()
                        .map(|id| Choice::Target(Target::Object(*id)))
                        .collect();
                    self.choose_mid(p, DecisionKind::ChooseCard, options)
                };
                chosen.push(top.remove(k));
            }
            rest = std::mem::replace(&mut top, chosen);
        }
        // "Choose one of them.": only that one may be played. The
        // choice names the cards as they were before they moved,
        // the objects the resolution began with; they are exiled
        // all the same.
        let chosen = if *choose && top.len() > 1 {
            let options: Vec<Choice> = top
                .iter()
                .map(|id| Choice::Target(Target::Object(*id)))
                .collect();
            Some(top[self.choose_mid(p, DecisionKind::ChooseCard, options)])
        } else {
            None
        };
        let mut exiled: Vec<ObjId> = Vec::new();
        for id in top {
            let new = self.move_object(id, Zone::Exile, true);
            // "... face down. You may look at and play those
            // cards": only the controller knows them (CR 406.3).
            if *face_down || *dig > 0 {
                self.turn_face_down_in_exile(new, crate::card::ExileFace::Look, p);
            }
            if self.objects.get(new).is_some_and(|o| o.zone == Zone::Exile)
                && chosen.is_none_or(|c| c == id)
            {
                exiled.push(new);
            }
        }
        if *dig_graveyard {
            // "then put the rest into their graveyard" (Thief of
            // Sanity).
            for id in std::mem::take(&mut rest) {
                self.move_object(id, Zone::Graveyard, true);
            }
        }
        if !rest.is_empty() {
            rand::seq::SliceRandom::shuffle(rest.as_mut_slice(), &mut self.rng);
            for id in rest {
                self.move_object(id, Zone::Library, false);
            }
        }
        if self.permission_over(ctx, *until) {
            return;
        }
        for new in exiled {
            let faces = match spell {
                Some(f) => match self.permitted_faces(f, new, ctx.source, p) {
                    Some(m) => m,
                    None => continue,
                },
                None => crate::state::PlayableExile::FACES_ALL,
            };
            let e = self.exile_casts.get_or_insert_with(Box::default);
            e.riders |= !rider.is_none();
            e.playable.push(crate::state::PlayableExile {
                one_of: None,
                two: false,
                card: new,
                player: p,
                until: *until,
                cond: *cond,
                own_ends,
                cast_only: *cast_only,
                free: false,
                source: ctx.source,
                adventure: false,
                faces,
                rider: *rider,
            });
        }
    }
}

/// What only this family calls.
impl GameState {
    /// CR 611.2b: "for as long as you control this creature" that is over
    /// before the effect would begin never starts, even if control of it
    /// comes back.
    pub(super) fn permission_over(&self, ctx: &EffectCtx, until: crate::card::PlayUntil) -> bool {
        until == crate::card::PlayUntil::WhileYouControlSource
            && (self.source_broke_since(ctx, |how| how == crate::state::SourceBroke::Lost)
                || !self
                    .objects
                    .get(ctx.source)
                    .is_some_and(|s| s.zone == Zone::Battlefield && s.controller == ctx.controller))
    }

    /// The game as it will be once `p` has cast `cards` as those faces,
    /// the resolving spell or ability still on the stack beneath them: what
    /// may be cast after them (CR 608.2g).
    #[cold]
    pub(in crate::engine) fn as_if_cast(
        &self,
        p: PlayerId,
        cards: &[(ObjId, crate::card::CardRef)],
    ) -> Self {
        let mut s = self.clone();
        for (card, face) in cards {
            s.suppose_cast(p, *card, *face);
        }
        s
    }

    /// `card` on the stack as `p`'s spell `face`, in a game only looked at
    /// (`as_if_cast`).
    fn suppose_cast(&mut self, p: PlayerId, card: ObjId, face: crate::card::CardRef) {
        let owner = self.objects[card].owner;
        let ps = self.player_mut(owner);
        ps.hand.retain(|c| *c != card);
        ps.graveyard.retain(|c| *c != card);
        ps.exile.retain(|c| *c != card);
        ps.library.retain(|c| *c != card);
        let o = &mut self.objects[card];
        o.zone = Zone::Stack;
        o.controller = p;
        o.def = face;
        self.stack.push(card);
        self.cbump();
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
        (0..u8::try_from(d.faces.len()).unwrap_or(0))
            // "Can't play lands", a banned name (CR 101.2).
            .filter(|face| {
                !self.choice_prohibited(o.owner, &Choice::CastFace { card, face: *face })
            })
            .find_map(|i| self.land_face(card, i))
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
    fn offer_exile_cast(&mut self, card: ObjId, alt: AltCast) -> bool {
        let p = self.objects[card].owner;
        self.offer_exile_cast_by(card, alt, p)
    }

    /// The ways a permission with spell filter `f` lets card `id` be cast
    /// (`PlayableExile::faces`): the card itself, judged with its
    /// characteristics, and each face a card can be cast as from where it
    /// is (an Adventure, Omen, split half, or modal back face), judged
    /// with that face's (CR 715.3a-b, 709.3a, 712.11c); a prototype or
    /// a bestowed Aura counts as the first face. `None`: no way.
    pub(super) fn permitted_faces(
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
            self.spell_chars(o.def, you)
        } else {
            self.zone_characteristics(id, o)
        };
        let def = self.pool.get(o.def);
        // Each way's mana value and qualities are its own face's.
        let covers = |c: &crate::state::Characteristics, d: &crate::card::CardDef| {
            GameState::card_covered(
                f,
                id,
                o.owner,
                c,
                d.mana_cost.mana_value(),
                d,
                Some(source),
                you,
            )
        };
        let main_ok = covers(&c, def);
        // CR 718.3a-b: a prototyped spell has the prototype's color, cost,
        // power, and toughness, and whether it may be cast is judged by
        // those ("red spells", Frogmyr Enforcer).
        // CR 702.103b: likewise a bestowed one, an Aura spell and no
        // creature spell.
        if let Some(face) = def.other_spell_face() {
            let other_ok = covers(&self.spell_chars(face, you), self.pool.get(face));
            return match (main_ok, other_ok) {
                (false, false) => None,
                (true, true) => Some(crate::state::PlayableExile::FACES_ALL),
                _ => Some(u8::from(main_ok) | u8::from(other_ok) << 1),
            };
        }
        if def.faces.is_empty()
            || !matches!(
                def.layout,
                Layout::Adventure | Layout::Omen | Layout::Split | Layout::ModalDfc
            )
        {
            // CR 702.37c: cast face down, it is judged as the face-down
            // spell it would be ("red spells" doesn't allow that).
            let down = def.morph.is_some() && {
                let face = self.pool.face_down(false);
                covers(&self.spell_chars(face, you), self.pool.get(face))
            };
            return match (main_ok, down) {
                (false, false) => None,
                (true, false) if def.morph.is_some() => Some(1),
                (false, true) => Some(crate::state::PlayableExile::FACE_DOWN),
                (true, _) => Some(crate::state::PlayableExile::FACES_ALL),
            };
        }
        let mut mask = u8::from(main_ok);
        for (i, face) in def.faces.iter().enumerate().take(6) {
            if covers(&self.spell_chars(*face, you), self.pool.get(*face)) {
                mask |= 1 << (i + 1);
            }
        }
        let all = (1u16 << (def.faces.len().min(6) + 1)) - 1;
        match mask {
            0 => None,
            m if u16::from(m) == all => Some(crate::state::PlayableExile::FACES_ALL),
            m => Some(m),
        }
    }

    /// `card`, to be cast as the resolution finishes, goes `to` if it isn't
    /// cast after all.
    pub(in crate::engine::casting) fn if_uncast(&mut self, card: ObjId, to: IfUncast) {
        self.exile_casts
            .get_or_insert_with(Box::default)
            .if_uncast
            .push((card, to));
    }

    /// CR 702.85a: exile cards from the top of the library until a nonland
    /// card with lesser mana value; it may be cast free; the rest go to the
    /// bottom in a random order.
    /// Discover N (CR 701.57a) is the same with mana value N or less, and
    /// the card goes to the hand if not cast.
    pub(in crate::engine::casting) fn cascade(&mut self, ctx: &EffectCtx, discover: Option<u32>) {
        let p = ctx.controller;
        let mv = if let Some(n) = discover {
            n + 1
        } else {
            // The spell's, X as chosen for it (CR 202.3e).
            let Some(mv) = self.mana_value_or_lki(ctx.source) else {
                return;
            };
            mv
        };
        let mut exiled: Vec<ObjId> = Vec::new();
        let mut hit = None;
        while let Some(top) = self.player(p).library.last().copied() {
            self.own_event();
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
            if self.offer_exile_cast_where(h, AltCast::Free, p, &below) {
                let to = if discover.is_some() {
                    IfUncast::Hand
                } else {
                    IfUncast::LibraryBottom
                };
                self.if_uncast(h, to);
            } else if discover.is_some() {
                self.move_object(h, Zone::Hand, false);
            } else {
                exiled.push(h);
            }
        }
        self.rest_to_bottom(exiled);
    }

    /// "Put the rest on the bottom of your library in a random order", once
    /// what the effect offered to cast has been cast or not (CR 702.85a):
    /// until then the cards stay in exile.
    pub(in crate::engine::casting) fn rest_to_bottom(&mut self, rest: Vec<ObjId>) {
        if let Some(e) = self.exile_casts.as_mut().filter(|e| !e.pending.is_empty()) {
            e.then_bottom.extend(rest);
        } else {
            self.exiled_to_bottom(rest);
        }
    }

    /// The exiled cards among `cards` go to the bottom of their owner's
    /// library in a random order.
    pub(in crate::engine) fn exiled_to_bottom(&mut self, mut cards: Vec<ObjId>) {
        rand::seq::SliceRandom::shuffle(cards.as_mut_slice(), &mut self.rng);
        for id in cards {
            if self.is_in(id, Zone::Exile) {
                self.move_object(id, Zone::Library, false);
            }
        }
    }

    /// CR 608.2g: "you may cast <a card> without paying its mana cost" as
    /// the effect resolves: the card `what` names, or one from the
    /// controller's hand (or graveyard, or each opponent's graveyard,
    /// `more.from`) matching `filter` with mana value at most `max_mv`,
    /// cast as the resolution finishes. With `more.paid`, its costs are
    /// paid as usual (offered only if they can be), with `more`'s rider.
    #[allow(clippy::too_many_lines)] // one branch per way of naming the card
    pub(super) fn cast_free(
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
                let v = self.eval_threshold(g.status.bound.expect("a bound").n, ctx);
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
        let card_fits = |st: &Self, id: ObjId| -> bool {
            let Some(o) = st.objects.get(id) else {
                return false;
            };
            if !(matches!(o.zone, Zone::Hand | Zone::Graveyard | Zone::Exile)
                || o.zone == Zone::Library && more.from == CastFreeFrom::Library
                || o.zone == Zone::Command && more.from == CastFreeFrom::Outside)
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
            true
        };
        // The same for another face of the card: its Adventure, Omen or
        // split half is judged by what that spell would be (CR 715.3a,
        // 709.3a).
        let face_fits = |st: &Self, id: ObjId, face: crate::card::CardRef| -> bool {
            let Some(o) = st.objects.get(id) else {
                return false;
            };
            if face == o.def && st.pool.get(face).layout != Layout::Split {
                return card_fits(st, id);
            }
            if !(matches!(o.zone, Zone::Hand | Zone::Graveyard | Zone::Exile)
                || o.zone == Zone::Library && more.from == CastFreeFrom::Library
                || o.zone == Zone::Command && more.from == CastFreeFrom::Outside)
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
                    && f.matches(id, p, &st.spell_chars(face, p), Some(source), Some(p)))
                {
                    return false;
                }
                // "with dream counters on them"; "if it has the same name
                // as a spell that was cast this turn" (Twinning Glass).
                if (more.from == CastFreeFrom::Exile || f.status.same_name_cast_this_turn)
                    && !st.as_face(id, face, || st.status_ok(f, id))
                {
                    return false;
                }
            }
            true
        };
        // Each way it could be cast now, for an alternative cost too when
        // its costs are paid (CR 118.9a).
        let casts = |st: &Self, id: ObjId| -> Vec<EffectCast> {
            if !st.objects.contains_key(id) {
                return Vec::new();
            }
            st.effect_casts(p, id, alt, &|st, f| face_fits(st, id, f))
        };
        let any_face = |st: &Self, id: ObjId| -> bool { !casts(st, id).is_empty() };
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
                CastFreeFrom::OpponentGraveyards | CastFreeFrom::Library => Vec::new(),
                CastFreeFrom::HandGraveyardExile => {
                    let ps = self.player(p);
                    let mut all: Vec<ObjId> =
                        ps.hand.iter().chain(ps.graveyard.iter()).copied().collect();
                    all.extend(self.face_up_exile(|o| o == p));
                    all
                }
                CastFreeFrom::OpponentsExile => self.face_up_exile(|o| o != p),
                // CR 723.4: another player making `p`'s choices can't
                // choose from the sideboard.
                CastFreeFrom::Outside if self.outside_hidden(p) => Vec::new(),
                CastFreeFrom::Outside => self.player(p).outside.clone(),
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
            // The resolving spell or ability is still on the stack as the
            // card is cast (`hold_resolution`), and may be its target.
            // "up to two" of them: a later one may need an earlier one.
            let several = !named && more.up_to > 1;
            let all = if several { group.clone() } else { Vec::new() };
            let castable: Vec<ObjId> = group.into_iter().filter(|id| any_face(self, *id)).collect();
            if castable.is_empty() {
                continue;
            }
            // "up to two ... spells with total mana value 6 or less"
            // (Invoke Calamity): one after another, each within what is
            // left of the total.
            if several {
                let mut left = castable;
                let mut first: Vec<(ObjId, crate::card::CardRef)> = Vec::new();
                for _ in 0..more.up_to {
                    if first.is_empty() {
                        left.retain(|id| !chosen.contains(id));
                    } else {
                        // Its targets may be the spells cast before it.
                        let then = self.as_if_cast(p, &first);
                        left = all
                            .iter()
                            .copied()
                            .filter(|id| !chosen.contains(id) && any_face(&then, *id))
                            .collect();
                    }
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
                    let ways = if first.is_empty() {
                        casts(self, card)
                    } else {
                        casts(&self.as_if_cast(p, &first), card)
                    };
                    let face = self.choose_effect_cast(p, card, &ways);
                    first.push((card, face));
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
                e.ordered = true;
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
                self.exile_casts
                    .get_or_insert_with(Box::default)
                    .shown
                    .push((copy, card));
                if self.offer_exile_cast_shown(copy, alt, p, card) {
                    chosen.push(copy);
                } else {
                    self.remove_from_game(copy);
                }
            } else if let Some(&card) = castable.get(k) {
                chosen.push(card);
                let ways = casts(self, card);
                self.choose_effect_cast(p, card, &ways);
                self.exile_casts
                    .get_or_insert_with(Box::default)
                    .pending
                    .push((p, card, alt));
            }
        }
        // "If you don't, ..." (Kellan, the Kid) sees whether one will be
        // cast.
        ctx.did = !chosen.is_empty();
        if exile && more.exile_instants {
            self.exile_instants_cast(p, &chosen);
        }
        if riding && let Some(e) = self.exile_casts.as_mut() {
            // Only the cards that will be cast keep theirs.
            let pending = &e.pending;
            e.effect_riders
                .retain(|r| pending.iter().any(|q| q.0 == r.0 && q.1 == r.1));
        }
    }

    /// "If an instant or sorcery spell cast this way would be put into a
    /// graveyard, exile it instead": each of the `cards` `p` is about to
    /// cast is judged as the spell it is cast as, an adventurer card's
    /// Adventure being an instant or sorcery (CR 715.3b).
    #[cold]
    fn exile_instants_cast(&mut self, p: PlayerId, cards: &[ObjId]) {
        let Some(mut e) = self.exile_casts.take() else {
            return;
        };
        for card in cards {
            let face = e
                .transformed
                .iter()
                .find(|(c, _)| c == card)
                .map_or(self.objects[*card].def, |(_, f)| *f);
            let t = self.pool.get(face).types;
            let instant = t.contains(crate::card::CardType::Instant)
                || t.contains(crate::card::CardType::Sorcery);
            for r in &mut e.effect_riders {
                if r.0 == p && r.1 == *card {
                    r.2.exile = instant;
                }
            }
            for q in &mut e.pending {
                if q.1 == *card && q.2 == AltCast::FreeExile && !instant {
                    q.2 = AltCast::Free;
                }
            }
        }
        self.exile_casts = Some(e);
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
            && self.done_once(key, ctx.controller)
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
            AmongCost::Life => AltCast::PayLife,
            AmongCost::One => AltCast::PayOne,
        };
        // "You may play that card without paying its mana cost": a land is
        // played (CR 305.1: on the controller's turn, with a land play
        // left), from wherever it is.
        if cost == AmongCost::PlayFree
            && !exiled
            && let Some(card) = ctx.created.filter(|id| {
                self.objects.get(*id).is_some_and(|o| {
                    matches!(o.zone, Zone::Library | Zone::Exile | Zone::Graveyard)
                        && self.played_as_land(p, *id)
                })
            })
        {
            ctx.did = self.play_or_cast_free(p, card, card, alt);
            return;
        }
        let cap = mv.map(|n| self.eval_num(n, ctx));
        // "if the two spells have the same mana value" (Powerbalance): the
        // count as the effect happens.
        let filled = filter
            .and_then(|f| f.status.bound.map(|b| (f, b)))
            .map(|(f, b)| {
                let mut g = f.clone();
                let v = self.eval_num(b.n, ctx);
                GameState::fill_bound(&mut g, v);
                g
            });
        let filter = filled.as_ref().or(filter);
        let source = ctx.source;
        // "the exiled cards"; also the milled ones ("target opponent mills
        // five cards. You may cast an instant or sorcery spell from among
        // them", Jace's Mindseeker), still in the graveyard (or in exile,
        // under Rest in Peace; CR 701.17c).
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
                        o.zone == Zone::Exile || *milled && o.zone == Zone::Graveyard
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
        // Each card is judged as each spell it could be cast as: itself,
        // its Adventure or Omen, a split card's half (CR 715.3a, 709.3a).
        let allowed = |st: &Self, id: ObjId, face: crate::card::CardRef| -> bool {
            let o = &st.objects[id];
            let own = face == o.def && st.pool.get(face).layout != Layout::Split;
            if !matches!(
                o.zone,
                Zone::Exile | Zone::Library | Zone::Hand | Zone::Graveyard
            ) {
                return false;
            }
            let mv = if own {
                st.mana_value(o)
            } else {
                st.pool.get(face).mana_cost.mana_value()
            };
            if cap.is_some_and(|c| if below { mv >= c } else { mv > c }) {
                return false;
            }
            if let Some(f) = filter {
                let chars = if own {
                    st.card_characteristics(o)
                } else {
                    st.spell_chars(face, p)
                };
                if !(mv_fits(f, mv)
                    && crate::card::generic_cost_fits(f, &st.pool.get(face).mana_cost)
                    && f.matches(id, p, &chars, Some(source), Some(p)))
                {
                    return false;
                }
            }
            // "by discarding a card": a card to discard (CR 118.3), beside
            // any the spell's own additional cost takes (CR 118.9d).
            cost != AmongCost::Discard
                || !st.discard_candidates(p, None, id).is_empty()
                    && st.own_cost_beside(
                        p,
                        id,
                        st.pool.get(face),
                        &crate::card::GraveRider::a_discard(),
                    )
        };
        // For an alternative cost too when its costs are paid (CR 118.9a).
        let casts = |st: &Self, id: ObjId| -> Vec<EffectCast> {
            st.effect_casts(p, id, alt, &|st, f| allowed(st, id, f))
        };
        let (castable, rest): (Vec<(ObjId, ObjId)>, Vec<_>) = cards
            .into_iter()
            .partition(|(id, _)| !casts(self, *id).is_empty());
        // Those only a spell cast before them could make castable
        // ("Counter target spell").
        let mut later: Vec<(ObjId, ObjId)> = rest
            .into_iter()
            .filter(|(id, _)| {
                self.resolving_cast_faces(*id)
                    .iter()
                    .any(|f| !self.pool.get(*f).is_land() && allowed(self, *id, *f))
            })
            .collect();
        // Each card in turn, until as many as allowed are chosen ("up to
        // two"; one for "that card").
        let most = if exiled {
            count.map_or(usize::MAX, usize::from)
        } else {
            1
        };
        let mut chosen: Vec<(ObjId, ObjId, crate::card::CardRef)> = Vec::new();
        for (card, s) in castable {
            if chosen.len() >= most {
                break;
            }
            let ways = casts(self, card);
            if self.ask_effect_cast(p, s, &ways) {
                let face = self.choose_effect_cast(p, card, &ways);
                chosen.push((card, s, face));
            }
        }
        ctx.did = !chosen.is_empty();
        if chosen.is_empty() {
            return;
        }
        // "A spell you cast this way can be the target of a later spell you
        // cast this way." (Etali, Primal Storm's ruling: Twincast, with
        // Lightning Strike cast before it).
        if !later.is_empty() && chosen.len() < most {
            let first: Vec<_> = chosen.iter().map(|(c, _, f)| (*c, *f)).collect();
            let mut then = self.as_if_cast(p, &first);
            while chosen.len() < most {
                let Some(i) = later
                    .iter()
                    .position(|(id, _)| !casts(&then, *id).is_empty())
                else {
                    break;
                };
                let (card, s) = later.remove(i);
                let ways = casts(&then, card);
                if self.ask_effect_cast(p, s, &ways) {
                    let face = self.choose_effect_cast(p, card, &ways);
                    then.suppose_cast(p, card, face);
                    chosen.push((card, s, face));
                }
            }
        }
        if let Some((source, ability)) = once {
            self.done_this_turn.push((source, ability, p));
        }
        // The last pending is cast first: the first chosen goes last. The
        // caster orders them as the resolution ends
        // (`order_pending_casts`).
        let e = self.exile_casts.get_or_insert_with(Box::default);
        for (card, ..) in chosen.into_iter().rev() {
            e.pending.push((p, card, alt));
        }
    }

    /// "You may play the exiled card without paying its mana cost" for a
    /// card with a land face (hideaway, CR 702.75): played as the ability
    /// resolves, on the controller's own turn with a land play left (CR
    /// 305.1, 305.2; timing otherwise ignored). A modal double-faced card's
    /// player chooses the face, a spell or a land (CR 712.12). Whether the
    /// cards were dealt with here, so a card that can only be cast goes on
    /// to `cast_free`.
    fn play_free_land(
        &mut self,
        ctx: &mut EffectCtx,
        what: Option<Recipient>,
        alt: AltCast,
    ) -> bool {
        let Some(r) = what else {
            return false;
        };
        let p = ctx.controller;
        let mut cards: Vec<ObjId> = Vec::new();
        for target in self.recipients(ctx, r) {
            // In exile, revealed on the library (Djinn of Wishes) or a
            // target in the graveyard (Horde of Notions).
            if let Target::Object(card) = target
                && self.objects.get(card).is_some_and(|o| {
                    matches!(o.zone, Zone::Exile | Zone::Library | Zone::Graveyard)
                })
                && self.played_as_land(p, card)
            {
                cards.push(card);
            }
        }
        if cards.is_empty() {
            return false;
        }
        ctx.did = false;
        for card in cards {
            ctx.did |= self.play_or_cast_free(p, card, card, alt);
        }
        true
    }

    /// Whether an effect that lets `p` play `card` treats it as a land: its
    /// front face is one, or `p` may play its land back face now.
    pub(super) fn played_as_land(&self, p: PlayerId, card: ObjId) -> bool {
        self.pool.get(self.objects[card].def).is_land()
            || !self.playable_land_faces(p, card).is_empty()
    }

    /// The land faces `p` may play `card` as while a spell or ability that
    /// lets them resolves: the front, or the back of a modal double-faced
    /// card (CR 712.12).
    pub(super) fn playable_land_faces(
        &self,
        p: PlayerId,
        card: ObjId,
    ) -> SmallVec<[crate::card::CardRef; 2]> {
        let front = Some(self.objects[card].def).filter(|d| self.pool.get(*d).is_land());
        front
            .into_iter()
            .chain(self.land_back(card))
            .filter(|land| self.may_play_land_face_resolving(p, card, *land))
            .collect()
    }

    /// `p` plays `card` as its land face `land`.
    fn play_as_land(&mut self, p: PlayerId, card: ObjId, land: crate::card::CardRef) {
        let from = self.objects[card].zone;
        self.objects[card].def = land;
        let new = self.put_onto_battlefield(card, p);
        self.land_played(p, new, from);
    }

    /// `p` plays `card` as a land, choosing the face if either will do.
    pub(super) fn play_as_a_land(&mut self, p: PlayerId, card: ObjId) {
        let lands = self.playable_land_faces(p, card);
        if lands.is_empty() {
            return;
        }
        let pick = self.pick_played_face(p, card, &[], &lands);
        self.play_as_land(p, card, lands[pick]);
    }

    /// Which of `card`'s faces `p` plays: an index into `spells`, then
    /// `lands`. Not asked about a single one.
    fn pick_played_face(
        &mut self,
        p: PlayerId,
        card: ObjId,
        spells: &[crate::card::CardRef],
        lands: &[crate::card::CardRef],
    ) -> usize {
        let n = spells.len() + lands.len();
        if n < 2 {
            return 0;
        }
        let name = |f: &crate::card::CardRef| &self.pool.get(*f).name;
        let labels = spells
            .iter()
            .map(|f| format!("cast {}", name(f)))
            .chain(lands.iter().map(|f| format!("play {}", name(f))))
            .collect();
        let def = self.objects[card].def;
        self.choose_mid_labeled(
            p,
            DecisionKind::ChooseOption { def },
            (0..n).map(Choice::Mode).collect(),
            labels,
        )
    }

    /// "You may play that card without paying its mana cost" for a card with
    /// a land face: `p` chooses whether to, the decision naming `shown`,
    /// then which face, a spell (cast as the resolution finishes) or a land.
    /// Whether it was played or will be cast.
    pub(super) fn play_or_cast_free(
        &mut self,
        p: PlayerId,
        card: ObjId,
        shown: ObjId,
        alt: AltCast,
    ) -> bool {
        let lands = self.playable_land_faces(p, card);
        let mut spells = self.castable_faces(p, card, alt);
        spells.retain(|f| !self.pool.get(*f).is_land());
        if lands.is_empty() && spells.is_empty()
            || self.choose_mid(
                p,
                DecisionKind::CastFromExile { card: shown },
                vec![Choice::Accept, Choice::Decline],
            ) != 0
        {
            return false;
        }
        let pick = self.pick_played_face(p, card, &spells, &lands);
        if let Some(face) = spells.get(pick) {
            self.choose_cast_face(p, card, &[*face]);
            self.exile_casts
                .get_or_insert_with(Box::default)
                .pending
                .push((p, card, alt));
        } else {
            self.play_as_land(p, card, lands[pick - spells.len()]);
        }
        true
    }
}
