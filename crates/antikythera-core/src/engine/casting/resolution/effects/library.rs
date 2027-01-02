//! Effects on a library as they resolve: mill, scry, surveil, search,
//! shuffle, and looking at, revealing or digging through cards from the top.

use crate::card::{
    CounterKind, DigReveal, Effect, ExileFace, Keyword, KeywordSet, LibraryPlace, Modification,
    Num, ObjFilter, Recipient, SearchTo, TargetSpec,
};
use crate::decision::{Choice, DecisionKind};
use crate::engine::casting::{EffectCtx, dig_any_x, dig_fill_mv_x, mv_fits};
use crate::event::Event;
use crate::ids::{ObjId, PlayerId};
use crate::state::{AltCast, GameState, ObjKind, Target, Zone};
use smallvec::SmallVec;

impl GameState {
    /// `Effect::Mill` with `MILL_BOTTOM` as its count.
    pub(in crate::engine::casting) fn mill_bottom_effect(
        &mut self,
        ctx: &mut EffectCtx,
        who: Recipient,
    ) {
        // "Target player puts the bottom card of their library into
        // their graveyard. If it's a creature card, ..." (Cellar Door):
        // not a mill (CR 701.17a names the top); "it" after is the card.
        for t in self.recipients(ctx, who) {
            if let Target::Player(p) = t {
                ctx.created = None;
                if let Some(&bottom) = self.player(p).library.first() {
                    let new = self.move_object(bottom, Zone::Graveyard, false);
                    // Exiled instead (Rest in Peace), it is found there (CR
                    // 400.7j).
                    if self
                        .objects
                        .get(new)
                        .is_some_and(|o| matches!(o.zone, Zone::Graveyard | Zone::Exile))
                    {
                        ctx.created = Some(new);
                    }
                }
            }
        }
    }

    /// `Effect::Mill`.
    pub(in crate::engine::casting) fn mill_effect(
        &mut self,
        ctx: &mut EffectCtx,
        count: Num,
        who: Recipient,
    ) {
        for t in self.recipients(ctx, who) {
            if let Target::Player(p) = t {
                self.set_acting(Some(p));
                let n = self.eval_num(count, ctx);
                self.set_acting(None);
                // "Mill three cards. When you do, ...": with fewer in the
                // library, as many as there are are milled, and that isn't
                // doing it (CR 603.12, 701.17b; Wick's Patrol's ruling).
                if n == 0 || self.player(p).library.len() < n as usize {
                    ctx.mill_short |= ctx.did;
                    ctx.did = false;
                }
                // "Mill a card. You may play that card this turn.":
                // the one card milled is "that card".
                let before = self.this_way.as_ref().map_or(0, |l| l.moved.len());
                self.mill(p, n);
                ctx.milled.clear();
                if n == 1
                    && let Some(log) = self.this_way.as_ref()
                {
                    ctx.milled.extend(
                        log.moved
                            .iter()
                            .skip(before)
                            .filter(|m| m.is(crate::card::ThisWay::Milled))
                            .map(|m| m.new),
                    );
                    if let Some(last) = ctx.milled.last() {
                        ctx.created = Some(*last);
                    }
                }
            }
        }
    }

    /// `Effect::ExileTop`.
    pub(in crate::engine::casting) fn exile_top_effect(
        &mut self,
        ctx: &mut EffectCtx,
        who: Recipient,
        count: Num,
        face: ExileFace,
    ) {
        let n0 = self.eval_num(count, ctx);
        // "Exile the top card of your library face down and look at
        // it. ... put the exiled card into your hand." (Ugin, the
        // Ineffable; CR 607.2a): linked to a permanent that refers
        // to it.
        let link = self
            .objects
            .get(ctx.source)
            .is_some_and(|o| o.zone == Zone::Battlefield && self.pool.get(o.def).links_exile);
        for t in self.recipients(ctx, who) {
            if let Target::Player(p) = t {
                // "exiles the top half of their library, rounded
                // up" (Ulamog, the Defiler): that player's count.
                let n = if matches!(count, crate::card::Num::Count(_)) {
                    self.set_acting(Some(p));
                    let n = self.eval_num(count, ctx);
                    self.set_acting(None);
                    n
                } else {
                    n0
                };
                for _ in 0..n {
                    let Some(top) = self.library_top_below_entering(p) else {
                        break;
                    };
                    let new = self.move_object(top, Zone::Exile, true);
                    self.turn_face_down_in_exile(new, face, ctx.controller);
                    if link && self.objects.get(new).is_some_and(|o| o.zone == Zone::Exile) {
                        self.link_exile(ctx.source, new, false);
                    }
                    ctx.created = Some(new);
                }
            }
        }
    }

    /// `Effect::Scry`.
    pub(in crate::engine::casting) fn scry_effect(
        &mut self,
        ctx: &EffectCtx,
        count: Num,
        who: Recipient,
    ) {
        let n = self.eval_num(count, ctx);
        if who == Recipient::You {
            self.scry_or_surveil(ctx.controller, n, false);
        } else {
            // "Each player may scry 1": in turn order (CR 101.4),
            // each their own library.
            for t in self.recipients(ctx, who) {
                if let Target::Player(p) = t {
                    self.scry_or_surveil(p, n, false);
                }
            }
        }
    }

    /// `Effect::Search`.
    pub(in crate::engine::casting) fn search_effect(
        &mut self,
        ctx: &mut EffectCtx,
        effect: &Effect,
    ) {
        let Effect::Search {
            filter,
            count,
            to,
            who,
            may,
            reveal,
            graveyard,
            name,
            more,
        } = effect
        else {
            unreachable!("not `Effect::Search`")
        };
        // "Its controller may search their library": each searcher
        // searches their own library.
        let searchers: SmallVec<[PlayerId; 2]> = if *who == Recipient::You {
            smallvec::smallvec![ctx.controller]
        } else {
            self.recipients(ctx, *who)
                .into_iter()
                .filter_map(|t| match t {
                    Target::Player(p) => Some(p),
                    Target::Object(_) => None,
                })
                .collect()
        };
        for p in searchers {
            // "Players can't search libraries." (Mindlock Orb, Leonin
            // Arbiter), "Spells and abilities your opponents control can't
            // cause their controller to search their library." (Ashiok,
            // Dream Render): the library is still shuffled, but "you may
            // search ..., then shuffle" neither searches nor shuffles, as
            // the player can't choose to (their rulings). A search of a
            // graveyard, hand, and/or library still searches the rest.
            let libraries = self.search_libraries(ctx, p, more.as_deref());
            if !*graveyard
                && more.as_ref().is_none_or(|m| !m.hand)
                && !libraries.is_empty()
                && libraries.iter().all(|lp| self.search_cap(p, *lp) == 0)
            {
                if *may {
                    ctx.did = false;
                } else if !more.as_ref().is_some_and(|m| m.no_shuffle) {
                    for lp in libraries {
                        self.shuffle_library(lp);
                    }
                }
                continue;
            }
            // "That player may search their library": they choose whether
            // to before looking (CR 608.2d). Having chosen to, they may
            // still fail to find a stated quality (CR 701.23b), and then
            // they have searched and do shuffle.
            if *may {
                let def = self.source_def(ctx);
                if self.choose_mid(
                    p,
                    DecisionKind::YouMay { def },
                    vec![Choice::Accept, Choice::Decline],
                ) != 0
                {
                    continue;
                }
            }
            for lp in libraries {
                self.search_library_of(
                    ctx,
                    p,
                    lp,
                    filter,
                    *count,
                    *to,
                    *reveal,
                    (*graveyard, name.as_deref(), more.as_deref()),
                );
            }
        }
    }

    /// `Effect::ShuffleIntoLibrary` with `permanents`.
    pub(in crate::engine::casting) fn shuffle_all_into_library_effect(
        &mut self,
        ctx: &EffectCtx,
        who: Recipient,
        hand: bool,
        both: bool,
        filter: Option<&ObjFilter>,
    ) {
        // "Each player shuffles their hand, graveyard, and all
        // permanents they own into their library" (Sway of the
        // Stars): every card moves first, then each library is
        // shuffled (CR 701.24).
        let players: Vec<PlayerId> = self
            .recipients(ctx, who)
            .into_iter()
            .filter_map(|t| match t {
                Target::Player(p) => Some(p),
                Target::Object(_) => None,
            })
            .collect();
        let mut ids: Vec<ObjId> = Vec::new();
        for &p in &players {
            ids.extend(
                self.battlefield
                    .iter()
                    .copied()
                    .filter(|id| self.objects[*id].owner == p),
            );
        }
        for &p in &players {
            let ps = self.player(p);
            let zones: [&[ObjId]; 2] = if both {
                [&ps.hand, &ps.graveyard]
            } else if hand {
                [&ps.hand, &[]]
            } else {
                [&ps.graveyard, &[]]
            };
            ids.extend(zones.into_iter().flatten().copied().filter(|id| {
                filter.is_none_or(|f| {
                    let o = &self.objects[*id];
                    let c = self.zone_characteristics(*id, o);
                    f.matches(*id, p, &c, Some(ctx.source), Some(ctx.controller))
                })
            }));
        }
        // The permanents leave at once (CR 603.10a).
        let together = self.begin_together(ids.len());
        for id in ids {
            if self.objects.contains_key(id) {
                self.move_object(id, Zone::Library, true);
            }
        }
        self.end_together(together);
        for p in players {
            self.shuffle_library(p);
        }
    }

    /// `Effect::ShuffleIntoLibrary` without `permanents`.
    pub(in crate::engine::casting) fn shuffle_into_library_effect(
        &mut self,
        ctx: &EffectCtx,
        who: Recipient,
        hand: bool,
        both: bool,
        filter: Option<&ObjFilter>,
    ) {
        for t in self.recipients(ctx, who) {
            let Target::Player(p) = t else {
                continue;
            };
            let ps = self.player(p);
            let (zone, also): (&[ObjId], &[ObjId]) = if both {
                (&ps.hand, &ps.graveyard)
            } else if hand {
                (&ps.hand, &[])
            } else {
                (&ps.graveyard, &[])
            };
            let cards: Vec<ObjId> = zone
                .iter()
                .chain(also)
                .copied()
                .filter(|id| {
                    filter.is_none_or(|f| {
                        let o = &self.objects[*id];
                        let c = self.zone_characteristics(*id, o);
                        f.matches(*id, p, &c, Some(ctx.source), Some(ctx.controller))
                            && self.status_ok(f, *id)
                    })
                })
                .collect();
            for c in cards {
                self.move_object(c, Zone::Library, true);
            }
            // CR 701.24: shuffled even if nothing moved.
            self.shuffle_library(p);
        }
    }

    /// `Effect::GraveyardToBottom`.
    pub(in crate::engine::casting) fn graveyard_to_bottom_effect(
        &mut self,
        ctx: &EffectCtx,
        who: Recipient,
    ) {
        // "puts all the cards from their graveyard on the bottom of
        // their library in a random order" (Endurance; CR 401.4).
        for t in self.recipients(ctx, who) {
            let Target::Player(p) = t else {
                continue;
            };
            let mut cards = self.player(p).graveyard.clone();
            if cards.is_empty() {
                continue;
            }
            rand::seq::SliceRandom::shuffle(cards.as_mut_slice(), &mut self.rng);
            for c in cards {
                if self
                    .objects
                    .get(c)
                    .is_some_and(|o| o.zone == Zone::Graveyard)
                {
                    self.move_object(c, Zone::Library, false);
                }
            }
        }
    }

    /// `Effect::PutInLibrary` with `by`.
    pub(in crate::engine::casting) fn shuffles_into_library_effect(
        &mut self,
        ctx: &EffectCtx,
        by: Recipient,
        what: Recipient,
    ) {
        let mut libraries: SmallVec<[PlayerId; 2]> = self
            .recipients(ctx, by)
            .into_iter()
            .filter_map(|t| match t {
                Target::Player(p) => Some(p),
                Target::Object(_) => None,
            })
            .collect();
        // A copy of a spell that shuffles itself in with its targets has
        // ceased to exist (CR 707.10a): the targets still go.
        if libraries.is_empty() && by != Recipient::SourceOwner {
            return;
        }
        let ts = self.recipients(ctx, what);
        // What leaves the battlefield leaves at once (CR 603.10a).
        let together = self.begin_together(ts.len());
        for t in self.with_merged_siblings(&ctx.targets, ts) {
            let Target::Object(id) = t else {
                continue;
            };
            let Some(o) = self
                .objects
                .get(id)
                .filter(|o| matches!(o.zone, Zone::Battlefield | Zone::Graveyard))
            else {
                continue;
            };
            // A permanent goes to its owner's library (Teferi, Temporal
            // Pilgrim).
            if !libraries.contains(&o.owner) {
                libraries.push(o.owner);
            }
            self.move_object(id, Zone::Library, true);
        }
        self.end_together(together);
        for p in libraries {
            self.shuffle_library(p);
        }
    }

    /// `Effect::PutInLibrary`.
    pub(in crate::engine::casting) fn put_in_library_effect(
        &mut self,
        ctx: &mut EffectCtx,
        what: Recipient,
        place: LibraryPlace,
        any_order: bool,
    ) {
        let ts = self.recipients(ctx, what);
        let mut each: SmallVec<[(Target, LibraryPlace); 2]> = SmallVec::new();
        // "on top of their library in any order" (Drafna's Restoration):
        // the player following the instruction orders them (CR 608.2c),
        // not their owner (CR 401.4).
        let sorted = if any_order {
            smallvec::smallvec![(self.order_cards(ctx.controller, &ts), place)]
        } else {
            self.owners_places(ts, what, place)
        };
        for (ts, place) in sorted {
            each.extend(
                self.with_merged_siblings(&ctx.targets, ts)
                    .into_iter()
                    .map(|t| (t, place)),
            );
        }
        // CR 701.24c: the owner's library is shuffled even if the object
        // to be shuffled into it isn't where it is expected to be (Serra
        // Avatar exiled from the graveyard in response).
        let mut gone: SmallVec<[PlayerId; 2]> = SmallVec::new();
        if place == LibraryPlace::Shuffle
            && each.is_empty()
            && what == Recipient::Source
            && let Some(p) = self.owner_as_known(ctx.source)
        {
            gone.push(p);
        }
        let mut any = false;
        // Shuffled once each when every card is there (CR 701.24).
        let shuffle = place == LibraryPlace::Shuffle;
        // CR 701.24c: even if the object has gone elsewhere.
        let mut libraries: SmallVec<[PlayerId; 2]> = SmallVec::new();
        if shuffle && what == Recipient::Source {
            libraries.extend(self.owner_as_known(ctx.source));
        }
        // "All creatures leave the battlefield simultaneously." (Hallowed
        // Burial's ruling; CR 603.10a).
        let together = self.begin_together(each.len());
        for (t, place) in each {
            let Target::Object(id) = t else {
                continue;
            };
            if shuffle
                && let Some(owner) = self.owner_as_known(id)
                && !libraries.contains(&owner)
            {
                libraries.push(owner);
            }
            // "Put target exiled card with warp on the bottom of its
            // owner's library": a target card in exile.
            // "When God-Eternal Oketra dies or is put into exile from
            // the battlefield, you may put it into its owner's
            // library third from the top": the source, followed from
            // the battlefield into exile.
            if !self.objects.get(id).is_some_and(|o| {
                matches!(o.zone, Zone::Battlefield | Zone::Graveyard | Zone::Stack)
                    || (o.zone == Zone::Exile
                        && (matches!(what, crate::card::Recipient::Target(_))
                            || (what == crate::card::Recipient::Source
                                && self.current_object_from_battlefield(ctx.source) == Some(id)
                                // Not one discarded for the cost into exile
                                // instead (Kogla and Yidaro).
                                && self
                                    .lki
                                    .get(&ctx.source)
                                    .is_none_or(|l| l.object.zone != Zone::Hand))))
            }) {
                if place == LibraryPlace::Shuffle
                    && let Some(p) = self.owner_as_known(id)
                    && !gone.contains(&p)
                {
                    gone.push(p);
                }
                continue;
            }
            // "Put target card from a graveyard on your choice of the
            // top or bottom of its owner's library." (Not Forgotten):
            // the effect's controller chooses.
            let place = if place == crate::card::LibraryPlace::ChosenTopOrBottom {
                let def = self.objects[id].def;
                let top = self.choose_mid(
                    ctx.controller,
                    crate::decision::DecisionKind::TopOrBottom { def },
                    vec![
                        crate::decision::Choice::Accept,
                        crate::decision::Choice::Decline,
                    ],
                ) == 0;
                if top {
                    crate::card::LibraryPlace::Top
                } else {
                    crate::card::LibraryPlace::Bottom
                }
            } else if let crate::card::LibraryPlace::BeneathTop(n) = place {
                // "just beneath the top X cards" (Quarry Colossus):
                // X + 1st from the top (CR 401.7).
                let x = self.eval_num(n, ctx).saturating_add(1);
                crate::card::LibraryPlace::FromTop(u8::try_from(x).unwrap_or(u8::MAX))
            } else {
                place
            };
            let place = if shuffle { LibraryPlace::Top } else { place };
            self.put_in_library(id, place);
            any = true;
        }
        self.end_together(together);
        for p in gone {
            if !libraries.contains(&p) {
                libraries.push(p);
            }
        }
        for p in libraries {
            self.shuffle_library(p);
        }
        // "You may put it on the bottom of its owner's library. If you do,
        // ..." (Neera, Wild Mage): not if it had gone (CR 608.2c).
        if !any {
            ctx.nothing_done();
        }
    }

    /// The owner of `id`, as it last existed if it has left its zone.
    fn owner_as_known(&self, id: ObjId) -> Option<PlayerId> {
        self.objects
            .get(id)
            .or_else(|| self.lki.get(&id).map(|l| &l.object))
            .map(|o| o.owner)
    }

    /// `ts` in the order they are put into libraries, by where they go.
    /// "For each attacking creature, its owner puts it on their choice of
    /// the top or bottom of their library." (Aetherspouts): each player in
    /// turn order chooses for all of theirs, and the order at each end (CR
    /// 401.4), before anything moves (its rulings; CR 101.4).
    fn owners_places(
        &mut self,
        ts: SmallVec<[Target; 2]>,
        what: Recipient,
        place: LibraryPlace,
    ) -> SmallVec<[(SmallVec<[Target; 2]>, LibraryPlace); 1]> {
        if place != LibraryPlace::TopOrBottom || ts.len() < 2 || !what.may_be_several() {
            return smallvec::smallvec![(self.owners_order(ts, what, place), place)];
        }
        let mut out = SmallVec::new();
        // A token isn't kept in a library (CR 111.7): nothing to choose.
        let (tokens, cards): (SmallVec<[Target; 2]>, SmallVec<[Target; 2]>) =
            ts.into_iter().partition(|t| {
                matches!(t, Target::Object(id)
                    if self.objects.get(*id).is_some_and(|o| o.kind == ObjKind::Token))
            });
        out.push((tokens, LibraryPlace::Top));
        for p in self.in_turn_order() {
            let mut top: SmallVec<[Target; 2]> = SmallVec::new();
            let mut bottom: SmallVec<[Target; 2]> = SmallVec::new();
            for t in &cards {
                let Target::Object(id) = *t else { continue };
                let Some(def) = self.objects.get(id).filter(|o| o.owner == p).map(|o| o.def) else {
                    continue;
                };
                let up = self.choose_mid(
                    p,
                    DecisionKind::TopOrBottom { def },
                    vec![Choice::Accept, Choice::Decline],
                ) == 0;
                if up { &mut top } else { &mut bottom }.push(*t);
            }
            for (ts, place) in [(top, LibraryPlace::Top), (bottom, LibraryPlace::Bottom)] {
                out.push((self.owners_order(ts, what, place), place));
            }
        }
        out
    }

    /// `ts` in the order they are put on the top or bottom of libraries.
    /// Several cards put there at once are ordered by their owner (CR
    /// 401.4), who picks each next one, in turn order (CR 101.4).
    fn owners_order(
        &mut self,
        ts: SmallVec<[Target; 2]>,
        what: Recipient,
        place: LibraryPlace,
    ) -> SmallVec<[Target; 2]> {
        if ts.len() < 2 || !what.may_be_several() || !place.keeps_order() {
            return ts;
        }
        let mut out: SmallVec<[Target; 2]> = SmallVec::new();
        for p in self.in_turn_order() {
            let own: SmallVec<[Target; 2]> = ts
                .iter()
                .copied()
                .filter(|t| {
                    // A token isn't kept in a library (CR 111.7).
                    matches!(t, Target::Object(id) if self
                        .objects
                        .get(*id)
                        .is_some_and(|o| o.owner == p && o.kind != ObjKind::Token))
                })
                .collect();
            out.extend(self.order_cards(p, &own));
        }
        out.extend(
            ts.iter()
                .copied()
                .filter(|t| !out.contains(t))
                .collect::<Vec<_>>(),
        );
        out
    }

    /// `ts` in the order `p` picks them, one after another.
    fn order_cards(&mut self, p: PlayerId, ts: &[Target]) -> SmallVec<[Target; 2]> {
        let mut out: SmallVec<[Target; 2]> = SmallVec::new();
        let mut left: Vec<ObjId> = ts.iter().filter_map(crate::state::Target::object).collect();
        while !left.is_empty() {
            let k = if left.len() == 1 || self.interchangeable(&left) {
                0
            } else {
                let options: Vec<Choice> = left
                    .iter()
                    .map(|id| Choice::Target(Target::Object(*id)))
                    .collect();
                self.choose_mid(p, DecisionKind::ChooseCard, options)
            };
            let id = left.remove(k.min(left.len() - 1));
            out.push(Target::Object(id));
        }
        out
    }

    /// `Effect::LookPayLifeEach`.
    pub(in crate::engine::casting) fn look_pay_life_each_effect(
        &mut self,
        ctx: &EffectCtx,
        count: u8,
        life: u32,
    ) {
        let p = ctx.controller;
        let def = self.source_def(ctx);
        let life_n = i32::try_from(life).unwrap_or(i32::MAX);
        let looked: SmallVec<[ObjId; 8]> = self
            .player(p)
            .library
            .iter()
            .rev()
            .take(usize::from(count))
            .copied()
            .collect();
        let bit = 1u8 << p.index().min(7);
        for id in &looked {
            self.objects[*id].revealed |= bit;
        }
        let mut kept: SmallVec<[ObjId; 8]> = SmallVec::new();
        for id in looked {
            let paid = self.payable_life(p) >= life_n
                && self.choose_mid_labeled(
                    p,
                    DecisionKind::PayOrCounter { def },
                    vec![Choice::Accept, Choice::Decline],
                    vec![format!("pay {life_n} life"), String::new()],
                ) == 0;
            if paid {
                self.pay_life(p, life_n);
                kept.push(id);
            } else if self
                .objects
                .get(id)
                .is_some_and(|o| o.zone == Zone::Library)
            {
                self.move_object(id, Zone::Graveyard, false);
            }
        }
        for id in kept {
            if self
                .objects
                .get(id)
                .is_some_and(|o| o.zone == Zone::Library)
            {
                self.move_object(id, Zone::Hand, false);
            }
        }
    }

    /// `Effect::ExileLibrary`.
    pub(in crate::engine::casting) fn exile_library_effect(
        &mut self,
        ctx: &EffectCtx,
        who: Recipient,
        keep: u32,
        face: ExileFace,
    ) {
        for t in self.recipients(ctx, who) {
            let Target::Player(p) = t else {
                continue;
            };
            let n = self.player(p).library.len().saturating_sub(keep as usize);
            for _ in 0..n {
                let Some(top) = self.player(p).library.last().copied() else {
                    break;
                };
                let new = self.move_object(top, Zone::Exile, true);
                self.turn_face_down_in_exile(new, face, ctx.controller);
            }
        }
    }

    /// `Effect::SearchForEachMoved`.
    pub(in crate::engine::casting) fn search_for_each_moved_effect(
        &mut self,
        ctx: &EffectCtx,
        effect: &Effect,
    ) {
        let Effect::SearchForEachMoved {
            verb,
            filter,
            find,
            may,
            tapped,
        } = effect
        else {
            unreachable!("not `Effect::SearchForEachMoved`")
        };
        // Who controlled how many, as each last existed (CR 608.2h).
        let controllers: Vec<PlayerId> = self.this_way.as_ref().map_or_else(Vec::new, |log| {
            log.moved
                .iter()
                .filter(|m| m.is(*verb) && !m.component() && self.moved_matches(ctx, m, filter))
                .filter_map(|m| self.lki.get(&m.old).map(|l| l.object.controller))
                .collect()
        });
        let mut shufflers: SmallVec<[PlayerId; 4]> = SmallVec::new();
        let mut found: Vec<(ObjId, PlayerId)> = Vec::new();
        // CR 701.23i: they choose in turn order.
        for p in self.players_in_turn_order().collect::<Vec<_>>() {
            let n = controllers.iter().filter(|c| **c == p).count();
            if n == 0 {
                continue;
            }
            // A player who can't search still shuffles, unless searching
            // was up to them (`search_effect`).
            if self.search_cap(p, p) == 0 {
                if !*may {
                    shufflers.push(p);
                }
                continue;
            }
            if *may {
                let def = self.source_def(ctx);
                if self.choose_mid(
                    p,
                    DecisionKind::YouMay { def },
                    vec![Choice::Accept, Choice::Decline],
                ) != 0
                {
                    continue;
                }
            }
            shufflers.push(p);
            // CR 701.23h: one search for all of them.
            self.note_search(p, p);
            let mut cards: Vec<ObjId> = self
                .searchable(p, p)
                .into_iter()
                .filter(|id| {
                    let o = &self.objects[*id];
                    let c = self.zone_characteristics(*id, o);
                    find.matches(*id, p, &c, Some(ctx.source), Some(p)) && self.status_ok(find, *id)
                })
                .collect();
            for _ in 0..n {
                // One option for each card alike.
                let mut seen = Vec::new();
                let mut options = Vec::new();
                for id in &cards {
                    let def = self.objects[*id].def;
                    if !seen.contains(&def) {
                        seen.push(def);
                        options.push(Choice::Target(Target::Object(*id)));
                    }
                }
                if options.is_empty() {
                    break;
                }
                // A stated quality may be missed (CR 701.23b).
                options.push(Choice::Decline);
                let k = self.choose_mid(p, DecisionKind::SearchLibrary, options.clone());
                let Choice::Target(Target::Object(id)) = options[k] else {
                    break;
                };
                cards.retain(|c| *c != id);
                found.push((id, p));
            }
        }
        self.entering.extend(found.iter().map(|(id, _)| *id));
        for (id, p) in found {
            self.put_onto_battlefield_with(
                id,
                p,
                crate::engine::replace::Enter {
                    tapped: *tapped,
                    ..Default::default()
                },
            );
        }
        for p in shufflers {
            self.shuffle_library(p);
        }
    }

    /// `Effect::SearchRandomOfDifferent`.
    pub(in crate::engine::casting) fn search_random_of_different_effect(
        &mut self,
        ctx: &mut EffectCtx,
        filter: &ObjFilter,
        n: u8,
    ) {
        // Signal the Clans.
        let p = ctx.controller;
        self.note_search(p, p);
        let top_limit = self.search_cap(p, p);
        let mut found: Vec<ObjId> = Vec::new();
        while found.len() < usize::from(n) {
            let options: Vec<Choice> = self
                .player(p)
                .library
                .iter()
                .rev()
                .take(top_limit)
                .copied()
                .filter(|id| {
                    !found.contains(id) && {
                        let o = &self.objects[*id];
                        let c = self.zone_characteristics(*id, o);
                        filter.matches(*id, o.owner, &c, Some(ctx.source), Some(p))
                    }
                })
                .map(|id| Choice::Target(Target::Object(id)))
                .chain(std::iter::once(Choice::Done))
                .collect();
            if options.len() == 1 {
                break;
            }
            let k = self.choose_mid(p, DecisionKind::SearchLibrary, options.clone());
            let Choice::Target(Target::Object(id)) = options[k] else {
                break;
            };
            self.reveal_in_library(id);
            found.push(id);
        }
        let names: Vec<&str> = found
            .iter()
            .map(|id| self.pool.get(self.objects[*id].def).name.as_str())
            .collect();
        let distinct = found.len() == usize::from(n)
            && names
                .iter()
                .enumerate()
                .all(|(i, a)| !names[..i].contains(a));
        if distinct {
            let k = rand::Rng::random_range(&mut self.rng, 0..found.len());
            ctx.created = Some(self.move_object(found[k], Zone::Hand, false));
        }
        self.shuffle_library(p);
    }

    /// `Effect::LookExileRandom`.
    pub(in crate::engine::casting) fn look_exile_random_effect(
        &mut self,
        ctx: &EffectCtx,
        look: u8,
        exile: u8,
    ) {
        // Orcish Librarian.
        let you = ctx.controller;
        let mut top: Vec<ObjId> = self
            .player(you)
            .library
            .iter()
            .rev()
            .take(usize::from(look))
            .copied()
            .collect();
        let bit = 1u8 << you.index().min(7);
        for id in &top {
            self.objects[*id].revealed |= bit;
        }
        for _ in 0..exile {
            if top.is_empty() {
                break;
            }
            let k = rand::Rng::random_range(&mut self.rng, 0..top.len());
            let id = top.remove(k);
            self.move_object(id, Zone::Exile, false);
        }
        // The rest go back on top in the order chosen, the last
        // chosen on top.
        while top.len() > 1 {
            let options: Vec<Choice> = top
                .iter()
                .map(|id| Choice::Target(Target::Object(*id)))
                .collect();
            let k = self.choose_mid(you, DecisionKind::ChooseCard, options);
            let id = top.remove(k.min(top.len() - 1));
            self.move_object(id, Zone::Library, true);
        }
        if let Some(id) = top.pop() {
            self.move_object(id, Zone::Library, true);
        }
    }

    /// `Effect::LookAtTop`.
    pub(in crate::engine::casting) fn look_at_top_effect(
        &mut self,
        ctx: &EffectCtx,
        count: Num,
        who: Recipient,
        looker: Recipient,
        reorder: bool,
    ) {
        // The player who looks knows the cards where they end up.
        let n = self.eval_num(count, ctx) as usize;
        let mut bits = 0u8;
        let mut orders = None;
        for t in self.recipients(ctx, looker) {
            if let Target::Player(p) = t {
                bits |= 1 << p.index().min(7);
                orders = orders.or(Some(p));
            }
        }
        for t in self.recipients(ctx, who) {
            let Target::Player(p) = t else {
                continue;
            };
            let top: Vec<_> = self
                .player(p)
                .library
                .iter()
                .rev()
                .take(n)
                .copied()
                .collect();
            for id in &top {
                self.objects[*id].revealed |= bits;
            }
            // "..., then put them back in any order": as the player who
            // looked chooses (CR 608.2d).
            if reorder && let Some(looker) = orders {
                self.scry_order_top(looker, p, &top, &[]);
                self.bump();
            }
        }
    }

    /// `Effect::TopToBottom`.
    pub(in crate::engine::casting) fn top_to_bottom_effect(
        &mut self,
        ctx: &mut EffectCtx,
        count: Num,
        reveal: bool,
    ) {
        let n = self.eval_num(count, ctx) as usize;
        let p = ctx.controller;
        let top: Vec<ObjId> = self
            .player(p)
            .library
            .iter()
            .rev()
            .take(n)
            .copied()
            .collect();
        if reveal {
            ctx.revealed.clear();
            for id in &top {
                self.reveal_in_library(*id);
                ctx.revealed.push(*id);
            }
        }
        self.put_on_bottom_in_order(p, top);
        ctx.did = true;
    }

    /// `Effect::RevealTop`.
    pub(in crate::engine::casting) fn reveal_top_effect(
        &mut self,
        ctx: &mut EffectCtx,
        who: Recipient,
        look: bool,
    ) {
        // "Each player reveals the top card of their library"
        // (parley): every card revealed is the resolution's.
        ctx.revealed.clear();
        for t in self.recipients(ctx, who) {
            let Target::Player(p) = t else {
                continue;
            };
            let top = self.player(p).library.last().copied();
            ctx.created = top;
            let Some(top) = top else {
                continue;
            };
            ctx.revealed.push(top);
            if look {
                self.objects[top].revealed |= 1 << ctx.controller.index().min(7);
            } else {
                if let Some(l) = &mut self.this_way {
                    l.revealed.push(top);
                }
                self.reveal_in_library(top);
            }
        }
    }

    /// `Effect::ExileUntilCard`.
    pub(in crate::engine::casting) fn exile_until_card_effect(
        &mut self,
        ctx: &mut EffectCtx,
        who: Recipient,
        filter: &ObjFilter,
    ) {
        // "until you exile a legendary nonland card with lesser mana
        // value" (Jodah, the Unifier): a relation filled in from the
        // resolution.
        let filter = &*self.chosen_filter(filter, ctx);
        for t in self.recipients(ctx, who) {
            let Target::Player(p) = t else {
                continue;
            };
            ctx.created = None;
            while let Some(top) = self.player(p).library.last().copied() {
                self.own_event();
                let new = self.move_object(top, Zone::Exile, true);
                let Some(o) = self.objects.get(new) else {
                    break;
                };
                if o.zone != Zone::Exile {
                    continue;
                }
                let c = self.zone_characteristics(new, o);
                if filter.matches(new, o.owner, &c, Some(ctx.source), Some(ctx.controller))
                    && self.status_ok(filter, new)
                {
                    ctx.created = Some(new);
                    break;
                }
            }
        }
    }

    /// `Effect::RevealUntil`.
    pub(in crate::engine::casting) fn reveal_until_effect(
        &mut self,
        ctx: &mut EffectCtx,
        who: Recipient,
        filter: &ObjFilter,
        count: Option<Num>,
    ) {
        // "until they reveal four land cards": the `want`th match
        // ends it.
        let want = count.map_or(1, |n| self.eval_num(n, ctx));
        // "until you reveal a card with that name" (Spoils of the
        // Vault): the name chosen earlier in the resolution.
        let filter = self.chosen_filter(filter, ctx);
        let filter = &*filter;
        for t in self.recipients(ctx, who) {
            let Target::Player(p) = t else {
                continue;
            };
            ctx.created = None;
            ctx.revealed.clear();
            let mut found = 0;
            if want == 0 {
                continue;
            }
            // CR 701.20: from the top down; the cards stay in the
            // library until an instruction moves them.
            let lib = self.player(p).library.clone();
            for id in lib.iter().rev() {
                self.reveal_in_library(*id);
                ctx.revealed.push(*id);
                let o = &self.objects[*id];
                let c = self.zone_characteristics(*id, o);
                if filter.matches(
                    *id,
                    o.controller,
                    &c,
                    Some(ctx.source),
                    Some(ctx.controller),
                ) && self.status_ok(filter, *id)
                {
                    ctx.created = Some(*id);
                    found += 1;
                    if found >= want {
                        break;
                    }
                }
            }
        }
    }

    /// `Effect::IfCard`.
    pub(in crate::engine::casting) fn if_card_effect(
        &mut self,
        ctx: &mut EffectCtx,
        filter: &ObjFilter,
        negated: bool,
        shares_type: bool,
        revealed: bool,
        then: &[Effect],
    ) {
        let source = self.characteristics_or_lki(ctx.source);
        // "If its mana value is less than or equal to the number of
        // lands you control" (Part in Friendship): the count as the
        // effect happens.
        let filter = &*self.chosen_filter(filter, ctx);
        // "If it's a land card, create a Treasure token. If it's a nonland
        // card, create a 2/2 black Rogue creature token." (Currency
        // Converter): a token isn't a card (CR 111.1), so the second "it"
        // is still the card the first asked about.
        let after_token = ctx
            .created
            .filter(|t| ctx.created_tokens.contains(t) || ctx.earlier_tokens.contains(t));
        let card = if after_token.is_some() && ctx.asked_card.is_some() {
            ctx.asked_card
        } else {
            ctx.created
        };
        ctx.asked_card = card;
        let holds = card
            .filter(|id| self.objects.contains_key(*id))
            .is_some_and(|id| {
                let o = &self.objects[id];
                // "If a creature card is revealed this way": a card
                // left unrevealed matches nothing (CR 701.20), nor
                // one revealed by another effect (a second Delver of
                // Secrets' trigger whose reveal was declined).
                if revealed
                    && (o.revealed != u8::MAX
                        || self
                            .this_way
                            .as_ref()
                            .is_some_and(|l| !l.revealed.contains(&id)))
                {
                    return false;
                }
                let c = self
                    .characteristics(id)
                    .unwrap_or_else(|| self.base_characteristics(o));
                let shares = !shares_type
                    || source.as_ref().is_some_and(|s| {
                        c.subtypes
                            .iter()
                            .any(|t| t.is_creature_type() && s.has_subtype(*t))
                            || s.subtypes
                                .iter()
                                .any(|t| t.is_creature_type() && c.has_subtype(*t))
                    });
                (shares
                    && filter.matches(
                        id,
                        o.controller,
                        &c,
                        Some(ctx.source),
                        Some(ctx.controller),
                    )
                    // "If it's a permanent card with mana value 3 or
                    // less" (Matter Reshaper): the mana value is a
                    // state part of the filter.
                    && self.status_ok(filter, id))
                    != negated
            });
        // For an "Otherwise" after it; optional actions inside set
        // it again.
        ctx.did = holds;
        if holds {
            // "put that card onto the battlefield" in it is about the card
            // too.
            ctx.created = card;
            self.apply_branch(ctx, then);
        }
    }

    /// `Effect::RevealCard`.
    pub(in crate::engine::casting) fn reveal_card_effect(&mut self, ctx: &EffectCtx) {
        if let Some(id) = ctx.created.filter(|id| self.objects.contains_key(*id)) {
            if let Some(l) = &mut self.this_way {
                l.revealed.push(id);
            }
            if self.objects[id].zone == Zone::Hand {
                self.reveal_in_hand(id);
            } else {
                self.reveal_in_library(id);
            }
        }
    }

    /// `Effect::ShuffleLibrary`.
    pub(in crate::engine::casting) fn shuffle_library_effect(
        &mut self,
        ctx: &EffectCtx,
        who: Recipient,
    ) {
        for t in self.recipients(ctx, who) {
            if let Target::Player(p) = t {
                self.shuffle_library(p);
            }
        }
    }

    /// `Effect::Dig`.
    #[allow(clippy::too_many_lines, clippy::many_single_char_names)]
    pub(in crate::engine::casting) fn dig_effect(&mut self, ctx: &mut EffectCtx, effect: &Effect) {
        let Effect::Dig {
            count,
            filter,
            optional,
            all,
            rest_graveyard,
            take,
            take_num,
            total_mv,
            also,
            also2,
            random,
            top: back_on_top,
            onto,
            shuffle,
            at_random,
            split,
            until,
            field,
            second,
            exile_plot,
            rest_hand,
            rest_exile,
            onto_counters,
            onto_counter,
            else_hand,
            exile,
            cast,
            cloak,
            graveyard,
            per,
            sac_first,
            onto_or_hand,
            reveal,
        } = effect
        else {
            unreachable!("not `Effect::Dig`")
        };
        let p = ctx.controller;
        let n = self.eval_num(*count, ctx) as usize;
        // "look at the top seven cards of your library. Then you
        // may sacrifice a creature. If you do, ... where X is 1
        // plus the sacrificed creature's mana value." (Birthing
        // Ritual): `Some(None)` when none was sacrificed.
        let sac_x: Option<Option<usize>> = if *sac_first {
            // The player looks first, then decides (its text's
            // order): the cards are seen as the sacrifice is asked.
            let bit = 1u8 << p.index().min(7);
            let looked: SmallVec<[ObjId; 8]> = self
                .player(p)
                .library
                .iter()
                .rev()
                .take(n)
                .copied()
                .collect();
            for id in looked {
                self.objects[id].revealed |= bit;
            }
            Some(self.dig_sacrifice(p))
        } else {
            None
        };
        // "reveal the top X cards of your library, where X is ....
        // You may put a green permanent card with mana value X or
        // less from among them ..." (Hatchery Spider): the dig's X.
        // Only a counted dig names its own X; with a number, X is
        // the spell's or ability's (CR 107.3).
        let counted = matches!(count, crate::card::Num::Count(_));
        // "Reveal the top X cards ... permanent cards with mana
        // value X or less" (Genesis Wave): the spell's X, filled in
        // too (unfilled, the mana value wouldn't restrict).
        let x = match sac_x {
            Some(Some(x)) => x,
            _ if counted => n,
            _ => ctx.x as usize,
        };
        // "with mana value less than or equal to the number of lands
        // you control" (Loot, Exuberant Explorer): the count as the
        // dig happens.
        let bound_of = |f: &Option<crate::card::ObjFilter>| {
            f.as_ref()
                .and_then(|f| f.status.bound)
                .map(|b| self.eval_num(b.n, ctx))
        };
        let (bound, bound_also) = (bound_of(filter), bound_of(also));
        // "land and/or legendary permanent cards with mana value X
        // or less" (Kamahl's Druidic Vow): X filled in each
        // alternative too (`dig_any_x`, `dig_fill_mv_x`).
        let fill_x = |f: Option<&crate::card::ObjFilter>, bound: Option<u32>| {
            f.filter(|f| dig_any_x(f) || bound.is_some()).map(|f| {
                let mut g = f.clone();
                dig_fill_mv_x(&mut g, x);
                if let Some(v) = bound {
                    GameState::fill_bound(&mut g, v);
                }
                g
            })
        };
        let filled = fill_x(filter.as_ref(), bound).map(Some);
        let filled_also = fill_x(also.as_ref(), bound_also).map(Some);
        let filter = filled.as_ref().unwrap_or(filter);
        let also = filled_also.as_ref().unwrap_or(also);
        // "a creature card of the chosen type" (Icon of Ancestry):
        // the choice filled in (CR 607.2a).
        let chosen_filled = filter
            .as_ref()
            .filter(|f| f.chosen || f.same.is_some())
            .map(|f| Some(self.chosen_filter(f, ctx).into_owned()));
        let filter = chosen_filled.as_ref().unwrap_or(filter);
        let matches = |s: &Self, f: Option<&crate::card::ObjFilter>, id: ObjId| {
            f.is_none_or(|f| {
                let c = s.zone_characteristics(id, &s.objects[id]);
                f.matches(id, p, &c, Some(ctx.source), Some(p)) && s.status_ok(f, id)
            })
        };
        // CR 303.4g, 614.17: an Aura with nothing it could enchant, or a
        // creature card under Grafdigger's Cage, can't be put onto the
        // battlefield, so it isn't chosen for it (CR 608.2d; Knickknack
        // Ouphe's ruling) and goes with the rest.
        let enters = |s: &Self, id: ObjId| s.aura_has_host(id, p) && !s.enter_banned(id);
        let fielded = onto.is_some() && !*onto_or_hand && sac_x != Some(None);
        let eligible = |s: &Self, f: Option<&crate::card::ObjFilter>, id: ObjId| {
            (!fielded || enters(s, id)) && matches(s, f, id)
        };
        // "You may cast a spell from among them without paying its mana
        // cost": the faces of a card that can be cast so, each judged as
        // the spell it would be (CR 601.3e, 709.3a, 712.11c, 715.3a).
        let cast_faces = |s: &Self, f: Option<&crate::card::ObjFilter>, id: ObjId| {
            let main = s.objects[id].def;
            let mut faces = s.castable_faces(p, id, AltCast::Free);
            faces.retain(|face| {
                let d = s.pool.get(*face);
                if *face == main {
                    return matches(s, f, id);
                }
                f.is_none_or(|f| {
                    mv_fits(f, d.mana_cost.mana_value())
                        && f.matches(id, p, &s.spell_chars(*face, p), Some(ctx.source), Some(p))
                })
            });
            faces
        };
        let lib = &self.player(p).library;
        let top: Vec<ObjId> = if *until {
            // CR 701.20: from the top down until the `n`th matching
            // card, every card revealed.
            let mut found = 0;
            let mut top = Vec::new();
            for id in lib.iter().rev().copied() {
                if found >= n {
                    break;
                }
                top.push(id);
                if matches(self, filter.as_ref(), id) {
                    found += 1;
                }
            }
            for id in &top {
                self.reveal_in_library(*id);
            }
            top
        } else {
            let top: Vec<ObjId> = lib.iter().rev().take(n).copied().collect();
            if *reveal == DigReveal::All {
                for id in &top {
                    self.reveal_in_library(*id);
                }
            }
            top
        };
        let mut taken: Vec<ObjId> = Vec::new();
        if sac_x == Some(None) {
            // Nothing sacrificed: nothing is put onto the
            // battlefield; the rest go as usual.
        } else if let Some(per) = per {
            // "For each card type, you may exile a card of that
            // type from among them." (with `until`, the filter
            // only counted the cards revealed).
            let f = if *until { None } else { filter.as_ref() };
            let ok: Vec<ObjId> = top
                .iter()
                .copied()
                .filter(|id| eligible(self, f, *id))
                .collect();
            taken = self.dig_per(p, &ok, *per);
        } else if *all {
            taken = top
                .iter()
                .copied()
                .filter(|id| eligible(self, filter.as_ref(), *id))
                .collect();
        } else {
            // Up to `take` cards matching the filter, one at a time,
            // then one matching `also` ("a creature card and/or a
            // land card").
            // "Put X cards from among them" (Stargaze): the take as
            // a number, X the spell's.
            let any = take_num.is_none() && *take == u32::MAX;
            let take = take_num.map_or(*take as usize, |k| self.eval_num(k, ctx) as usize);
            // "Put any number of ...": none is a number too.
            // "Choose a creature card and/or a land card from among
            // them." (Green Sun's Twilight, not "you may"): at
            // least one if there is one; the first may be passed
            // over only for an `also` card, which may be passed
            // over only once one is taken.
            let either = !*optional && also.is_some() && also2.is_none();
            let also_there = either && top.iter().any(|id| eligible(self, also.as_ref(), *id));
            let picks: Vec<(Option<&crate::card::ObjFilter>, bool)> =
                std::iter::repeat_n(filter.as_ref(), take.min(top.len()))
                    .map(|f| (f, *optional || any || also_there))
                    .chain(also.as_ref().map(|f| (Some(f), true)))
                    .chain(also2.as_ref().map(|f| (Some(f), true)))
                    .collect();
            // "with total mana value 6 or less": only a card that
            // keeps the total within the bound.
            let bound = total_mv.map(|t| self.eval_num(t, ctx));
            let mv = |s: &Self, id: ObjId| s.mana_value(&s.objects[id]);
            // "with different powers": no power taken twice.
            let distinct = filter.as_ref().is_some_and(|f| {
                let mut g = Some(f);
                let mut any = false;
                while let Some(h) = g {
                    any |= h.status.different_powers;
                    g = h.or.as_deref();
                }
                any
            });
            let power = |s: &Self, id: ObjId| s.zone_characteristics(id, &s.objects[id]).power;
            for (i, (f, may)) in picks.into_iter().enumerate() {
                let may = may && !(either && i > 0 && taken.is_empty());
                let used: u32 = taken.iter().map(|id| mv(self, *id)).sum();
                let powers: SmallVec<[i16; 8]> = if distinct {
                    taken.iter().map(|id| power(self, *id)).collect()
                } else {
                    SmallVec::new()
                };
                let mut options: Vec<Choice> = top
                    .iter()
                    .copied()
                    .filter(|id| {
                        !taken.contains(id)
                            // "You may cast a spell from among them
                            // without paying its mana cost": one
                            // that can be cast so.
                            && if *cast {
                                !cast_faces(self, f, *id).is_empty()
                            } else {
                                eligible(self, f, *id)
                            }
                            && bound.is_none_or(|b| used + mv(self, *id) <= b)
                            && !powers.contains(&power(self, *id))
                    })
                    .map(|id| Choice::Target(Target::Object(id)))
                    .collect();
                if options.is_empty() {
                    if also.is_some() {
                        continue;
                    }
                    break;
                }
                if may && !*at_random {
                    options.push(Choice::Decline);
                }
                // "Put a random creature card from among them ...":
                // from the game's random number generator.
                let k = if *at_random {
                    rand::Rng::random_range(&mut self.rng, 0..options.len())
                } else {
                    self.choose_mid(p, DecisionKind::SearchLibrary, options.clone())
                };
                match options[k] {
                    Choice::Target(Target::Object(id)) => {
                        if *cast {
                            let faces = cast_faces(self, f, id);
                            self.choose_cast_face(p, id, &faces);
                        }
                        taken.push(id);
                    }
                    _ if also.is_some() => {}
                    _ => break,
                }
            }
        }
        // "You may reveal a creature card from among them" (CR 701.20a).
        if *reveal == DigReveal::Taken {
            for id in &taken {
                self.reveal_in_library(*id);
            }
        }
        // Every player knows a card that was revealed on its way to the
        // hand.
        let shown = *until || *reveal != DigReveal::None;
        // "Put all land cards revealed this way onto the battlefield
        // tapped and put all creature cards revealed this way into
        // your hand." (Zimone's Experiment): the lands first.
        if let Some(f) = split {
            // A creature land that can't enter is a creature card still.
            let (field, hand): (Vec<ObjId>, Vec<ObjId>) = taken
                .iter()
                .copied()
                .partition(|id| matches(self, Some(f), *id) && enters(self, *id));
            // The lands enter, and the rest are taken, at once.
            self.entering.extend(&taken);
            for id in field {
                let new = self.put_onto_battlefield_with(
                    id,
                    p,
                    crate::engine::replace::Enter {
                        tapped: true,
                        ..crate::engine::replace::Enter::default()
                    },
                );
                ctx.created = Some(new);
            }
            for id in hand {
                self.dig_to_hand(id, shown);
            }
        } else if let Some(tapped) = *onto
            // "put the chosen cards onto the battlefield or into
            // your hand" (Green Sun's Twilight): one place for all.
            && !(*onto_or_hand
                && !taken.is_empty()
                && self.choose_mid(
                    p,
                    DecisionKind::ChooseOption {
                        def: self.source_def(ctx),
                    },
                    vec![Choice::Mode(0), Choice::Mode(1)],
                ) == 1)
        {
            // CR 110.2a: under the controller's control.
            self.entering.extend(&taken);
            for id in &taken {
                // "If that card has mana value 3 or less, it enters
                // with three additional +1/+1 counters on it."
                // (CR 122.6).
                let counters = onto_counters
                    .filter(|(m, _)| self.mana_value(&self.objects[*id]) <= u32::from(*m))
                    .map(|(_, n)| (CounterKind::PlusOnePlusOne, n))
                    // "with a shield counter on it" (Elspeth
                    // Resplendent).
                    .or(onto_counter.map(|k| (k, 1)));
                let new = self.put_onto_battlefield_with(
                    *id,
                    p,
                    crate::engine::replace::Enter {
                        tapped,
                        counters,
                        ..crate::engine::replace::Enter::default()
                    },
                );
                ctx.created = Some(new);
            }
            // Chosen "onto the battlefield or into your hand", but it
            // couldn't enter: with the rest.
            taken.retain(|id| {
                self.objects
                    .get(*id)
                    .is_none_or(|o| o.zone != Zone::Library)
            });
            // "If you don't, put a card from among them into your
            // hand." (Planar Genesis): one card of any kind.
            if *else_hand && taken.is_empty() {
                let options: Vec<Choice> = top
                    .iter()
                    .map(|id| Choice::Target(Target::Object(*id)))
                    .collect();
                if !options.is_empty() {
                    let k = self.choose_mid(p, DecisionKind::SearchLibrary, options.clone());
                    if let Choice::Target(Target::Object(id)) = options[k] {
                        taken.push(id);
                        self.dig_to_hand(id, shown);
                    }
                }
            }
        } else if *cast {
            // CR 608.2g: cast from the library as the effect
            // finishes (the last pending is cast first).
            ctx.did = !taken.is_empty();
            let e = self.exile_casts.get_or_insert_with(Box::default);
            e.ordered = true;
            // Not cast after all, one goes with the rest.
            let rest = if *rest_graveyard {
                Some(crate::state::IfUncast::Graveyard)
            } else if *rest_hand {
                Some(crate::state::IfUncast::Hand)
            } else if *rest_exile {
                Some(crate::state::IfUncast::Exile)
            } else {
                (!*shuffle).then_some(crate::state::IfUncast::LibraryBottom)
            };
            for id in taken.iter().rev() {
                e.pending.push((p, *id, AltCast::Free));
                e.if_uncast.extend(rest.map(|to| (*id, to)));
            }
        } else if *exile {
            // "You may exile a creature card from among them." (CR
            // 406.3: face up): "the exiled card" after, none if
            // none was.
            ctx.created = None;
            for id in &taken {
                let new = self.move_object(*id, Zone::Exile, false);
                if self.objects.get(new).is_some_and(|o| o.zone == Zone::Exile) {
                    ctx.created = Some(new);
                }
            }
        } else if *graveyard {
            // "Put all creature cards revealed this way into your
            // graveyard" (Old Stickfingers).
            for id in &taken {
                ctx.created = Some(self.move_object(*id, Zone::Graveyard, false));
            }
        } else if *cloak {
            // "cloak two of them" (CR 701.58a).
            for id in &taken {
                // Nobody else sees which of them it is.
                if top.len() > 1
                    && let Some(o) = self.objects.get_mut(*id)
                {
                    o.revealed &= 1 << p.index().min(7);
                }
                // One at a time (CR 701.58e).
                self.next_event();
                ctx.created = Some(self.cloak_card(*id, p));
            }
        } else if *exile_plot {
            // "You may exile a nonland card from among them. If you
            // do, it becomes plotted." (CR 702.170a).
            for id in &taken {
                let new = self.move_object(*id, Zone::Exile, false);
                if self.objects.get(new).is_some_and(|o| o.zone == Zone::Exile) {
                    self.mark_plotted(new);
                    ctx.created = Some(new);
                }
            }
        } else if let Some(fd) = field {
            // "You may put it onto the battlefield if it's your turn.
            // If you don't put it onto the battlefield, put it into
            // your hand." (CR 110.2a: under the controller's
            // control).
            for id in &taken {
                let mv = self.mana_value(&self.objects[*id]);
                let ok = enters(self, *id)
                    && fd.max_mv.is_none_or(|m| mv <= u32::from(m))
                    && fd.cond.is_none_or(|c| {
                        let c = self.pool.condition(c).clone();
                        self.condition_for(&c, p, ctx.source, ctx.trigger_obj)
                    });
                let def = self.objects[*id].def;
                if ok
                    && self.choose_mid(
                        p,
                        DecisionKind::YouMay { def },
                        vec![Choice::Accept, Choice::Decline],
                    ) == 0
                {
                    let new = self.put_onto_battlefield_with(
                        *id,
                        p,
                        crate::engine::replace::Enter::default(),
                    );
                    ctx.created = Some(new);
                    if fd.haste
                        && self
                            .objects
                            .get(new)
                            .is_some_and(|o| o.zone == Zone::Battlefield)
                    {
                        self.effect_until_end_of_turn(
                            ctx,
                            new,
                            smallvec::smallvec![Modification::AddKeywords(KeywordSet::of([
                                Keyword::Haste
                            ]))],
                        );
                    }
                } else {
                    self.dig_to_hand(*id, shown);
                }
            }
        } else if !*back_on_top {
            for id in &taken {
                self.dig_to_hand(*id, shown);
            }
        }
        // "Then put any number of land cards from among them onto the
        // battlefield tapped": one at a time, the controller choosing
        // (CR 110.2a: under their control).
        if let Some(sec) = second {
            loop {
                let mut options: Vec<Choice> = top
                    .iter()
                    .copied()
                    .filter(|id| {
                        !taken.contains(id)
                            && self
                                .objects
                                .get(*id)
                                .is_some_and(|o| o.zone == Zone::Library)
                            && enters(self, *id)
                            && matches(self, Some(&sec.0), *id)
                    })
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
                taken.push(id);
                let new = self.put_onto_battlefield_with(
                    id,
                    p,
                    crate::engine::replace::Enter {
                        tapped: sec.1,
                        ..crate::engine::replace::Enter::default()
                    },
                );
                ctx.created = Some(new);
            }
        }
        // "Then shuffle." (CR 701.24): the rest stay; the library is
        // shuffled.
        let mut top = top;
        if *shuffle {
            self.shuffle_library(p);
            top.clear();
        }
        if *random && !*rest_graveyard {
            use rand::seq::SliceRandom;
            top.shuffle(&mut self.rng);
        }
        top.retain(|id| {
            !taken.contains(id)
                && self
                    .objects
                    .get(*id)
                    .is_some_and(|o| o.zone == Zone::Library)
        });
        let some_left = !top.is_empty();
        if !(*rest_graveyard || *rest_hand || *rest_exile || *random) {
            // "Put the rest on the bottom of your library in any order."
            self.put_on_bottom_in_order(p, std::mem::take(&mut top));
        }
        for id in top {
            if *rest_graveyard {
                self.move_object(id, Zone::Graveyard, false);
            } else if *rest_hand {
                self.dig_to_hand(id, *until || *reveal == DigReveal::All);
            } else if *rest_exile {
                self.move_object(id, Zone::Exile, false);
            } else {
                self.move_object(id, Zone::Library, false);
            }
        }
        // The player who looked at them knows what they put back on top
        // (CR 401.2: until the library is shuffled or the card moves).
        if *back_on_top {
            for id in &taken {
                if let Some(o) = self.objects.get_mut(*id) {
                    o.revealed |= 1 << p.index().min(7);
                }
            }
        }
        // Which one stayed on top, only `p` knows where the others went
        // unseen (`scry_order_top`).
        if *back_on_top && some_left && !shown && !*rest_graveyard && !*rest_exile {
            self.known_only_to(p, &taken);
        }
        // "put up to two of them back on top of your library in any
        // order" (Rowan's Grim Search): once the rest have gone,
        // the kept cards are the library's top; the player picks
        // each next card from the top down, as they lie first.
        if *back_on_top && taken.len() > 1 {
            let lib = &self.player(p).library;
            let m = taken.len();
            if lib.len() >= m && lib[lib.len() - m..].iter().all(|id| taken.contains(id)) {
                let mut left: Vec<ObjId> = lib[lib.len() - m..].iter().rev().copied().collect();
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
                let lib = &mut self.player_mut(p).library;
                let len = lib.len();
                for (i, id) in order.iter().enumerate() {
                    lib[len - 1 - i] = *id;
                }
                // Only `p` knows the order (`scry_order_top`).
                for id in order {
                    self.objects[id].revealed &= 1 << p.index().min(7);
                }
            }
        }
    }

    /// `Effect::Piles`.
    pub(in crate::engine::casting) fn piles_effect(
        &mut self,
        ctx: &mut EffectCtx,
        effect: &Effect,
    ) {
        let Effect::Piles {
            count,
            reveal,
            face_down,
            separator,
            opponent_chooses,
            form,
        } = effect
        else {
            unreachable!("not `Effect::Piles`")
        };
        self.piles(
            *form,
            ctx,
            *count,
            *reveal,
            *face_down,
            *separator,
            *opponent_chooses,
        );
    }
}

/// What only this family calls.
impl GameState {
    /// Scry (CR 701.22) or surveil (CR 701.25) `n`: the player chooses
    /// which of the top `n` cards go down (to the bottom, or the
    /// graveyard), and the order of those going to the bottom and of the
    /// rest, put back on top.
    pub(in crate::engine::casting) fn scry_or_surveil(
        &mut self,
        p: PlayerId,
        n: u32,
        graveyard: bool,
    ) {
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
        if n == 0 {
            return;
        }
        // With an empty library it is still a scry or surveil (CR 701.22d,
        // 701.25d), of no cards.
        let lib = &self.player(p).library;
        let n = (n as usize).min(lib.len());
        // Top of the library is the end of the vector.
        let top: Vec<ObjId> = lib[lib.len() - n..].iter().rev().copied().collect();
        // The scrying player knows these cards where they end up.
        // Of several, nobody else knows which goes where.
        let bit = 1 << p.index().min(7);
        for id in &top {
            let seen = &mut self.objects[*id].revealed;
            *seen = if n > 1 { bit } else { *seen | bit };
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
                    milled: false,
                    drawn: false,
                    returned: false,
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

    /// Puts a card of a dig into its owner's hand; with `shown`, a card
    /// every player saw revealed, and so knows there.
    fn dig_to_hand(&mut self, id: ObjId, shown: bool) {
        let new = self.move_object(id, Zone::Hand, false);
        if shown
            && let Some(o) = self.objects.get_mut(new)
            && o.zone == Zone::Hand
        {
            o.revealed = u8::MAX;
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
                let mv = |x: ObjId| self.mana_value_or_lki(x);
                matches!((mv(id), trigger_obj.and_then(mv)), (Some(a), Some(b)) if a < b)
            }
            _ => true,
        }
    }

    /// The libraries a search by `p` goes through: their own, or those
    /// `SearchMore::library` names.
    fn search_libraries(
        &mut self,
        ctx: &EffectCtx,
        p: PlayerId,
        more: Option<&crate::card::SearchMore>,
    ) -> SmallVec<[PlayerId; 2]> {
        // "Search target opponent's library" (Bribery): whose library;
        // the searcher still chooses, and controls what they put onto the
        // battlefield. With no such player left, nothing is searched.
        // "For each player, search that player's library for a nonland
        // card and exile it, then that player shuffles." (Jace, Architect
        // of Thought): each library in turn.
        match more.and_then(|m| m.library) {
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
        }
    }

    /// `p` searches `lp`'s library (CR 701.19) for `count` cards matching
    /// `filter` and put them where `to` says, then shuffle. With `reveal`,
    /// a card put into a hand is known to every player (CR 701.20) until
    /// it moves.
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)] // one arm per destination
    fn search_library_of(
        &mut self,
        ctx: &mut EffectCtx,
        p: PlayerId,
        lp: PlayerId,
        filter: &crate::card::ObjFilter,
        count: crate::card::Num,
        to: SearchTo,
        reveal: bool,
        (graveyard, name, more): (bool, Option<&str>, Option<&crate::card::SearchMore>),
    ) {
        let to = &to;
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
        // The other zones are searched where the library can't be.
        let mut top_limit = self.search_cap(p, lp);
        // "While you're searching your library" (Panglacial Wurm): before
        // a card is found.
        let cast_searching = if lp == p && top_limit > 0 {
            self.cast_while_searching(p)
        } else {
            0
        };
        if top_limit != usize::MAX {
            top_limit = top_limit.saturating_sub(cast_searching);
        }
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
        // Simply "a card" or "three cards" must be found (CR 701.23d); a
        // stated quality may always be missed (CR 701.23b).
        let bare = ObjFilter::default();
        let quality = rel.is_some()
            || more.up_to
            || more.different_names
            || more.different_powers
            || more.total_mv.is_some()
            || more.could_enchant;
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
                    let mut c = self.zone_characteristics(*id, o);
                    let variant = self.hexproof_variant_sought(filter, &c);
                    if variant {
                        c.keywords = c.keywords.with(crate::card::Keyword::Hexproof);
                    }
                    let flash = self.given_flash_sought(filter, *id);
                    if flash {
                        c.keywords = c.keywords.with(Keyword::Flash);
                    }
                    let card_name = &self.pool.get(o.def).name;
                    if filter.matches(*id, p, &c, Some(ctx.source), Some(p))
                        // (`status_ok` would read the card's own keywords.)
                        && (variant || flash || self.status_ok(filter, *id))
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
                                .any(|f| self.pool.defs_share_name(self.objects[*f].def, o.def)))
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
                                self.zone_characteristics(*f, &self.objects[*f]).power == c.power
                            }))
                        && !seen.contains(&(o.def, o.zone))
                        && enchant_host.is_none_or(|h| {
                            h.zip(self.pool.get(o.def).enchant())
                                .is_some_and(|(h, s)| self.could_enchant(*id, s, h, p))
                        })
                    {
                        seen.push((o.def, o.zone));
                        options.push(Choice::Target(Target::Object(*id)));
                    }
                }
                // "exactly two cards ... that have different names": only a
                // card that can be one of so many (one with another name for
                // it), and the search doesn't stop short of them.
                if more.exactly {
                    let after = (*n as usize).saturating_sub(found.len() + 1);
                    let ids: Vec<ObjId> = options
                        .iter()
                        .filter_map(|o| match o {
                            Choice::Target(Target::Object(id)) => Some(*id),
                            _ => None,
                        })
                        .collect();
                    options.retain(|o| {
                        let Choice::Target(Target::Object(first)) = o else {
                            return false;
                        };
                        let mut with = vec![*first];
                        for id in &ids {
                            let same = |w: &ObjId| {
                                let (a, b) = (self.objects[*w].def, self.objects[*id].def);
                                self.pool.defs_share_name(a, b)
                            };
                            if with.len() <= after && !with.iter().any(same) {
                                with.push(*id);
                            }
                        }
                        with.len() > after
                    });
                }
                if options.is_empty() {
                    break;
                }
                if (quality || name.is_some() || *filter != bare)
                    && (!more.exactly || found.is_empty())
                {
                    options.push(Choice::Decline);
                }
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
        // "If you search your library this way, shuffle." (and/or
        // graveyard): searched if a card was found there, or if none was
        // found at all.
        let whole = !(graveyard || more.hand) || more.all;
        let from_library = whole
            || cast_searching > 0
            || (found.is_empty() && top_limit > 0)
            || found.iter().any(|id| {
                self.objects
                    .get(*id)
                    .is_some_and(|o| o.zone == Zone::Library)
            });
        // "Whenever an opponent searches their library" (CR 701.19).
        // "Whenever an opponent searches their library": not another
        // player's library.
        if from_library && lp == p && top_limit > 0 {
            // "If an opponent searched their library this turn" (CR 701.23).
            self.log_event(crate::card::TurnEvent::Searched, p, 1);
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
        // All found go where they go at once.
        self.entering.extend(&found);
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
                            (Some(s), Some(h), _) => self.could_enchant(id, s, h, p),
                            (Some(_), _, _) => false,
                        };
                        if !legal {
                            continue;
                        }
                        if spec != Some(TargetSpec::Player) {
                            host_player = None;
                        }
                        obj.map(Target::Object)
                            .or_else(|| host_player.map(Target::Player))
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
                        crate::engine::replace::Enter {
                            tapped: *tapped,
                            // "with a stun counter on it" (CR 122.6).
                            counters: more.counters.map(|(k, n)| (k, self.eval_num(n, ctx))),
                            ..crate::engine::replace::Enter::default()
                        },
                    );
                    self.enchant_as_entered(new, host);
                    ctx.created = Some(new);
                }
                SearchTo::TopOfLibrary => top.push(id),
                // "Shuffle the chosen cards into your library": a card from
                // the graveyard is put there; the shuffle follows.
                SearchTo::Library => {
                    ctx.created = Some(id);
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
                    // "it" is found in the public zone it went to instead
                    // (Rest in Peace; CR 400.7j).
                    if let Some(m) = self
                        .this_way
                        .as_mut()
                        .and_then(|log| log.moved.iter_mut().rev().find(|m| m.old == id))
                    {
                        m.milled = true;
                    }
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
                            crate::engine::replace::Enter {
                                counters: more.counters.map(|(k, n)| (k, self.eval_num(n, ctx))),
                                ..crate::engine::replace::Enter::default()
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
        // Put there after the shuffle, so where it is is known: to every
        // player if it was revealed (CR 701.20a), else to the searcher. Of
        // several unlike cards the order isn't revealed (Congregation at
        // Dawn's ruling), so only the searcher knows each one's place.
        let ordered = top
            .iter()
            .any(|id| self.objects[*id].def != self.objects[top[0]].def);
        let placed = if reveal && ordered {
            top.clone()
        } else {
            Vec::new()
        };
        for id in top {
            let lib = &mut self.player_mut(lp).library;
            lib.retain(|x| *x != id);
            lib.push(id);
            if reveal {
                self.reveal_in_library(id);
            } else if let Some(o) = self.objects.get_mut(id) {
                o.revealed |= 1 << p.index().min(7);
            }
        }
        self.known_only_to(p, &placed);
    }

    /// Whether `filter` looks for a card with hexproof and the card with
    /// characteristics `c` has "hexproof from [quality]", which such an
    /// effect finds too (CR 702.11e).
    fn hexproof_variant_sought(
        &self,
        filter: &ObjFilter,
        c: &crate::state::Characteristics,
    ) -> bool {
        std::iter::successors(Some(filter), |f| f.or.as_deref())
            .any(|f| f.keywords.contains(crate::card::Keyword::Hexproof))
            && c.abilities.iter().any(|a| {
                matches!(
                    self.pool.ability(*a),
                    crate::card::AbilityDef::HexproofFrom(_)
                )
            })
    }

    /// Whether the search of `filter` is for a card with flash and a static
    /// ability gives the card `id` flash where it is ("Creature cards you
    /// own that aren't on the battlefield have flash."; Teferi, Mage of
    /// Zhalfir).
    fn given_flash_sought(&self, filter: &ObjFilter, id: ObjId) -> bool {
        self.cost_change_sources > 0
            && std::iter::successors(Some(filter), |f| f.or.as_deref())
                .any(|f| f.keywords.contains(Keyword::Flash))
            && self
                .objects
                .get(id)
                .is_some_and(|o| self.card_given_flash(o.owner, self.pool.get(o.def), id))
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
        // Which piles every player has seen, and who else has seen both.
        let mut open = [false, false];
        let mut seen = 0u8;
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
            open[k.min(1)] = true;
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
            open = [public, public || face_down];
            seen = bits;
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
        // They saw which cards those are, and which pile goes to the hand
        // (CR 701.20a).
        if open[k.min(1)] {
            seen = u8::MAX;
        }
        match form {
            PileForm::HandGraveyard | PileForm::TwoFaceDown => {
                for id in chosen {
                    self.move_to_hand_seen(id, seen);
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
                    self.move_to_hand_seen(pick, seen);
                }
                self.put_on_bottom_in_order(me, others);
            }
            PileForm::HandBottom => {
                for id in chosen {
                    self.move_to_hand_seen(id, seen);
                }
                self.put_on_bottom_in_order(me, rest);
            }
            // "onto the battlefield under your control and the rest into
            // their owners' graveyards".
            PileForm::ExiledToBattlefield => {
                self.entering.extend(&chosen);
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
                    let s = shown(&shown_as, card);
                    if self.played_as_land(me, card) {
                        self.play_or_cast_free(me, card, s, AltCast::Free);
                    } else {
                        self.offer_exile_cast_shown(card, AltCast::Free, me, s);
                    }
                }
            }
        }
    }

    /// Put `id` into its owner's hand, where the players `seen` (a bit
    /// each) know it.
    fn move_to_hand_seen(&mut self, id: ObjId, seen: u8) {
        let new = self.move_object(id, Zone::Hand, false);
        if let Some(o) = self.objects.get_mut(new)
            && o.zone == Zone::Hand
        {
            o.revealed |= seen;
        }
    }

    /// `cards` in the order `p` puts them on the bottom of a library "in any
    /// order", each going under the ones before (not asked among cards that
    /// are alike).
    pub(in crate::engine::casting) fn order_for_bottom(
        &mut self,
        p: PlayerId,
        mut cards: Vec<ObjId>,
    ) -> Vec<ObjId> {
        let mut order = Vec::with_capacity(cards.len());
        while !cards.is_empty() {
            let k = if self.interchangeable(&cards) {
                0
            } else {
                let options: Vec<Choice> = cards
                    .iter()
                    .map(|id| Choice::Target(Target::Object(*id)))
                    .collect();
                self.choose_mid(p, DecisionKind::ChooseCard, options)
            };
            order.push(cards.remove(k.min(cards.len() - 1)));
        }
        order
    }

    /// Put `cards` on the bottom of `p`'s library "in any order"
    /// (`order_for_bottom`).
    pub(in crate::engine::casting) fn put_on_bottom_in_order(
        &mut self,
        p: PlayerId,
        cards: Vec<ObjId>,
    ) {
        let ordered = self.order_for_bottom(p, cards);
        let placed: Vec<ObjId> = ordered
            .into_iter()
            .map(|id| self.move_object(id, Zone::Library, false))
            .collect();
        for new in placed {
            // The player who ordered them knows them there.
            if let Some(o) = self.objects.get_mut(new)
                && o.zone == Zone::Library
            {
                o.revealed |= 1 << p.index().min(7);
            }
        }
    }
}
