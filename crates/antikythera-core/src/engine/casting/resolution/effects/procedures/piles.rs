//! Procedures over cards dug out of libraries and piles of exiled cards.

use crate::card::{CardType, CastRider, CounterKind, ExileFace, NameId, PlayUntil, Procedure};
use crate::decision::{Choice, DecisionKind};
use crate::engine::casting::EffectCtx;
use crate::ids::{ObjId, PlayerId};
use crate::state::{Characteristics, GameState, ObjKind, PlayableExile, Target, Zone};

fn permanent_card(c: &Characteristics) -> bool {
    !c.types.contains(CardType::Instant) && !c.types.contains(CardType::Sorcery)
}

impl GameState {
    /// The procedures of this module: `it` and `them` are the object and
    /// the player `who` names.
    #[allow(clippy::too_many_lines)] // one arm per procedure
    pub(super) fn piles_procedure(
        &mut self,
        ctx: &mut EffectCtx,
        what: Procedure,
        it: Option<ObjId>,
        them: Option<PlayerId>,
    ) {
        use Procedure as P;
        let me = ctx.controller;
        match what {
            P::ExilePermanentsPerMutation => {
                // CR 608.2h: a creature that has left counts as this
                // trigger last saw it.
                let n = if self.is_in(ctx.source, Zone::Battlefield) {
                    self.times_mutated(ctx.source)
                } else {
                    ctx.trigger_amount
                };
                let found = self.exile_until(me, n as usize, permanent_card);
                self.enter_all(found.into_iter().map(|c| (c, me)).collect(), false);
            }
            P::ExileUntilNonlandPermanent => {
                let found = self.exile_until(me, 1, |c| permanent_card(c) && !c.is_land());
                if let Some(c) = found.first().copied() {
                    if self.asks_may(me, ctx) {
                        self.enter_all(vec![(c, me)], false);
                    } else {
                        self.put_in_hand(c);
                    }
                }
            }
            P::GuildFeud => {
                let mut entered = Vec::new();
                for p in them.into_iter().chain([me]) {
                    let top = self.reveal_top_of(p, 3);
                    if let Some(c) = self.pick_one(p, &top, true, Characteristics::is_creature) {
                        self.enter_all(vec![(c, p)], false);
                        entered.extend(
                            self.current_object(c)
                                .filter(|n| self.is_in(*n, Zone::Battlefield)),
                        );
                    }
                    let rest = self.still_in(&top, Zone::Library);
                    self.move_all(rest, Zone::Graveyard);
                }
                if let [a, b] = entered[..] {
                    self.fight(a, b);
                }
            }
            P::OwnerShufflesFindsName => {
                ctx.did = false;
                if !self.is_in(ctx.source, Zone::Battlefield) {
                    return;
                }
                let owner = self.objects[ctx.source].owner;
                let new = self.move_object(ctx.source, Zone::Library, false);
                // Sent elsewhere instead, that player didn't shuffle it in
                // (a token did, CR 111.7).
                if self.objects.get(new).is_some_and(|o| {
                    !matches!(o.zone, Zone::Library)
                        && (o.kind != ObjKind::Token || o.zone != Zone::Command)
                }) {
                    return;
                }
                self.shuffle_library(owner);
                ctx.did = true;
                let pool = std::sync::Arc::clone(&self.pool);
                let (seen, found) = self.reveal_until_card(owner, |c| {
                    c.name != NameId::NONE && pool.name_text(c.name) == "Mirror-Mad Phantasm"
                });
                if let Some(c) = found {
                    self.enter_all(vec![(c, owner)], false);
                }
                let rest: Vec<ObjId> = seen
                    .into_iter()
                    .filter(|c| Some(*c) != found && self.is_in(*c, Zone::Library))
                    .collect();
                self.move_all(rest, Zone::Graveyard);
            }
            P::ExileTopsPlayOne => {
                let cards = self.exile_each_top();
                let group = cards.first().copied();
                for c in cards {
                    self.permit_one_of(
                        ctx,
                        c,
                        group,
                        false,
                        false,
                        PlayableExile::FACES_ALL,
                        CastRider {
                            life: true,
                            ..CastRider::default()
                        },
                    );
                }
            }
            P::ExileTopsCollected => {
                for c in self.exile_each_top() {
                    if let Some(o) = self.objects.get_mut(c) {
                        o.add_counters(CounterKind::Collection, 1);
                    }
                    self.exiled_by.push((c, me));
                }
                self.bump();
                self.cbump();
            }
            P::ExileCheapCreaturesUntil => {
                let cards: Vec<ObjId> = self
                    .player(me)
                    .graveyard
                    .iter()
                    .copied()
                    .filter(|c| {
                        self.card_chars(*c).is_creature() && self.mana_value(&self.objects[*c]) <= 3
                    })
                    .collect();
                // CR 610.3a: gone already, nothing is exiled.
                if !self.is_in(ctx.source, Zone::Battlefield) {
                    return;
                }
                let together = self.begin_together(cards.len());
                for c in cards {
                    let new = self.exile_with_this(ctx.source, c);
                    if let Some(l) = self
                        .linked_exiles
                        .iter_mut()
                        .find(|l| l.source == ctx.source && l.card == new)
                    {
                        l.until = true;
                        l.to_graveyard = true;
                    }
                }
                self.end_together(together);
            }
            P::CastExiledCreatureFree => {
                let cards: Vec<ObjId> = self.exiled_with(ctx.source).collect();
                let filter = crate::card::ObjFilter {
                    types: crate::card::TypeSet::of([CardType::Creature]),
                    ..crate::card::ObjFilter::default()
                };
                let fit: Vec<(ObjId, u8)> = cards
                    .into_iter()
                    .filter_map(|c| {
                        self.permitted_faces(&filter, c, ctx.source, me)
                            .map(|f| (c, f))
                    })
                    .collect();
                let group = fit.first().map(|(c, _)| *c);
                for (c, faces) in fit {
                    self.permit_one_of(ctx, c, group, true, true, faces, CastRider::default());
                }
            }
            P::HatchOneOfThree => {
                let top = self.look_at(me, me, 3);
                if let Some(c) = self.pick_from(me, &top) {
                    let new = self.move_object(c, Zone::Exile, false);
                    if self.is_in(new, Zone::Exile) {
                        self.objects[new].add_counters(CounterKind::Hatching, 1);
                        self.turn_face_down_in_exile(new, ExileFace::Look, me);
                        self.bump();
                    }
                }
                let rest = self.still_in(&top, Zone::Library);
                let order = self.put_in_order(me, rest);
                for c in order {
                    let new = self.move_object(c, Zone::Library, false);
                    if let Some(o) = self.objects.get_mut(new) {
                        o.revealed |= 1 << me.index().min(7);
                    }
                }
            }
            P::PrisonImprint => {
                let Some(p) = them else { return };
                if !self.asks_may(me, ctx) {
                    return;
                }
                self.reveal_hand(p);
                let hand = self.player(p).hand.clone();
                if let Some(c) = self.pick_one(me, &hand, false, |c| !c.is_land()) {
                    self.exile_with_this(ctx.source, c);
                }
            }
            P::MemoryTokens => {
                if let Some(c) = it.filter(|c| self.is_in(*c, Zone::Graveyard)) {
                    let new = self.move_object(c, Zone::Exile, false);
                    if self.is_in(new, Zone::Exile) {
                        self.objects[new].add_counters(CounterKind::Memory, 1);
                        self.bump();
                    }
                }
                ctx.created_tokens.clear();
                let cards: Vec<ObjId> = self
                    .player(me)
                    .exile
                    .iter()
                    .copied()
                    .filter(|c| {
                        let o = &self.objects[*c];
                        o.kind == ObjKind::Card
                            && !o.exiled_face_down()
                            && o.counters(CounterKind::Memory) > 0
                            && self.card_chars(*c).is_creature()
                    })
                    .collect();
                for c in cards {
                    let t = self.create_token_copy(c, me, None, true);
                    if self.is_in(t, Zone::Battlefield) {
                        ctx.created_tokens.push(t);
                    }
                }
                self.created_attack_effect(ctx, &crate::card::Effect::CreatedAttack);
            }
            P::CountersOnKin => {
                // The card exiled this way, as it is in exile.
                let Some(card) = it.or(ctx.created) else {
                    return;
                };
                if !self.objects.contains_key(card) {
                    return;
                }
                let kin = self.card_chars(card);
                let mine: Vec<ObjId> = self
                    .creatures_of(me)
                    .filter(|c| {
                        *c != ctx.source
                            && self
                                .characteristics(*c)
                                .is_some_and(|k| k.shares_creature_type(&kin))
                    })
                    .collect();
                for c in mine {
                    self.add_counters(c, CounterKind::PlusOnePlusOne, 1);
                }
            }
            P::SearchTheCity => {
                let name = ctx.trigger_obj.and_then(|o| {
                    self.objects
                        .get(o)
                        .filter(|x| x.zone == Zone::Stack || x.zone == Zone::Battlefield)
                        .map(|x| self.printed(x.def).name)
                        .or_else(|| self.lki.get(&o).map(|l| l.characteristics.name))
                });
                if let Some(name) = name {
                    let pool = std::sync::Arc::clone(&self.pool);
                    let same: Vec<ObjId> = self
                        .exiled_with(ctx.source)
                        .filter(|c| pool.shares_name(self.card_chars(*c).name, name))
                        .collect();
                    if let Some(c) = self.pick_or_stop(me, &same, Choice::Decline) {
                        self.put_in_hand(c);
                    }
                }
                if self.exiled_with(ctx.source).next().is_none()
                    && self.is_in(ctx.source, Zone::Battlefield)
                    && self.objects[ctx.source].controller == me
                {
                    self.sacrifice(ctx.source);
                    if !self.is_in(ctx.source, Zone::Battlefield) {
                        self.extra_turns.push(me);
                    }
                }
            }
            P::ExileOneOpposing => {
                // Those it blocked or was blocked by as this triggered (CR
                // 603.10), still on the battlefield.
                let Some(host) = ctx.trigger_obj else { return };
                let mut foes: Vec<ObjId> = Vec::new();
                for b in self
                    .blocks_this_turn
                    .iter()
                    .filter(|b| b.combat == self.combats_this_turn)
                {
                    let foe = if b.attacker == host {
                        b.blocker
                    } else if b.blocker == host {
                        b.attacker
                    } else {
                        continue;
                    };
                    if !foes.contains(&foe) {
                        foes.push(foe);
                    }
                }
                let foes = self.still_in(&foes, Zone::Battlefield);
                if let Some(c) = self.pick_or_stop(me, &foes, Choice::Decline) {
                    self.exile_with_this(ctx.source, c);
                }
            }
            P::UntapYoursTapTheirs => {
                let chosen: Vec<ObjId> = ctx
                    .targets
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| ctx.legal.get(*i).copied().unwrap_or(true))
                    .filter_map(|(_, t)| match t {
                        Target::Object(id) => Some(*id),
                        Target::Player(_) => None,
                    })
                    .collect();
                let (mine, theirs): (Vec<ObjId>, Vec<ObjId>) = self
                    .still_in(&chosen, Zone::Battlefield)
                    .into_iter()
                    .partition(|c| self.objects[*c].controller == me);
                for c in mine {
                    self.untap(c);
                }
                for c in theirs {
                    self.tap(c);
                }
            }
            P::PowerDamageByItsController => {
                let Some(source) = ctx.trigger_obj else {
                    return;
                };
                let last = |st: &Self| {
                    st.objects
                        .get(source)
                        .filter(|o| o.zone == Zone::Battlefield)
                        .map(|o| {
                            (
                                o.controller,
                                st.characteristics(source).map_or(0, |c| c.power),
                            )
                        })
                        .or_else(|| {
                            st.lki
                                .get(&source)
                                .map(|l| (l.object.controller, l.characteristics.power))
                        })
                };
                let Some((p, power)) = last(self) else { return };
                let to = it.map(Target::Object).or_else(|| them.map(Target::Player));
                if let Some(to) = to
                    && self.asks_may(p, ctx)
                {
                    self.deal_damage(source, to, u32::try_from(power).unwrap_or(0), false);
                }
            }
            P::EachPaysLifeInTurns => {
                // "Starting with you", also on another player's turn.
                let mut order = self.in_turn_order();
                if let Some(i) = order.iter().position(|p| *p == me) {
                    order.rotate_left(i);
                }
                let mut paid: Vec<(PlayerId, u32)> = order.iter().map(|p| (*p, 0)).collect();
                // Round the table until every player in a row pays nothing.
                let (mut i, mut quiet) = (0, 0);
                while quiet < order.len() {
                    let p = order[i];
                    let most = if self.life_cant_change(p) {
                        0
                    } else {
                        u32::try_from(self.payable_life(p).max(0)).unwrap_or(0)
                    };
                    let n = if most == 0 {
                        0
                    } else {
                        self.pick_number(p, ctx, 0, most)
                    };
                    let n = u32::try_from(n).unwrap_or(0);
                    if n == 0 {
                        quiet += 1;
                    } else {
                        quiet = 0;
                        self.pay_life(p, i32::try_from(n).unwrap_or(0));
                        paid[i].1 += n;
                    }
                    i = (i + 1) % order.len();
                }
                self.life_paid_round = paid;
            }
            P::NoteCreatureType => {
                let noted: Vec<crate::card::Subtype> = self
                    .noted_types
                    .iter()
                    .filter(|(o, _)| *o == ctx.source)
                    .map(|(_, t)| *t)
                    .collect();
                let options: Vec<Choice> = (0..self.pool.subtype_count())
                    .filter_map(|i| u16::try_from(i).ok().map(crate::card::Subtype))
                    .filter(|t| t.is_creature_type() && !noted.contains(t))
                    .map(Choice::Subtype)
                    .collect();
                if options.is_empty() {
                    return;
                }
                let k = self.choose_mid(me, DecisionKind::ChooseType, options.clone());
                if let Some(Choice::Subtype(t)) = options.get(k) {
                    self.noted_types.push((ctx.source, *t));
                    ctx.chosen = crate::state::Chosen::Subtype(*t);
                }
            }
            P::ReturnBothUnderYou => {
                // The targeted card, still in the graveyard, and the
                // sacrificed one, still where it went (its ruling: another
                // public zone too); a token is no card.
                let mut cards: Vec<ObjId> = ctx
                    .trigger_obj
                    .into_iter()
                    .filter(|c| self.is_in(*c, Zone::Graveyard))
                    .collect();
                let paid = usize::try_from(ctx.trigger_amount)
                    .ok()
                    .and_then(|n| n.checked_sub(1))
                    .and_then(|i| self.remembered_exiles.get(i).cloned())
                    .unwrap_or_default();
                cards.extend(paid.into_iter().filter(|c| {
                    self.objects.get(*c).is_some_and(|o| {
                        o.kind == ObjKind::Card
                            && matches!(o.zone, Zone::Graveyard | Zone::Exile | Zone::Command)
                    })
                }));
                self.enter_all(cards.into_iter().map(|c| (c, me)).collect(), false);
            }
            P::ThoseCounterKindsOn => {
                let Some(to) = it.filter(|c| self.is_in(*c, Zone::Battlefield)) else {
                    return;
                };
                let kinds: Vec<CounterKind> = self
                    .counter_kinds
                    .iter()
                    .take(32)
                    .enumerate()
                    .filter(|(i, _)| ctx.trigger_amount & (1 << i) != 0)
                    .map(|(_, k)| *k)
                    .collect();
                for k in kinds {
                    self.add_counters(to, k, 1);
                }
            }
            _ => unreachable!("not a procedure of this module"),
        }
    }

    /// Exile cards from the top of `p`'s library until `n` that are `ok`
    /// are exiled, or none are left: those, in exile.
    fn exile_until(
        &mut self,
        p: PlayerId,
        n: usize,
        ok: impl Fn(&Characteristics) -> bool,
    ) -> Vec<ObjId> {
        let mut found = Vec::new();
        while found.len() < n {
            let Some(top) = self.player(p).library.last().copied() else {
                break;
            };
            let fits = ok(&self.card_chars(top));
            let new = self.move_object(top, Zone::Exile, false);
            if self.is_in(top, Zone::Library) {
                break;
            }
            if fits && self.is_in(new, Zone::Exile) {
                found.push(new);
            }
        }
        found
    }

    /// Exile the top card of each player's library at once: those exiled.
    fn exile_each_top(&mut self) -> Vec<ObjId> {
        let tops: Vec<ObjId> = self
            .in_turn_order()
            .into_iter()
            .filter_map(|p| self.player(p).library.last().copied())
            .collect();
        let together = self.begin_together(tops.len());
        let new: Vec<ObjId> = tops
            .into_iter()
            .map(|c| self.move_object(c, Zone::Exile, false))
            .collect();
        self.end_together(together);
        self.still_in(&new, Zone::Exile)
    }

    /// The controller may play (`cast_only`: only cast) the exiled `card`
    /// this turn, one of the cards of `group`.
    #[allow(clippy::too_many_arguments)] // the permission's own fields
    fn permit_one_of(
        &mut self,
        ctx: &EffectCtx,
        card: ObjId,
        group: Option<ObjId>,
        cast_only: bool,
        free: bool,
        faces: u8,
        rider: CastRider,
    ) {
        let own_ends = if self.active_player == ctx.controller {
            2
        } else {
            1
        };
        let e = self.exile_casts.get_or_insert_with(Box::default);
        e.riders |= !rider.is_none();
        e.playable.push(PlayableExile {
            one_of: group,
            two: false,
            card,
            player: ctx.controller,
            until: PlayUntil::ThisTurn,
            cond: None,
            own_ends,
            cast_only,
            free,
            source: ctx.source,
            adventure: false,
            faces,
            rider,
        });
    }
}
