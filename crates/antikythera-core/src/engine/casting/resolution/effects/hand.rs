//! Drawing and discarding as an effect resolves, and other effects on the
//! cards in a hand: revealing it, exiling from it, putting cards from it onto
//! the battlefield or into a library.

use crate::card::{Effect, LibraryPlace, Num, ObjFilter, Recipient};
use crate::decision::{Choice, DecisionKind};
use crate::engine::casting::EffectCtx;
use crate::engine::replace::Enter;
use crate::ids::{ObjId, PlayerId};
use crate::state::{GameState, HandSizeEffect, Target, Zone};
use smallvec::SmallVec;

/// How a card an effect puts onto the battlefield, `tapped` or not, enters:
/// it never becomes tapped there (CR 603.2e), and replacement effects see
/// it entering that way ("Lands you control enter untapped.").
fn entering(tapped: bool) -> Enter {
    Enter {
        tapped,
        ..Enter::default()
    }
}

impl GameState {
    /// `Effect::DrawCards`.
    pub(in crate::engine::casting) fn draw_cards_effect(
        &mut self,
        ctx: &mut EffectCtx,
        count: Num,
        who: Recipient,
    ) {
        self.draw_for(ctx, count, who);
    }

    /// The controller draws `count` cards: those drawn that are in their
    /// hand, but none that replaced a draw (CR 121.6c).
    pub(in crate::engine::casting) fn draw_in_hand(
        &mut self,
        ctx: &mut EffectCtx,
        count: Num,
    ) -> Vec<ObjId> {
        let mut drawn = self.draw_for(ctx, count, Recipient::You);
        drawn.retain(|id| self.is_in(*id, Zone::Hand));
        drawn
    }

    /// The `who` each draw `count` cards: the cards (`draw_n`).
    fn draw_for(&mut self, ctx: &mut EffectCtx, count: Num, who: Recipient) -> Vec<ObjId> {
        let mut cards = Vec::new();
        let each = who == crate::card::Recipient::EachPlayer;
        if each && let Some(l) = &mut self.this_way {
            l.each_draws = true;
        }
        // CR 121.2c: the active player's draws come first.
        let mut players = self.recipients(ctx, who);
        self.sort_in_turn_order(&mut players);
        for t in players {
            if let Target::Player(p) = t {
                self.set_acting(Some(p));
                let n = self.eval_num(count, ctx);
                ctx.drew = (!each).then_some((p, count, n));
                let before = self.tallied(crate::card::TurnEvent::Drew, p);
                cards.extend(self.draw_n(p, n));
                let drawn = self.tallied(crate::card::TurnEvent::Drew, p) - before;
                ctx.drew_short |= drawn < n;
            }
        }
        self.set_acting(None);
        if each && let Some(l) = &mut self.this_way {
            l.each_draws = false;
        }
        cards
    }

    /// `Effect::ExchangeHandGraveyard`.
    pub(in crate::engine::casting) fn exchange_hand_graveyard_effect(&mut self, ctx: &EffectCtx) {
        let p = ctx.controller;
        let hand = self.player(p).hand.clone();
        let graveyard = self.player(p).graveyard.clone();
        for id in hand {
            self.move_object(id, Zone::Graveyard, true);
        }
        for id in graveyard {
            if self
                .objects
                .get(id)
                .is_some_and(|o| o.zone == Zone::Graveyard)
            {
                self.move_object(id, Zone::Hand, false);
            }
        }
    }

    /// `Effect::ExchangeHandLibrary`.
    pub(in crate::engine::casting) fn exchange_hand_library_effect(&mut self, ctx: &EffectCtx) {
        let p = ctx.controller;
        let hand = self.player(p).hand.clone();
        let library = self.player(p).library.clone();
        for id in hand {
            self.move_object(id, Zone::Library, true);
        }
        for id in library {
            if self
                .objects
                .get(id)
                .is_some_and(|o| o.zone == Zone::Library)
            {
                self.move_object(id, Zone::Hand, false);
            }
        }
    }

    /// `Effect::Discard`.
    pub(in crate::engine::casting) fn discard_effect(
        &mut self,
        ctx: &mut EffectCtx,
        count: Num,
        who: Recipient,
    ) {
        ctx.couldnt = 0;
        let mut players = self.recipients(ctx, who);
        // CR 101.4: "each player discards a card" (Liliana of the
        // Veil): each player in turn order from the active player
        // chooses, then every chosen card is discarded at once.
        if players.len() > 1 {
            let n = self.num_players();
            let active = self.active_player.index();
            players.sort_by_key(|t| match t {
                Target::Player(p) => (p.index() + n - active) % n,
                Target::Object(_) => n,
            });
        }
        self.begin_asking();
        let mut chosen: SmallVec<[(PlayerId, ObjId); 2]> = SmallVec::new();
        for t in players {
            let Target::Player(p) = t else {
                continue;
            };
            let has = if self.discard_barred(p) {
                0
            } else {
                self.player(p).hand.len()
            };
            if has == 0 {
                ctx.nothing_done();
            }
            self.set_acting(Some(p));
            let n = self.eval_num(count, ctx);
            self.set_acting(None);
            let couldnt = (has as u64) < u64::from(n);
            if couldnt {
                ctx.couldnt += 1;
            }
            self.note_asked(p, couldnt);
            chosen.extend(self.discard_picks(p, n).into_iter().map(|c| (p, c)));
        }
        for (p, card) in chosen {
            self.discard_card(p, card);
        }
    }

    /// `Effect::DiscardAllButOne`.
    pub(in crate::engine::casting) fn discard_all_but_one_effect(
        &mut self,
        ctx: &EffectCtx,
        who: Recipient,
    ) {
        let players = self.recipients(ctx, who);
        self.begin_asking();
        for t in players {
            let Target::Player(p) = t else {
                continue;
            };
            let n = u32::try_from(self.player(p).hand.len().saturating_sub(1)).unwrap_or(u32::MAX);
            self.note_asked(p, false);
            self.discard_n(p, n);
        }
    }

    /// `Effect::HandToLibrary`.
    pub(in crate::engine::casting) fn hand_to_library_effect(
        &mut self,
        ctx: &mut EffectCtx,
        count: Num,
        who: Recipient,
        bottom: bool,
        shuffle: bool,
    ) {
        let place = if bottom {
            crate::card::LibraryPlace::Bottom
        } else {
            crate::card::LibraryPlace::Top
        };
        for t in self.recipients(ctx, who) {
            let Target::Player(p) = t else {
                continue;
            };
            // "If you do" (Fire Prophecy): a card was put back. "If your
            // hand is empty, you don't shuffle your library." (See
            // Beyond's ruling).
            if self.player(p).hand.is_empty() {
                ctx.nothing_done();
                continue;
            }
            for _ in 0..self.eval_num(count, ctx) {
                let options: Vec<Choice> = self
                    .player(p)
                    .hand
                    .iter()
                    .map(|id| Choice::Discard {
                        card: *id,
                        def: self.objects[*id].def,
                    })
                    .collect();
                if options.is_empty() {
                    break;
                }
                let k = self.choose_mid(p, DecisionKind::ChooseCard, options.clone());
                if let Choice::Discard { card, .. } = options[k] {
                    self.put_in_library(card, place);
                }
            }
            if shuffle {
                self.shuffle_library(p);
            }
        }
    }

    /// `Effect::PutFromHand` whose filter is the source itself.
    pub(in crate::engine::casting) fn put_this_from_hand_effect(
        &mut self,
        ctx: &mut EffectCtx,
        tapped: bool,
    ) {
        // "Put this card from your hand onto the battlefield." (Urban
        // Retreat, an ability activated from the hand): the source, if
        // it is still the card in its controller's hand (CR 400.7).
        let p = ctx.controller;
        let card = ctx.source;
        let in_hand = self
            .objects
            .get(card)
            .is_some_and(|o| o.zone == Zone::Hand && o.owner == p);
        if in_hand {
            let new = self.put_onto_battlefield_with(card, p, entering(tapped));
            ctx.created = Some(new);
        } else {
            ctx.nothing_done();
        }
    }

    /// `Effect::RevealHandOrTopPut`.
    pub(in crate::engine::casting) fn reveal_hand_or_top_put_effect(
        &mut self,
        ctx: &mut EffectCtx,
        filter: &ObjFilter,
    ) {
        let p = ctx.controller;
        let ps = self.player(p);
        let options: Vec<Choice> = ps
            .hand
            .iter()
            .chain(ps.library.last())
            .map(|id| Choice::Discard {
                card: *id,
                def: self.objects[*id].def,
            })
            .collect();
        ctx.nothing_done();
        if options.is_empty() {
            return;
        }
        let k = self.choose_mid(p, DecisionKind::RevealHandOrTop, options.clone());
        let Some(Choice::Discard { card, .. }) = options.get(k) else {
            return;
        };
        let card = *card;
        if self.objects[card].zone == Zone::Hand {
            self.reveal_in_hand(card);
        } else {
            self.reveal_in_library(card);
        }
        let o = &self.objects[card];
        let c = self.zone_characteristics(card, o);
        if filter.matches(card, p, &c, None, Some(p)) {
            let new = self.put_onto_battlefield(card, p);
            ctx.created = Some(new);
            ctx.did = true;
        }
    }

    /// `Effect::PutFromHand`.
    pub(in crate::engine::casting) fn put_from_hand_effect(
        &mut self,
        ctx: &mut EffectCtx,
        filter: &ObjFilter,
        tapped: bool,
        graveyard: bool,
        attach: Option<Recipient>,
    ) {
        let p = ctx.controller;
        // "with mana value X or less", "... less than or equal to
        // the number of lands you control": filled in as it
        // happens.
        let filter = &*self.chosen_filter(filter, ctx);
        // "attached to this creature" (CR 303.4f): the host, if it
        // is still on the battlefield.
        let host: Option<Option<ObjId>> = attach.map(|r| {
            self.recipients(ctx, r).into_iter().find_map(|t| match t {
                Target::Object(h)
                    if self
                        .objects
                        .get(h)
                        .is_some_and(|o| o.zone == Zone::Battlefield) =>
                {
                    Some(h)
                }
                _ => None,
            })
        });
        let ps = self.player(p);
        let yard: &[ObjId] = if graveyard { &ps.graveyard } else { &[] };
        let mut options: Vec<Choice> = ps
            .hand
            .iter()
            .chain(yard.iter())
            .filter(|id| {
                let o = &self.objects[**id];
                let c = self.zone_characteristics(**id, o);
                filter.matches(**id, p, &c, None, Some(p))
                    && self.status_ok(filter, **id)
                    // An Aura that couldn't enchant the host stays
                    // where it is (CR 303.4g), so isn't offered.
                    && host.is_none_or(|h| match self.pool.get(o.def).enchant() {
                        Some(s) if c.has_subtype(crate::card::Subtype::AURA) => h
                            .is_some_and(|h| self.could_enchant(**id, s, h, p)),
                        _ => true,
                    })
            })
            .map(|id| Choice::Discard {
                card: *id,
                def: self.objects[*id].def,
            })
            .collect();
        // "You may put ... If you don't, draw a card." (Origin of
        // the Avengers): nothing put is not done.
        let mut put = false;
        if !options.is_empty() {
            options.push(Choice::Done);
            let k = self.choose_mid(p, DecisionKind::PutFromHand, options.clone());
            if let Some(Choice::Discard { card, .. }) = options.get(k) {
                let card = *card;
                let h = host.flatten();
                let aura = self.pool.get(self.objects[card].def).enchant().is_some();
                self.aura_hosted = h.is_some() && aura;
                let new = self.put_onto_battlefield_with(card, p, entering(tapped));
                self.aura_hosted = false;
                // An Equipment that can't equip the host enters
                // unattached (CR 301.5c; `attach` checks).
                if let Some(h) = h
                    && self
                        .objects
                        .get(new)
                        .is_some_and(|o| o.zone == Zone::Battlefield)
                    && self.objects.contains_key(h)
                {
                    if aura {
                        self.enchant_as_entered(new, Some(Target::Object(h)));
                    } else {
                        self.attach(new, h);
                    }
                }
                ctx.created = Some(new);
                put = true;
            }
        }
        if !put {
            ctx.did = false;
            // "That creature gains haste. Sacrifice it at the beginning of
            // the next end step." is about nothing, not about what an
            // earlier sentence put onto the battlefield (Cauldron Dance).
            ctx.created = None;
        }
    }

    /// `Effect::ExileFromHand`.
    pub(in crate::engine::casting) fn exile_from_hand_effect(
        &mut self,
        ctx: &mut EffectCtx,
        effect: &Effect,
    ) {
        let Effect::ExileFromHand {
            count,
            who,
            graveyard,
            face,
            all,
            filter,
        } = effect
        else {
            unreachable!("not `Effect::ExileFromHand`")
        };
        for t in self.recipients(ctx, *who) {
            let Target::Player(p) = t else {
                continue;
            };
            // "Exile all cards from your hand face down." (CR
            // 406.3): linked to the source, "those cards".
            if *all {
                let cards = if *graveyard {
                    self.player(p).graveyard.clone()
                } else {
                    self.player(p).hand.clone()
                };
                for card in cards {
                    let new = self.move_object(card, Zone::Exile, false);
                    if self.objects.get(new).is_some_and(|o| o.zone == Zone::Exile) {
                        if *face != crate::card::ExileFace::Up {
                            self.link_exile(ctx.source, new, false);
                        }
                        self.turn_face_down_in_exile(new, *face, ctx.controller);
                    }
                }
                continue;
            }
            let ps = self.player(p);
            if if *graveyard { &ps.graveyard } else { &ps.hand }.is_empty() {
                ctx.nothing_done();
            }
            for _ in 0..self.eval_num(*count, ctx) {
                let ps = self.player(p);
                let options: Vec<Choice> = if *graveyard { &ps.graveyard } else { &ps.hand }
                    .iter()
                    .filter(|id| {
                        filter.as_ref().is_none_or(|f| {
                            let o = &self.objects[**id];
                            let c = self.zone_characteristics(**id, o);
                            f.matches(**id, o.owner, &c, None, Some(p))
                        })
                    })
                    .map(|id| Choice::Discard {
                        card: *id,
                        def: self.objects[*id].def,
                    })
                    .collect();
                if options.is_empty() {
                    break;
                }
                let k = self.choose_mid(p, DecisionKind::ChooseCard, options.clone());
                if let Choice::Discard { card, .. } = options[k] {
                    let new = self.move_object(card, Zone::Exile, false);
                    // "You may play that card for as long as it
                    // remains exiled." (Fiend of the Shadows).
                    if self.objects.get(new).is_some_and(|o| o.zone == Zone::Exile) {
                        ctx.created = Some(new);
                        // "exile a card from your hand face down"
                        // (Bane Alley Broker, CR 406.3).
                        if *face != crate::card::ExileFace::Up {
                            self.link_exile(ctx.source, new, false);
                            self.turn_face_down_in_exile(new, *face, ctx.controller);
                        }
                    }
                }
            }
        }
    }

    /// `Effect::DrawDiscardDrawn`.
    pub(in crate::engine::casting) fn draw_discard_drawn_effect(
        &mut self,
        ctx: &mut EffectCtx,
        draw: Num,
        discard: Num,
    ) {
        let p = ctx.controller;
        let n = self.eval_num(draw, ctx);
        // "them": not a card dredged, or drawn by what replaced a draw.
        let drawn = self.draw_in_hand(ctx, Num::N(n));
        for _ in 0..self.eval_num(discard, ctx) {
            let options: Vec<Choice> = self
                .player(p)
                .hand
                .iter()
                .filter(|id| drawn.contains(id))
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
                self.discard_card(p, card);
            }
        }
    }

    /// `Effect::ExileFromGraveyardOrHand`.
    pub(in crate::engine::casting) fn exile_from_graveyard_or_hand_effect(
        &mut self,
        ctx: &mut EffectCtx,
        who: Recipient,
        filter: &ObjFilter,
        hand_only: bool,
    ) {
        for t in self.recipients(ctx, who) {
            let Target::Player(p) = t else {
                continue;
            };
            // CR 701.20a: the hand is revealed first.
            self.reveal_hand(p);
            let ps = self.player(p);
            let options: Vec<Choice> = ps
                .graveyard
                .iter()
                .chain(ps.hand.iter())
                .filter(|id| {
                    let o = &self.objects[**id];
                    // "or a card from their graveyard" (Agonizing
                    // Remorse): any card there.
                    if hand_only && o.zone == Zone::Graveyard {
                        return true;
                    }
                    let c = self.zone_characteristics(**id, o);
                    filter.matches(**id, p, &c, Some(ctx.source), Some(ctx.controller))
                        && self.status_ok(filter, **id)
                })
                .map(|id| Choice::Discard {
                    card: *id,
                    def: self.objects[*id].def,
                })
                .collect();
            if options.is_empty() {
                continue;
            }
            let k = self.choose_mid(ctx.controller, DecisionKind::ChooseCard, options.clone());
            if let Choice::Discard { card, .. } = options[k] {
                let new = self.move_object(card, Zone::Exile, false);
                // "You may cast that card for as long as it remains
                // exiled" (Covetous Urge): linked to the source
                // (CR 607.2a).
                ctx.created = Some(new);
                if self.objects.get(new).is_some_and(|o| o.zone == Zone::Exile) {
                    self.link_exile(ctx.source, new, false);
                }
            }
        }
    }

    /// `Effect::RevealHand`.
    pub(in crate::engine::casting) fn reveal_hand_effect(
        &mut self,
        ctx: &mut EffectCtx,
        who: Recipient,
    ) {
        for t in self.recipients(ctx, who) {
            if let Target::Player(p) = t {
                self.reveal_hand(p);
                // "for each card with the chosen name revealed this
                // way" (Thought Hemorrhage).
                let hand = self.player(p).hand.clone();
                ctx.revealed.extend(hand);
            }
        }
    }

    /// `Effect::ExileRandomFromHand`.
    pub(in crate::engine::casting) fn exile_random_from_hand_effect(
        &mut self,
        ctx: &mut EffectCtx,
        who: Recipient,
    ) {
        for t in self.recipients(ctx, who) {
            let Target::Player(p) = t else {
                continue;
            };
            let n = self.player(p).hand.len();
            ctx.created = None;
            if n == 0 {
                continue;
            }
            let i = rand::Rng::random_range(&mut self.rng, 0..n);
            let card = self.player(p).hand[i];
            ctx.created = Some(self.move_object(card, Zone::Exile, false));
        }
    }

    /// `Effect::RevealRandom`.
    pub(in crate::engine::casting) fn reveal_random_effect(
        &mut self,
        ctx: &mut EffectCtx,
        who: Recipient,
    ) {
        for t in self.recipients(ctx, who) {
            let Target::Player(p) = t else {
                continue;
            };
            let n = self.player(p).hand.len();
            ctx.created = None;
            if n == 0 {
                continue;
            }
            let i = rand::Rng::random_range(&mut self.rng, 0..n);
            let card = self.player(p).hand[i];
            self.reveal_in_hand(card);
            // "then loses life equal to that card's mana value".
            ctx.created = Some(card);
        }
    }

    /// `Effect::RevealRandomDiscardNonland`.
    pub(in crate::engine::casting) fn reveal_random_discard_nonland_effect(
        &mut self,
        ctx: &EffectCtx,
        who: Recipient,
        count: u8,
    ) {
        for t in self.recipients(ctx, who) {
            let Target::Player(p) = t else {
                continue;
            };
            let mut hand = self.player(p).hand.clone();
            let mut revealed: Vec<ObjId> = Vec::new();
            for _ in 0..count {
                if hand.is_empty() {
                    break;
                }
                let k = rand::Rng::random_range(&mut self.rng, 0..hand.len());
                let id = hand.remove(k);
                self.reveal_in_hand(id);
                revealed.push(id);
            }
            for id in revealed {
                let land = self.base_characteristics(&self.objects[id]).is_land();
                if !land && self.objects.get(id).is_some_and(|o| o.zone == Zone::Hand) {
                    self.discard_card(p, id);
                }
            }
        }
    }

    /// `Effect::DiscardRandom`.
    pub(in crate::engine::casting) fn discard_random_effect(
        &mut self,
        ctx: &mut EffectCtx,
        count: Num,
        who: Recipient,
    ) {
        // "That player discards a card at random. If the player
        // can't, you draw a card." (Urgoros): `ForEachCouldnt`
        // counts the players who fell short.
        ctx.couldnt = 0;
        for t in self.recipients(ctx, who) {
            let Target::Player(p) = t else {
                continue;
            };
            // "unless you discard a card at random": not with an
            // empty hand.
            let barred = self.discard_barred(p);
            if barred || self.player(p).hand.is_empty() {
                ctx.nothing_done();
            }
            let n = self.eval_num(count, ctx);
            if barred || (self.player(p).hand.len() as u64) < u64::from(n) {
                ctx.couldnt += 1;
            }
            if barred {
                continue;
            }
            for _ in 0..n {
                let n = self.player(p).hand.len();
                if n == 0 {
                    break;
                }
                let i = rand::Rng::random_range(&mut self.rng, 0..n);
                let card = self.player(p).hand[i];
                self.discard_card(p, card);
                // "Discard a card at random. If you do, ... deals
                // damage equal to that card's mana value ..."
                // (Kindle the Carnage): the card discarded.
                ctx.created = Some(self.current_object(card).unwrap_or(card));
                ctx.did = true;
            }
        }
    }

    /// `Effect::DiscardChosen`.
    #[allow(clippy::too_many_lines)]
    pub(in crate::engine::casting) fn discard_chosen_effect(
        &mut self,
        ctx: &mut EffectCtx,
        effect: &Effect,
    ) {
        let Effect::DiscardChosen {
            who,
            filter,
            choose_only,
            optional,
            exile,
            until,
            top,
            place,
            battlefield,
            picks,
            reveal,
            second,
        } = effect
        else {
            unreachable!("not `Effect::DiscardChosen`")
        };
        // "If you do" / "If you don't": whether a card was chosen.
        // An "Otherwise" after the conditional this stands in follows only a
        // "you may" declined (`apply_branch`; Thought-Stalker Warlock).
        if *optional {
            ctx.did = false;
        } else {
            ctx.nothing_done();
        }
        // CR 610.3b: "until this leaves the battlefield" after it
        // already has: nothing is exiled.
        let gone = *until && !self.not_left(ctx.source);
        // "a card of that color" (Addle): the color chosen as it
        // resolves.
        let filter = filter
            .as_ref()
            .map(|f| self.chosen_filter(f, ctx).into_owned());
        for t in self.recipients(ctx, *who) {
            let Target::Player(p) = t else {
                continue;
            };
            // "reveals three cards from their hand": the player
            // chooses which (CR 701.20a); the rest stay hidden.
            let shown: SmallVec<[ObjId; 8]> = if let Some((n, _)) = reveal {
                let n = self.eval_num(*n, ctx) as usize;
                let mut rest: SmallVec<[ObjId; 8]> = self.player(p).hand.iter().copied().collect();
                let mut shown = SmallVec::new();
                while shown.len() < n && !rest.is_empty() {
                    let k = if rest.len() + shown.len() <= n {
                        0
                    } else {
                        let options: Vec<Choice> = rest
                            .iter()
                            .map(|id| Choice::Discard {
                                card: *id,
                                def: self.objects[*id].def,
                            })
                            .collect();
                        self.choose_mid(p, DecisionKind::ChooseCard, options)
                    };
                    shown.push(rest.remove(k));
                }
                for id in &shown {
                    self.reveal_in_hand(*id);
                }
                shown
            } else {
                self.reveal_hand(p);
                self.player(p).hand.iter().copied().collect()
            };
            if gone {
                continue;
            }
            let mut options: Vec<Choice> = shown
                .iter()
                .filter(|id| {
                    filter.as_ref().is_none_or(|f| {
                        let c = self.zone_characteristics(**id, &self.objects[**id]);
                        f.matches(**id, p, &c, None, None) && self.status_ok(f, **id)
                    })
                })
                .map(|id| Choice::Discard {
                    card: *id,
                    def: self.objects[*id].def,
                })
                .collect();
            // Distended Mindbender: the second filter's card is
            // chosen even with none for the first.
            let second_options = |st: &Self, chosen: &[ObjId]| -> Vec<Choice> {
                let Some(f) = second else {
                    return Vec::new();
                };
                shown
                    .iter()
                    .filter(|id| !chosen.contains(id))
                    .filter(|id| {
                        let c = st.zone_characteristics(**id, &st.objects[**id]);
                        f.matches(**id, p, &c, None, None) && st.status_ok(f, **id)
                    })
                    .map(|id| Choice::Discard {
                        card: *id,
                        def: st.objects[*id].def,
                    })
                    .collect()
            };
            if options.is_empty() && second_options(self, &[]).is_empty() {
                continue;
            }
            if *optional {
                options.push(Choice::Done);
            }
            // "You choose two of them. That player discards those
            // cards." (Noggin Whack).
            let picks = if *picks == crate::card::PICKS_X {
                ctx.x as usize
            } else {
                reveal.map_or(usize::from((*picks).max(1)), |(_, k)| usize::from(k.max(1)))
            };
            let mut chosen: SmallVec<[ObjId; 2]> = SmallVec::new();
            while chosen.len() < picks && !options.is_empty() {
                let k = self.choose_mid(ctx.controller, DecisionKind::Discard, options.clone());
                match options.remove(k) {
                    Choice::Discard { card, .. } => chosen.push(card),
                    _ => break,
                }
            }
            let more = second_options(self, &chosen);
            if !more.is_empty() {
                let k = self.choose_mid(ctx.controller, DecisionKind::Discard, more.clone());
                if let Some(Choice::Discard { card, .. }) = more.get(k) {
                    chosen.push(*card);
                }
            }
            for card in chosen {
                if *choose_only {
                    ctx.created = Some(card);
                } else if *exile {
                    let new = self.move_object(card, Zone::Exile, false);
                    // "Exile that card. ... you may cast that card":
                    // the card exiled.
                    ctx.created = Some(new);
                    if *until && self.objects.get(new).is_some_and(|o| o.zone == Zone::Exile) {
                        self.link_exile(ctx.source, new, true);
                        // CR 610.3: back to the hand it left.
                        if let Some(l) = self.linked_exiles.last_mut() {
                            l.to_hand = true;
                        }
                    }
                } else if *battlefield {
                    // Treacherous Urge (CR 110.2a: under your
                    // control).
                    ctx.created = Some(self.put_onto_battlefield_with(
                        card,
                        ctx.controller,
                        crate::engine::replace::Enter::default(),
                    ));
                } else if let Some(place) = place {
                    // Perish the Thought, Lost Hours.
                    self.put_seen_in_library(card, *place, ctx.controller);
                } else if *top {
                    self.put_seen_in_library(card, LibraryPlace::Top, ctx.controller);
                } else {
                    self.discard_card(p, card);
                }
                ctx.did = true;
            }
        }
    }

    /// Put `card`, which `chooser` chose from a hand, into its owner's
    /// library at `place`. Whoever saw it there still knows it, until the
    /// library is shuffled.
    fn put_seen_in_library(&mut self, card: ObjId, place: LibraryPlace, chooser: PlayerId) {
        let seen = self.objects[card].revealed | 1 << chooser.index().min(7);
        self.put_in_library(card, place);
        if place != LibraryPlace::Shuffle
            && let Some(new) = self.current_object(card)
            && let Some(o) = self.objects.get_mut(new)
            && o.zone == Zone::Library
        {
            o.revealed |= seen;
        }
    }

    /// `Effect::DiscardUnless`.
    pub(in crate::engine::casting) fn discard_unless_effect(
        &mut self,
        ctx: &EffectCtx,
        who: Recipient,
        count: Num,
        filter: &ObjFilter,
    ) {
        for t in self.recipients(ctx, who) {
            let Target::Player(p) = t else {
                continue;
            };
            // CR 608.2d: the player chooses: one matching card, or
            // `count` cards.
            let mut options: Vec<Choice> = self
                .player(p)
                .hand
                .iter()
                .filter(|id| {
                    let o = &self.objects[**id];
                    let c = self.zone_characteristics(**id, o);
                    filter.matches(**id, p, &c, None, Some(p)) && self.status_ok(filter, **id)
                })
                .map(|id| Choice::Discard {
                    card: *id,
                    def: self.objects[*id].def,
                })
                .collect();
            let n = self.eval_num(count, ctx);
            if options.is_empty() {
                self.discard_n(p, n);
                continue;
            }
            options.push(Choice::Done);
            let k = self.choose_mid(p, DecisionKind::Discard, options.clone());
            match options[k] {
                Choice::Discard { card, .. } => self.discard_card(p, card),
                _ => self.discard_n(p, n),
            }
        }
    }

    /// `Effect::DiscardAll`.
    pub(in crate::engine::casting) fn discard_all_effect(
        &mut self,
        ctx: &mut EffectCtx,
        who: Recipient,
        filter: Option<&ObjFilter>,
        one: bool,
    ) {
        // "discards all cards with that name": the name chosen
        // earlier in the resolution.
        let filter = filter.map(|f| self.chosen_filter(f, ctx).into_owned());
        if one {
            ctx.couldnt = 0;
        }
        for t in self.recipients(ctx, who) {
            let Target::Player(p) = t else {
                continue;
            };
            if filter.is_some() {
                self.reveal_hand(p);
            }
            let mut cards: Vec<ObjId> = self
                .player(p)
                .hand
                .iter()
                .copied()
                .filter(|id| !self.entering.contains(id))
                .filter(|id| {
                    filter.as_ref().is_none_or(|f| {
                        let o = &self.objects[*id];
                        let c = self.zone_characteristics(*id, o);
                        f.matches(*id, p, &c, None, Some(p)) && self.status_ok(f, *id)
                    })
                })
                .collect();
            if one {
                cards.truncate(1);
                ctx.couldnt += u32::from(cards.is_empty());
            }
            for c in cards {
                self.discard_card(p, c);
            }
        }
    }

    /// `Effect::LookAtPlayer`.
    pub(in crate::engine::casting) fn look_at_player_effect(
        &mut self,
        ctx: &EffectCtx,
        who: Recipient,
    ) {
        let bit = 1 << ctx.controller.index().min(7);
        for t in self.recipients(ctx, who) {
            let Target::Player(p) = t else {
                continue;
            };
            let ps = self.player(p);
            let seen: Vec<ObjId> = ps
                .hand
                .iter()
                .chain(ps.library.last())
                .copied()
                .chain(
                    self.permanents_of(p)
                        .filter(|id| self.pool.is_face_down(self.objects[*id].def)),
                )
                .collect();
            for id in seen {
                self.objects[id].revealed |= bit;
            }
        }
    }

    /// `Effect::DrawReveal`: a draw something replaced reveals no card,
    /// though the replacement drew some (Jace, Mirror Mage's ruling), and
    /// what follows about "that card" does nothing.
    pub(in crate::engine::casting) fn draw_reveal_effect(&mut self, ctx: &mut EffectCtx) {
        let p = ctx.controller;
        ctx.created = self
            .draw_n(p, 1)
            .pop()
            .filter(|id| self.objects.get(*id).is_some_and(|o| o.zone == Zone::Hand));
        if let Some(id) = ctx.created {
            self.reveal_in_hand(id);
        }
    }

    /// `Effect::CrossReveal`.
    pub(in crate::engine::casting) fn cross_reveal_effect(
        &mut self,
        ctx: &EffectCtx,
        who: Recipient,
    ) {
        let ps: SmallVec<[PlayerId; 2]> = self
            .recipients(ctx, who)
            .into_iter()
            .filter_map(|t| match t {
                Target::Player(p) if self.player(p).lost.is_none() => Some(p),
                _ => None,
            })
            .collect();
        self.cross_reveal(&ps);
    }

    /// Each of `ps` reveals the top card of their library, loses life equal
    /// to the mana value of the other's, and takes their own.
    pub(in crate::engine::casting) fn cross_reveal(&mut self, ps: &[PlayerId]) {
        let tops: SmallVec<[Option<ObjId>; 2]> = ps
            .iter()
            .map(|p| self.player(*p).library.last().copied())
            .collect();
        let mvs: SmallVec<[_; 2]> = tops
            .iter()
            .map(|c| c.map_or(0, |id| self.mana_value(&self.objects[id])))
            .collect();
        for c in tops.iter().flatten() {
            self.reveal_in_library(*c);
        }
        // Each loses life equal to the other's card (CR 119.3). A target
        // that has become illegal reveals nothing, and the other player
        // loses none (CR 608.2b).
        for (i, p) in ps.iter().enumerate().take(2) {
            if let Some(n) = mvs.get(1 - i) {
                self.lose_life(*p, *n);
            }
        }
        for c in tops.into_iter().flatten() {
            if self.objects.get(c).is_some_and(|o| o.zone == Zone::Library) {
                self.move_object(c, Zone::Hand, false);
            }
        }
    }

    /// `Effect::NoMaxHandSize`.
    pub(in crate::engine::casting) fn no_max_hand_size_effect(
        &mut self,
        ctx: &EffectCtx,
        who: Recipient,
        until_next_turn: bool,
    ) {
        for t in self.recipients(ctx, who) {
            if let Target::Player(p) = t {
                let at = self.tick();
                let pl = self.player_mut(p);
                let effect = if until_next_turn {
                    // Until that player's next turn begins (its
                    // `turns_begun` passes this one).
                    HandSizeEffect::NoneUntil(pl.turns_begun + 1)
                } else {
                    HandSizeEffect::None
                };
                pl.hand_size_effects.push((at, effect));
            }
        }
    }

    /// `Effect::ReduceMaxHandSize`.
    pub(in crate::engine::casting) fn reduce_max_hand_size_effect(
        &mut self,
        ctx: &EffectCtx,
        by: u8,
    ) {
        let at = self.tick();
        self.player_mut(ctx.controller)
            .hand_size_effects
            .push((at, HandSizeEffect::Less(by)));
    }

    /// `Effect::ExileHandOrTarget`.
    pub(in crate::engine::casting) fn exile_hand_or_target_effect(
        &mut self,
        ctx: &mut EffectCtx,
        who: Recipient,
        filter: Option<&ObjFilter>,
        or: Recipient,
    ) {
        ctx.nothing_done();
        // CR 610.3b: with the source gone, nothing is exiled.
        let gone = !self.not_left(ctx.source);
        let creatures: Vec<ObjId> = self
            .recipients(ctx, or)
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
        for t in self.recipients(ctx, who) {
            let Target::Player(p) = t else {
                continue;
            };
            self.reveal_hand(p);
            if gone {
                continue;
            }
            let mut options: Vec<Choice> = self
                .player(p)
                .hand
                .iter()
                .filter(|id| {
                    filter.is_none_or(|f| {
                        let c = self.zone_characteristics(**id, &self.objects[**id]);
                        f.matches(**id, p, &c, None, None)
                    })
                })
                .chain(creatures.iter())
                .map(|id| Choice::Target(Target::Object(*id)))
                .collect();
            if options.is_empty() {
                continue;
            }
            options.push(Choice::Done);
            let k = self.choose_mid(ctx.controller, DecisionKind::ChooseCard, options.clone());
            let Choice::Target(Target::Object(card)) = options[k] else {
                continue;
            };
            let from_hand = self.objects[card].zone == Zone::Hand;
            let new = self.move_object(card, Zone::Exile, false);
            if self.objects.get(new).is_some_and(|o| o.zone == Zone::Exile) {
                self.link_exile(ctx.source, new, true);
                // CR 610.3: back to the hand it left.
                if from_hand && let Some(l) = self.linked_exiles.last_mut() {
                    l.to_hand = true;
                }
            }
            ctx.did = true;
            break;
        }
    }
}
