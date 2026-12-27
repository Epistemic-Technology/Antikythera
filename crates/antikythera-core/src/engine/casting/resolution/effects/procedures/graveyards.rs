//! Procedures that take cards from graveyards, exile and libraries, or have
//! them cast from there as the effect resolves (CR 608.2g).

use super::instant_or_sorcery;
use crate::card::{
    CardType, CastFreeFrom, CastFreeMore, CastRider, CounterKind, Effect, Layout, Modification,
    NameId, PlayUntil, Procedure, PtValue, Recipient, SpendAs, ThisWay,
};
use crate::decision::{Choice, DecisionKind};
use crate::engine::casting::EffectCtx;
use crate::ids::{ObjId, PlayerId};
use crate::state::{AltCast, Characteristics, GameState, ObjKind, PlayableExile, Target, Zone};

fn creature_or_planeswalker(c: &Characteristics) -> bool {
    c.is_creature() || c.types.contains(CardType::Planeswalker)
}

impl GameState {
    /// The procedures of this module; `named` is what `who` names.
    #[allow(clippy::too_many_lines)] // one arm per procedure
    pub(super) fn graveyards_procedure(
        &mut self,
        ctx: &mut EffectCtx,
        what: Procedure,
        named: &[Target],
    ) {
        use Procedure as P;
        let me = ctx.controller;
        let players: Vec<PlayerId> = named
            .iter()
            .filter_map(|t| match t {
                Target::Player(p) => Some(*p),
                Target::Object(_) => None,
            })
            .collect();
        let it = named.iter().find_map(|t| match t {
            Target::Object(id) => Some(*id),
            Target::Player(_) => None,
        });
        let them = players.first().copied();
        match what {
            P::ReturnOneTwoThree => {
                let mut chosen = Vec::new();
                for n in 1..=3 {
                    let of: Vec<ObjId> = self
                        .player(me)
                        .graveyard
                        .iter()
                        .copied()
                        .filter(|c| self.mana_value(&self.objects[*c]) == n)
                        .collect();
                    chosen.extend(self.pick_one(me, &of, false, Characteristics::is_creature));
                }
                self.enter_all(chosen.into_iter().map(|c| (c, me)).collect(), false);
            }
            P::ReturnOtherWarriors => {
                let wanted = ["Klingon", "Warrior"].map(|s| self.pool.subtype_lookup(s));
                let sacrificed: Vec<ObjId> = self.this_way.as_ref().map_or_else(Vec::new, |log| {
                    log.moved
                        .iter()
                        .filter(|m| m.is(ThisWay::Sacrificed))
                        .map(|m| m.new)
                        .collect()
                });
                let cards: Vec<(ObjId, PlayerId)> = self
                    .player(me)
                    .graveyard
                    .iter()
                    .copied()
                    .filter(|id| {
                        let c = self.card_chars(*id);
                        !sacrificed.contains(id)
                            && c.is_creature()
                            && wanted.iter().flatten().any(|s| c.has_subtype(*s))
                    })
                    .map(|id| (id, me))
                    .collect();
                self.enter_all(cards, false);
            }
            P::ExileEveryNamesake => {
                let Some(card) = it else { return };
                let name = self.card_chars(card).name;
                let mut all = vec![card];
                if name != NameId::NONE {
                    let pool = std::sync::Arc::clone(&self.pool);
                    all.extend(self.graveyard_cards(|c| pool.shares_name(c.name, name)));
                    all.extend(self.battlefield.iter().copied().filter(|id| {
                        self.characteristics(*id)
                            .is_some_and(|c| pool.shares_name(c.name, name))
                    }));
                    all.sort_unstable();
                    all.dedup();
                }
                self.move_all(all, Zone::Exile);
            }
            P::TakeLandFromGraveyard => {
                let Some(p) = ctx.targets.iter().enumerate().find_map(|(i, t)| match t {
                    Target::Player(p) if ctx.legal.get(i).copied().unwrap_or(true) => Some(*p),
                    _ => None,
                }) else {
                    return;
                };
                let cards = self.player(p).graveyard.clone();
                if let Some(c) = self.pick_one(me, &cards, false, Characteristics::is_land) {
                    let before = self.battlefield.len();
                    self.enter_all(vec![(c, me)], true);
                    if self.battlefield.len() > before
                        && let Some(new) = self.current_object(c)
                        && self.is_in(new, Zone::Battlefield)
                    {
                        self.objects[new].marks |= crate::state::OBJ_EXILE_ON_LEAVE;
                    }
                }
            }
            P::Annihilation => {
                // CR 608.2h: a Sphere that has left counts as it last was.
                let here = self.is_in(ctx.source, Zone::Battlefield);
                let n = if here {
                    self.objects[ctx.source].counters(CounterKind::Void)
                } else {
                    self.lki
                        .get(&ctx.source)
                        .map_or(0, |l| l.object.counters(CounterKind::Void))
                };
                let small = |id: &ObjId| self.mana_value(&self.objects[*id]) <= n;
                let mut all: Vec<ObjId> = self
                    .battlefield
                    .iter()
                    .copied()
                    .filter(|id| {
                        *id == ctx.source
                            || small(id)
                                && self
                                    .characteristics(*id)
                                    .is_some_and(|c| creature_or_planeswalker(&c))
                    })
                    .collect();
                all.extend(
                    self.graveyard_cards(creature_or_planeswalker)
                        .into_iter()
                        .filter(small),
                );
                self.move_all(all, Zone::Exile);
            }
            P::SearchOneMoreColor => {
                let colors = self.sacrificed_last().map(|(c, _)| c.colors.count());
                let found = self.search_some(me, me, 1, |c| {
                    c.is_creature() && colors.is_some_and(|n| c.colors.count() == n + 1)
                });
                let card = found
                    .first()
                    .map(|c| self.move_object(*c, Zone::Exile, false));
                self.shuffle_library(me);
                if let Some(c) = card.filter(|c| self.is_in(*c, Zone::Exile)) {
                    self.offer_cast(ctx, me, c, true);
                }
            }
            P::SearchPunishCasters => {
                let found = self.search_some(me, me, 1, |c| !c.is_land());
                if let Some(c) = found.first() {
                    self.reveal_in_library(*c);
                    let name = self.card_chars(*c).name;
                    let cast: Vec<PlayerId> = self
                        .casts_this_turn()
                        .filter(|s| self.pool.shares_name(s.chars.name, name))
                        .map(|s| s.caster)
                        .collect();
                    for p in self.in_turn_order() {
                        if p != me && cast.contains(&p) {
                            self.lose_life(p, 6);
                        }
                    }
                }
                self.shuffle_library(me);
            }
            P::ThievesAuction => self.thieves_auction(me),
            P::SearchThreeZones => self.search_three_zones(me),
            P::MayReturnCreatureCard => {
                // All choose in turn order, then the cards enter at once
                // (CR 101.4).
                let mut chosen = Vec::new();
                for p in self.in_turn_order() {
                    if players.contains(&p) {
                        let cards = self.player(p).graveyard.clone();
                        chosen.extend(
                            self.pick_one(p, &cards, true, Characteristics::is_creature)
                                .map(|c| (c, p)),
                        );
                    }
                }
                self.enter_all(chosen, false);
            }
            P::UntapPerGraveyardCard => {
                let Some(p) = them else { return };
                let n = self.player(p).graveyard.len();
                let (tapped, untapped): (Vec<ObjId>, Vec<ObjId>) = self
                    .battlefield
                    .iter()
                    .copied()
                    .partition(|id| self.objects[*id].tapped);
                // One permanent may be chosen for several cards, and an
                // untapped one stays as it is: with one of those about,
                // stopping early is the same as choosing it.
                let (mut own, theirs): (Vec<ObjId>, Vec<ObjId>) = tapped
                    .into_iter()
                    .partition(|id| self.objects[*id].controller == p);
                own.extend(theirs);
                let mut picks = Vec::new();
                if n > 0 && untapped.is_empty() {
                    picks.extend(self.pick_from(p, &own));
                    own.retain(|c| !picks.contains(c));
                }
                picks.extend(self.pick_any(p, own, n - picks.len()));
                for c in picks {
                    self.untap(c);
                }
            }
            P::ReturnForItsOwner => {
                let Some(dead) = ctx.trigger_obj else { return };
                let Some(owner) = self
                    .objects
                    .get(dead)
                    .map(|o| o.owner)
                    .or_else(|| self.lki.get(&dead).map(|l| l.object.owner))
                else {
                    return;
                };
                let cards = self.player(owner).graveyard.clone();
                if let Some(c) = self.pick_one(me, &cards, false, Characteristics::is_creature) {
                    self.enter_all(vec![(c, owner)], false);
                }
            }
            P::RevealTopsCopy => {
                let Some(spell) = ctx.trigger_obj else { return };
                let types = self.spell_types_or_lki(spell);
                let opponents: Vec<PlayerId> = self
                    .in_turn_order()
                    .into_iter()
                    .filter(|p| *p != me)
                    .collect();
                let mut shares = false;
                for p in &opponents {
                    for c in self.reveal_top_of(*p, 1) {
                        shares |= self.card_chars(c).types.intersects(types);
                    }
                }
                if shares {
                    self.copy_spell_object(spell, me, true, None);
                    for p in opponents {
                        self.draw_n(p, 1);
                    }
                } else {
                    self.draw_n(me, 1);
                }
            }
            P::TakeTopCreatureCard => {
                ctx.did = false;
                // CR 508.5: also once it has left combat.
                let p = self.defending_player(ctx.trigger_obj, Some(ctx.source));
                let top = self
                    .player(p)
                    .graveyard
                    .iter()
                    .rev()
                    .copied()
                    .find(|c| self.card_chars(*c).is_creature());
                if let Some(c) = top {
                    self.enter_all(vec![(c, me)], false);
                    ctx.did = !self.is_in(c, Zone::Graveyard);
                }
            }
            P::RevealUntilCastsShuffles => {
                let Some(p) = them else { return };
                let (_, found) = self.reveal_until_card(p, |c| instant_or_sorcery(c.types));
                if let Some(c) = found {
                    self.offer_cast(ctx, p, c, false);
                }
                self.shuffle_library(p);
            }
            P::CastFromTheirSeven => {
                let Some(p) = them else { return };
                let seen = self.reveal_top_of(p, 7);
                // Spell mastery, as the spell resolves (it isn't in the
                // graveyard yet).
                let mastery = self
                    .player(me)
                    .graveyard
                    .iter()
                    .filter(|c| instant_or_sorcery(self.card_chars(**c).types))
                    .count()
                    >= 2;
                let most = if mastery { 2 } else { 1 };
                let cast = self.cast_some_free(me, &seen, most, instant_or_sorcery);
                let rest = self.still_in(&seen, Zone::Library);
                if cast.is_empty() {
                    self.move_all(rest, Zone::Graveyard);
                } else {
                    // "Then that player puts the rest into their
                    // graveyard": once the spells are cast (CR 608.2c), a
                    // card that couldn't be after all with them.
                    self.exile_casts
                        .get_or_insert_with(Box::default)
                        .then_graveyard = rest;
                }
            }
            P::TwoFromTheirSeven => {}
            P::ExileOneFromEach => {
                let mut chosen = Vec::new();
                for p in self.in_turn_order() {
                    let cards = self.player(p).graveyard.clone();
                    chosen.extend(self.pick_one(me, &cards, true, creature_or_planeswalker));
                }
                let together = self.begin_together(chosen.len());
                for c in chosen {
                    self.exile_with_this(ctx.source, c);
                }
                self.end_together(together);
            }
            P::CastExiledAnyColor => {
                let cards: Vec<ObjId> = self.exiled_by(ctx.source, ctx.lent).collect();
                for c in cards {
                    let rider = CastRider {
                        spend: SpendAs::AnyColor,
                        ..CastRider::default()
                    };
                    self.may_cast_until_end_of_turn(ctx, c, None, rider);
                }
            }
            P::NamesakesPlayOne => self.namesakes_play_one(ctx),
            P::PoolSpell => {
                let (Some(p), Some(spell)) = (them, ctx.trigger_obj) else {
                    return;
                };
                // Already gone from the stack: not exiled, so no other
                // spell is cast (its ruling).
                if !self.is_in(spell, Zone::Stack) {
                    return;
                }
                let new = self.exile_with_this(ctx.source, spell);
                if !self.is_in(new, Zone::Exile) {
                    return;
                }
                let others: Vec<ObjId> = self
                    .exiled_by(ctx.source, ctx.lent)
                    .filter(|c| *c != new)
                    .collect();
                self.cast_some_free(p, &others, 1, |_| true);
            }
            P::StormSpell => {
                let (Some(p), Some(spell)) = (them, ctx.trigger_obj) else {
                    return;
                };
                // The spell gone, the rest still happens by what it was
                // (its ruling).
                let types = self.spell_types_or_lki(spell);
                if self.is_in(spell, Zone::Stack) {
                    self.exile_with_this(ctx.source, spell);
                }
                let mut cast = Vec::new();
                while let Some(top) = self.player(p).library.last().copied() {
                    let like = self.card_chars(top).types.intersects(types);
                    let new = self.exile_with_this(ctx.source, top);
                    if self.is_in(top, Zone::Library) {
                        break;
                    }
                    if like {
                        if self.is_in(new, Zone::Exile) && self.offer_cast(ctx, p, new, false) {
                            cast.push(new);
                            self.if_uncast(new, crate::state::IfUncast::LibraryBottom);
                        }
                        break;
                    }
                }
                let rest: Vec<ObjId> = self
                    .exiled_by(ctx.source, ctx.lent)
                    .filter(|c| !cast.contains(c))
                    .collect();
                self.rest_to_bottom(rest);
            }
            P::CastLikeCycled => self.cast_like_cycled(ctx),
            P::RefineFromHand => {
                let hand = self.player(me).hand.clone();
                if let Some(card) = self.pick_one(me, &hand, true, |c| instant_or_sorcery(c.types))
                {
                    let card = self.move_object(card, Zone::Exile, true);
                    if self.is_in(card, Zone::Exile) {
                        self.objects[card].add_counters(CounterKind::Refine, 3);
                        self.refining = true;
                    }
                }
            }
            P::CastOpponentsTops => {
                let tops: Vec<ObjId> = self
                    .in_turn_order()
                    .into_iter()
                    .filter(|p| *p != me)
                    .filter_map(|p| self.player(p).library.last().copied())
                    .collect();
                let together = self.begin_together(tops.len());
                let mut exiled = Vec::new();
                for c in tops {
                    exiled.push(self.move_object(c, Zone::Exile, true));
                }
                self.end_together(together);
                for c in self.still_in(&exiled, Zone::Exile) {
                    let rider = CastRider {
                        spend: SpendAs::AnyColor,
                        ..CastRider::default()
                    };
                    self.may_cast_until_end_of_turn(ctx, c, None, rider);
                }
            }
            P::RefineTurn => {
                if self.is_in(ctx.source, Zone::Exile) {
                    self.remove_exiled_counters(ctx.source, CounterKind::Refine, 1);
                }
            }
            P::RefinedCast => {
                if self.is_in(ctx.source, Zone::Exile) {
                    self.cast_refined(ctx.source, me);
                }
            }
            P::FloodThatLand
            | P::FloodIntoPlains
            | P::FloodIntoSwamp
            | P::FloodIntoMountain
            | P::FloodIntoForest => {
                let Some(land) = named.iter().find_map(|t| match t {
                    Target::Object(id) => Some(*id),
                    Target::Player(_) => None,
                }) else {
                    return;
                };
                if let Some(kind) = what.land() {
                    self.flood_land(ctx, land, kind);
                }
            }
            P::DrainFloods
            | P::DrainFloodsPlains
            | P::DrainFloodsSwamps
            | P::DrainFloodsMountains
            | P::DrainFloodsForests => {
                if what.land().is_some_and(|c| self.all_lands_are(c)) {
                    let lands: Vec<ObjId> = self
                        .battlefield
                        .iter()
                        .copied()
                        .filter(|id| self.characteristics(*id).is_some_and(|c| c.is_land()))
                        .collect();
                    for land in lands {
                        let n = self.objects[land].counters(CounterKind::Flood);
                        if n > 0 {
                            self.remove_counters(land, CounterKind::Flood, n);
                        }
                    }
                }
            }
            P::CastOneMilled => {
                // Every player's (`ctx.milled` holds the last mill's).
                let mut cards: Vec<ObjId> = self.this_way.as_ref().map_or_else(Vec::new, |log| {
                    log.moved
                        .iter()
                        .filter(|m| m.is(ThisWay::Milled))
                        .map(|m| m.new)
                        .collect()
                });
                cards.retain(|c| self.is_in(*c, Zone::Graveyard) || self.is_in(*c, Zone::Exile));
                let group = cards.first().copied();
                for c in cards {
                    self.may_cast_until_end_of_turn(ctx, c, group, CastRider::default());
                }
            }
            P::BaseSpellsYouOwn => {
                let counts = |id: &&ObjId| {
                    let o = &self.objects[**id];
                    !o.exiled_face_down()
                        && (instant_or_sorcery(self.card_chars(**id).types)
                            || self.pool.get(o.def).layout == Layout::Adventure)
                };
                let ps = self.player(me);
                let n = ps.exile.iter().chain(&ps.graveyard).filter(counts).count();
                let x = i32::try_from(n).unwrap_or(i32::MAX);
                // CR 611.2c: the creatures there now.
                for c in self.creatures() {
                    if self.objects[c].controller == me {
                        self.effect_until_end_of_turn(
                            ctx,
                            c,
                            smallvec::smallvec![Modification::SetPt {
                                power: PtValue::Fixed(x),
                                toughness: PtValue::Fixed(x),
                            }],
                        );
                    }
                }
            }
            _ => unreachable!("not a procedure of this module"),
        }
    }

    /// Thieves' Auction: each chosen card enters before the next choice
    /// (its rulings), an Aura attached to something already there. One that
    /// can't enter now can't be picked, but may be later.
    fn thieves_auction(&mut self, me: PlayerId) {
        let all: Vec<ObjId> = self
            .battlefield
            .iter()
            .copied()
            .filter(|id| self.objects[*id].kind != ObjKind::Token)
            .collect();
        self.move_all(all, Zone::Exile);
        let exiled: Vec<ObjId> = self.this_way.as_ref().map_or_else(Vec::new, |log| {
            log.moved
                .iter()
                .filter(|m| m.is(ThisWay::Exiled) && m.from == Zone::Battlefield)
                .map(|m| m.new)
                .collect()
        });
        // CR 730.3c: every card of a merged permanent.
        let mut left: Vec<ObjId> = Vec::new();
        for c in exiled {
            for x in std::iter::once(c).chain(self.merged_siblings(&[], c)) {
                if !left.contains(&x)
                    && self.is_in(x, Zone::Exile)
                    && self.objects[x].kind != ObjKind::Token
                {
                    left.push(x);
                }
            }
        }
        // "Starting with you", also on another player's turn.
        let mut order = self.in_turn_order();
        if let Some(i) = order.iter().position(|p| *p == me) {
            order.rotate_left(i);
        }
        loop {
            let mut any = false;
            for p in &order {
                let fit: Vec<ObjId> = left
                    .iter()
                    .copied()
                    .filter(|c| self.could_enter(*c, *p))
                    .collect();
                let Some(c) = self.pick_from(*p, &fit) else {
                    continue;
                };
                any = true;
                left.retain(|x| *x != c);
                self.enter_all(vec![(c, *p)], true);
            }
            if !any {
                return;
            }
        }
    }

    /// Whether the card `c` could be put onto the battlefield by `p`: a
    /// permanent card (CR 304.4, 307.4), an Aura only with something to
    /// enchant (CR 303.4g).
    fn could_enter(&self, c: ObjId, p: PlayerId) -> bool {
        !instant_or_sorcery(self.pool.get(self.objects[c].def).types) && self.aura_has_host(c, p)
    }

    /// Invasion of Arcavios: a card of the library, the graveyard or the
    /// sideboard (CR 400.11a), put into the hand revealed.
    fn search_three_zones(&mut self, me: PlayerId) {
        let mut cards = self.searchable(me, me);
        cards.extend(self.player(me).graveyard.iter().copied());
        cards.retain(|c| {
            instant_or_sorcery(self.card_chars(*c).types) && self.objects[*c].owner == me
        });
        let mut options: Vec<Choice> = cards
            .iter()
            .map(|c| Choice::Discard {
                card: *c,
                def: self.objects[*c].def,
            })
            .collect();
        // CR 723.4: a controlled player finds nothing outside the game.
        let mut side: Vec<usize> = Vec::new();
        if !self.outside_hidden(me) {
            for (i, d) in self.player(me).sideboard.iter().enumerate() {
                if instant_or_sorcery(self.pool.get(*d).types) {
                    side.push(i);
                    options.push(Choice::Discard {
                        card: ObjId::default(),
                        def: *d,
                    });
                }
            }
        }
        let mut library = true;
        if options.is_empty() {
            self.note_search(me, me);
        } else {
            options.push(Choice::Done);
            let k = self.choose_mid(me, DecisionKind::ChooseCard, options);
            // "If you search your library this way, shuffle.": searched if
            // the card is from there, or if none was found at all (as for
            // `Effect::Search`).
            library = k >= cards.len() + side.len()
                || cards.get(k).is_some_and(|c| self.is_in(*c, Zone::Library));
            if library {
                self.note_search(me, me);
            }
            if let Some(c) = cards.get(k) {
                self.reveal_into_hand(vec![*c]);
            } else if let Some(&i) = side.get(k - cards.len()) {
                let def = self.player_mut(me).sideboard.remove(i);
                // Its object, if sideboard cards are objects.
                if i < self.player(me).outside.len() {
                    let id = self.player_mut(me).outside.remove(i);
                    self.remove_from_game(id);
                }
                let id = self.new_object(def, me, Zone::Hand);
                self.player_mut(me).hand.push(id);
                self.reveal_in_hand(id);
            }
        }
        if library && self.search_cap(me, me) > 0 {
            self.shuffle_library(me);
        }
    }

    // ----- shared steps -----------------------------------------------------

    /// The card types of the spell `id`, as it is or last was.
    fn spell_types_or_lki(&self, id: ObjId) -> crate::card::TypeSet {
        self.objects
            .get(id)
            .filter(|o| o.zone == Zone::Stack)
            .map(|o| self.card_types(o))
            .or_else(|| self.lki.get(&id).map(|l| l.characteristics.types))
            .unwrap_or_default()
    }

    /// Unpredictable Cyclone. A whole library without such a card is put
    /// back in a random order, with no card drawn (its ruling).
    fn cast_like_cycled(&mut self, ctx: &mut EffectCtx) {
        let p = ctx.controller;
        let Some((_, types)) = self.resolving_cycled_card(p) else {
            return;
        };
        let mut rest = Vec::new();
        while let Some(top) = self.player(p).library.last().copied() {
            let like = self.card_chars(top).types.intersects(types);
            self.own_event();
            let new = self.move_object(top, Zone::Exile, false);
            if self.is_in(top, Zone::Library) {
                break;
            }
            if like && self.is_in(new, Zone::Exile) && self.offer_cast(ctx, p, new, false) {
                self.if_uncast(new, crate::state::IfUncast::LibraryBottom);
            } else {
                rest.push(new);
            }
            if like {
                break;
            }
        }
        self.rest_to_bottom(rest);
    }

    /// Quicksilver Fountain. The land is an Island (`kind`, by its color:
    /// its text may have been changed, CR 612.1), and no other land type
    /// (CR 305.7), while it has a flood counter, whatever becomes of the
    /// Fountain (its ruling).
    fn flood_land(&mut self, ctx: &EffectCtx, land: ObjId, kind: crate::mana::Color) {
        if !self.is_in(land, Zone::Battlefield) {
            return;
        }
        self.add_counters(land, CounterKind::Flood, 1);
        if self.objects[land].counters(CounterKind::Flood) > 0 {
            self.linked_durations += 1;
            self.effect_on(
                ctx,
                land,
                smallvec::smallvec![Modification::SetLandType(kind)],
                crate::state::Duration::WhileCounter(land, CounterKind::Flood),
            );
        }
    }

    /// Exile `c` as a card exiled with `source` (CR 607.2a).
    pub(super) fn exile_with_this(&mut self, source: ObjId, c: ObjId) -> ObjId {
        self.own_event();
        let new = self.move_object(c, Zone::Exile, false);
        if self.is_in(new, Zone::Exile) {
            self.link_exile(source, new, false);
        }
        new
    }

    /// `p` may cast `card` as the effect resolves, free or (`paid`) for
    /// its costs: whether they will.
    fn offer_cast(&mut self, ctx: &mut EffectCtx, p: PlayerId, card: ObjId, paid: bool) -> bool {
        let (you, created) = (ctx.controller, ctx.created);
        ctx.controller = p;
        ctx.created = Some(card);
        self.cast_free_effect(
            ctx,
            &Effect::CastFree {
                what: Some(Recipient::CreatedObject),
                filter: None,
                max_mv: None,
                exile: false,
                play: false,
                more: CastFreeMore {
                    paid,
                    from: if self.is_in(card, Zone::Library) {
                        CastFreeFrom::Library
                    } else {
                        CastFreeFrom::default()
                    },
                    ..CastFreeMore::default()
                },
            },
        );
        ctx.controller = you;
        ctx.created = created;
        ctx.did
    }

    /// `p` may cast up to `most` spells whose types are `ok` from among
    /// `cards` for free, in the order they choose: those they will cast.
    /// An adventurer card is judged by each spell it could be (CR 715.3a).
    fn cast_some_free(
        &mut self,
        p: PlayerId,
        cards: &[ObjId],
        most: usize,
        ok: fn(crate::card::TypeSet) -> bool,
    ) -> Vec<ObjId> {
        let faces = |st: &Self, c: ObjId| {
            let mut f = st.resolving_cast_faces(c);
            f.retain(|f| {
                ok(st.pool.get(*f).types) && st.exile_castable_as(p, c, AltCast::Free, *f)
            });
            f
        };
        let castable: Vec<ObjId> = cards
            .iter()
            .copied()
            .filter(|c| !faces(self, *c).is_empty())
            .collect();
        let chosen = self.pick_any(p, castable, most);
        for c in &chosen {
            let f = faces(self, *c);
            self.choose_cast_face(p, *c, &f);
        }
        // The last pending is cast first.
        let e = self.exile_casts.get_or_insert_with(Box::default);
        e.ordered = true;
        for c in chosen.iter().rev() {
            e.pending.push((p, *c, AltCast::Free));
        }
        chosen
    }

    /// The controller may cast `card`, in exile or a graveyard, until end
    /// of turn; with `one_of`, one of the cards of that group.
    fn may_cast_until_end_of_turn(
        &mut self,
        ctx: &EffectCtx,
        card: ObjId,
        one_of: Option<ObjId>,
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
            one_of,
            two: false,
            card,
            player: ctx.controller,
            until: PlayUntil::ThisTurn,
            cond: None,
            own_ends,
            cast_only: true,
            free: false,
            source: ctx.source,
            adventure: false,
            faces: PlayableExile::FACES_ALL,
            rider,
        });
    }

    /// Kotose, the Silent Spider, after "exile target card ...": its
    /// namesakes are searched for and exiled, and one of all the cards
    /// exiled may be played while its controller controls Kotose.
    fn namesakes_play_one(&mut self, ctx: &mut EffectCtx) {
        let Some(Target::Object(card)) = ctx.targets.first().copied() else {
            return;
        };
        let owner = self
            .objects
            .get(card)
            .or_else(|| self.lki.get(&card).map(|l| &l.object))
            .map(|o| o.owner);
        let Some(owner) = owner else { return };
        let before = self.player(owner).exile.clone();
        self.exile_same_name_effect(
            ctx,
            &Effect::ExileSameName {
                what: Recipient::Target(0),
                any: true,
                draw: false,
                hand_graveyard: false,
                hand: false,
                player: None,
                library: false,
                card: false,
            },
        );
        let until = PlayUntil::WhileYouControlSource;
        if self.permission_over(ctx, until) {
            return;
        }
        let mut cards: Vec<ObjId> = self.current_object(card).into_iter().collect();
        for c in &self.player(owner).exile {
            if !before.contains(c) && !cards.contains(c) {
                cards.push(*c);
            }
        }
        cards.retain(|c| self.is_in(*c, Zone::Exile));
        let Some(first) = cards.first().copied() else {
            return;
        };
        for c in cards {
            self.may_play(ctx, c, until, false, false);
            if let Some(e) = &mut self.exile_casts {
                e.riders = true;
                if let Some(pe) = e.playable.last_mut().filter(|pe| pe.card == c) {
                    pe.one_of = Some(first);
                    pe.rider.spend = SpendAs::AnyColor;
                }
            }
        }
    }
}
