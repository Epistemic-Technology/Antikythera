//! Effects that let a player cast or play cards, or stop them: permissions
//! and prohibitions for the turn, casting as the effect resolves, cost
//! changes for coming spells, and suspend, cascade and their kin.

use crate::card::{BanUntil, CounterKind, Effect, ExileCast, Layout, Num, ObjFilter, Recipient};
use crate::decision::{Choice, DecisionKind};
use crate::engine::casting::EffectCtx;
use crate::event::Event;
use crate::ids::{ObjId, PlayerId};
use crate::state::{AltCast, Duration, GameState, ObjKind, Target, Zone};
use smallvec::SmallVec;

impl GameState {
    /// `Effect::SuspendSpell`.
    pub(in crate::engine::casting) fn suspend_spell_effect(&mut self, ctx: &mut EffectCtx, n: u32) {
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
        let new = self.move_object(spell, Zone::Exile, true);
        if let Some(o) = self.objects.get_mut(new) {
            o.alt = AltCast::Suspended;
            o.add_counters(CounterKind::Time, n);
            self.suspended_count += 1;
        }
    }

    /// `Effect::SuspendCard`.
    pub(in crate::engine::casting) fn suspend_card_effect(
        &mut self,
        ctx: &mut EffectCtx,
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
    pub(in crate::engine::casting) fn suspend_self_effect(&mut self, ctx: &mut EffectCtx, n: u32) {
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
        let new = self.move_object(spell, Zone::Exile, true);
        if let Some(o) = self.objects.get_mut(new) {
            o.alt = AltCast::Suspended;
            o.add_counters(CounterKind::Time, n);
            self.suspended_count += 1;
        }
    }

    /// `Effect::CastBan`.
    pub(in crate::engine::casting) fn cast_ban_effect(
        &mut self,
        ctx: &mut EffectCtx,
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
    pub(in crate::engine::casting) fn extra_land_plays_effect(
        &mut self,
        ctx: &mut EffectCtx,
        n: u32,
    ) {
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
        ctx: &mut EffectCtx,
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
        ctx: &mut EffectCtx,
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
        ctx: &mut EffectCtx,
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
        ctx: &mut EffectCtx,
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
        ctx: &mut EffectCtx,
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
        ctx: &mut EffectCtx,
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
                    &self.base_characteristics(o),
                    Some(ctx.source),
                    Some(p),
                )
            })
            .collect();
        if matches!(effect, Effect::GrantFlashbackAll(_)) {
            self.granted_flashback.extend(cards);
        } else if matches!(effect, Effect::GrantGraveyardPlay(_)) {
            let (lands, spells): (Vec<ObjId>, Vec<ObjId>) = cards
                .into_iter()
                .partition(|id| self.pool.get(self.objects[*id].def).is_land());
            self.granted_graveyard_play.extend(lands);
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
            } else if self.exile_castable(p, card, AltCast::Free) {
                // "casts it ... if able": no choice offered.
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
        if *play && self.play_free_land(ctx, *what) {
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
    pub(in crate::engine::casting) fn may_play_card_effect(
        &mut self,
        ctx: &mut EffectCtx,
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
                one_of: *one,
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
        ctx: &mut EffectCtx,
        kind: ExileCast,
    ) {
        // CR 702.94a: a miracle card is cast from the hand.
        let from = if kind == crate::card::ExileCast::Miracle {
            Zone::Hand
        } else {
            Zone::Exile
        };
        let Some(card) = self
            .current_object(ctx.source)
            .filter(|c| self.objects[*c].zone == from)
        else {
            return;
        };
        let alt = match kind {
            crate::card::ExileCast::Miracle => {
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
        if !self.offer_exile_cast(card, alt) && kind == crate::card::ExileCast::Madness {
            self.move_object(card, Zone::Graveyard, true);
        }
    }

    /// `Effect::SuspendTick`.
    pub(in crate::engine::casting) fn suspend_tick_effect(&mut self, ctx: &mut EffectCtx) {
        let Some(card) = self
            .current_object(ctx.source)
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
    pub(in crate::engine::casting) fn discover_effect(&mut self, ctx: &mut EffectCtx, n: Num) {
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
        ctx: &mut EffectCtx,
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

    /// `Effect::PlotOnResolve`.
    pub(in crate::engine::casting) fn plot_on_resolve_effect(
        &mut self,
        ctx: &mut EffectCtx,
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
    pub(in crate::engine::casting) fn may_cast_this_from_exile_effect(
        &mut self,
        ctx: &mut EffectCtx,
    ) {
        // CR 702.185a: the warped permanent is exiled; its owner may
        // cast it from exile on a later turn.
        // CR 601.3: "You may cast this card for as long as it remains
        // exiled."
        if let Some(card) = self.source_in_exile(ctx) {
            self.exile_casts
                .get_or_insert_with(Box::default)
                .playable
                .push(crate::state::PlayableExile {
                    one_of: false,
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
    pub(in crate::engine::casting) fn warp_exile_effect(&mut self, ctx: &mut EffectCtx) {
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
                        one_of: false,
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
        ctx: &mut EffectCtx,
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
        for new in exiled {
            let e = self.exile_casts.get_or_insert_with(Box::default);
            e.riders |= !rider.is_none();
            e.playable.push(crate::state::PlayableExile {
                one_of: false,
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
                faces: crate::state::PlayableExile::FACES_ALL,
                rider: *rider,
            });
        }
    }
}
