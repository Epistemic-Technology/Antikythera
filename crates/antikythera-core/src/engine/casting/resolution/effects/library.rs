//! Effects on a library as they resolve: mill, scry, surveil, search,
//! shuffle, and looking at, revealing or digging through cards from the top.

use crate::card::{
    CounterKind, Effect, ExileFace, Keyword, KeywordSet, LibraryPlace, Modification, Num,
    ObjFilter, Recipient,
};
use crate::decision::{Choice, DecisionKind};
use crate::engine::casting::{EffectCtx, dig_any_x, dig_fill_mv_x};
use crate::event::Event;
use crate::ids::{ObjId, PlayerId};
use crate::state::{AltCast, GameState, Target, Zone};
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
                    if self
                        .objects
                        .get(new)
                        .is_some_and(|o| o.zone == Zone::Graveyard)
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
                // "Mill a card. You may play that card this turn.":
                // the one card milled is "that card".
                let before = self.player(p).graveyard.len();
                self.mill(p, n);
                if n == 1
                    && self.player(p).graveyard.len() > before
                    && let Some(&new) = self.player(p).graveyard.last()
                {
                    ctx.created = Some(new);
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
                    let Some(top) = self.player(p).library.last().copied() else {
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
        ctx: &mut EffectCtx,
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
        // "Players can't search libraries." (Mindlock Orb): the
        // library is still shuffled (its rulings).
        if !*graveyard
            && (self.player_static_sources > 0 || !self.rules.is_empty())
            && self.rule_in_force(crate::card::RuleKind::NoSearch)
        {
            // "Then that player shuffles." (Bribery): that player's
            // library.
            let owner = more.as_ref().and_then(|m| m.library).and_then(|r| {
                self.recipients(ctx, r).into_iter().find_map(|t| match t {
                    Target::Player(q) => Some(q),
                    Target::Object(_) => None,
                })
            });
            // (A search that prints no shuffle leaves it to the
            // instruction that does.)
            if !more.as_ref().is_some_and(|m| m.no_shuffle) {
                for p in searchers {
                    self.shuffle_library(owner.unwrap_or(p));
                }
            }
            return;
        }
        for p in searchers {
            // "Spells and abilities your opponents control can't
            // cause their controller to search their library."
            // (Ashiok, Dream Render): "then shuffle" still
            // shuffles; "you may search ... If you do" neither
            // searches nor shuffles (its rulings).
            // "Players can't search libraries." (Leonin Arbiter)
            // likewise, for any library: a search of a graveyard,
            // hand, and/or library still searches the rest (its
            // rulings).
            if (p == ctx.controller
                && !*graveyard
                && more.as_ref().is_none_or(|m| m.library.is_none())
                && self.self_search_banned(p))
                || (!*graveyard && more.as_ref().is_none_or(|m| !m.hand) && self.search_banned(p))
            {
                if *may {
                    ctx.did = false;
                } else if !more.as_ref().is_some_and(|m| m.no_shuffle) {
                    self.shuffle_library(p);
                }
                continue;
            }
            self.search_library(
                ctx,
                p,
                filter,
                *count,
                *to,
                *may,
                *reveal,
                (*graveyard, name.as_deref(), more.as_deref()),
            );
        }
    }

    /// `Effect::ShuffleIntoLibrary` with `permanents`.
    pub(in crate::engine::casting) fn shuffle_all_into_library_effect(
        &mut self,
        ctx: &mut EffectCtx,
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
        for id in ids {
            if self.objects.contains_key(id) {
                self.move_object(id, Zone::Library, true);
            }
        }
        for p in players {
            self.shuffle_library(p);
        }
    }

    /// `Effect::ShuffleIntoLibrary` without `permanents`.
    pub(in crate::engine::casting) fn shuffle_into_library_effect(
        &mut self,
        ctx: &mut EffectCtx,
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
        ctx: &mut EffectCtx,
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

    /// `Effect::PutInLibrary`.
    pub(in crate::engine::casting) fn put_in_library_effect(
        &mut self,
        ctx: &mut EffectCtx,
        what: Recipient,
        place: LibraryPlace,
    ) {
        let ts = self.recipients(ctx, what);
        for t in self.with_merged_siblings(&ctx.targets, ts) {
            let Target::Object(id) = t else {
                continue;
            };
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
                                && self.current_object_from_battlefield(ctx.source) == Some(id))))
            }) {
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
            self.put_in_library(id, place);
        }
    }

    /// `Effect::LookPayLifeEach`.
    pub(in crate::engine::casting) fn look_pay_life_each_effect(
        &mut self,
        ctx: &mut EffectCtx,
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
        ctx: &mut EffectCtx,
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

    /// `Effect::SearchRandomOfDifferent`.
    pub(in crate::engine::casting) fn search_random_of_different_effect(
        &mut self,
        ctx: &mut EffectCtx,
        filter: &ObjFilter,
        n: u8,
    ) {
        // Signal the Clans.
        let p = ctx.controller;
        self.log_event(crate::card::TurnEvent::Searched, p, 1);
        let top_limit = self.search_limit(p);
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
        self.emit(Event::Searched { player: p });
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
        ctx: &mut EffectCtx,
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
        ctx: &mut EffectCtx,
        count: Num,
        who: Recipient,
        looker: Recipient,
    ) {
        // Looking at the top cards keeps their order; the controller
        // knows them where they are.
        let n = self.eval_num(count, ctx) as usize;
        let mut bits = 0u8;
        for t in self.recipients(ctx, looker) {
            if let Target::Player(p) = t {
                bits |= 1 << p.index().min(7);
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
            for id in top {
                self.objects[id].revealed |= bits;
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
                let new = self.move_object(top, Zone::Exile, true);
                let Some(o) = self.objects.get(new) else {
                    break;
                };
                if o.zone != Zone::Exile {
                    continue;
                }
                let c = self.base_characteristics(o);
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
        let holds = ctx
            .created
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
            for e in then {
                self.apply_effect(ctx, e);
            }
        }
    }

    /// `Effect::RevealCard`.
    pub(in crate::engine::casting) fn reveal_card_effect(&mut self, ctx: &mut EffectCtx) {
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
        ctx: &mut EffectCtx,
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
                let c = s.base_characteristics(&s.objects[id]);
                f.matches(id, p, &c, Some(ctx.source), Some(p)) && s.status_ok(f, id)
            })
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
            lib.iter().rev().take(n).copied().collect()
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
                .filter(|id| matches(self, f, *id))
                .collect();
            taken = self.dig_per(p, &ok, *per);
        } else if *all {
            taken = top
                .iter()
                .copied()
                .filter(|id| matches(self, filter.as_ref(), *id))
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
            let also_there = either && top.iter().any(|id| matches(self, also.as_ref(), *id));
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
            let power = |s: &Self, id: ObjId| s.base_characteristics(&s.objects[id]).power;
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
                            && matches(self, f, *id)
                            && bound.is_none_or(|b| used + mv(self, *id) <= b)
                            // "You may cast a spell from among them
                            // without paying its mana cost": one
                            // that can be cast so.
                            && (!*cast || self.exile_castable(p, *id, AltCast::Free))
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
                    Choice::Target(Target::Object(id)) => taken.push(id),
                    _ if also.is_some() => {}
                    _ => break,
                }
            }
        }
        // "Put all land cards revealed this way onto the battlefield
        // tapped and put all creature cards revealed this way into
        // your hand." (Zimone's Experiment): the lands first.
        if let Some(f) = split {
            let (field, hand): (Vec<ObjId>, Vec<ObjId>) = taken
                .iter()
                .copied()
                .partition(|id| matches(self, Some(f), *id));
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
                self.move_object(id, Zone::Hand, false);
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
                        self.move_object(id, Zone::Hand, false);
                    }
                }
            }
        } else if *cast {
            // CR 608.2g: cast from the library as the effect
            // finishes (the last pending is cast first).
            ctx.did = !taken.is_empty();
            let e = self.exile_casts.get_or_insert_with(Box::default);
            for id in taken.iter().rev() {
                e.pending.push((p, *id, AltCast::Free));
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
                let ok = fd.max_mv.is_none_or(|m| mv <= u32::from(m))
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
                    self.move_object(*id, Zone::Hand, false);
                }
            }
        } else if !*back_on_top {
            for id in &taken {
                self.move_object(*id, Zone::Hand, false);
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
        for id in top {
            if taken.contains(&id)
                || !self
                    .objects
                    .get(id)
                    .is_some_and(|o| o.zone == Zone::Library)
            {
                continue;
            }
            if *rest_graveyard {
                self.move_object(id, Zone::Graveyard, false);
            } else if *rest_hand {
                self.move_object(id, Zone::Hand, false);
            } else if *rest_exile {
                self.move_object(id, Zone::Exile, false);
            } else {
                let new = self.move_object(id, Zone::Library, false);
                // The player who looked knows the cards they put on
                // the bottom, and where (not in a random order).
                if !*random
                    && let Some(o) = self.objects.get_mut(new)
                    && o.zone == Zone::Library
                {
                    o.revealed |= 1 << p.index().min(7);
                }
            }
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
                for (i, id) in order.into_iter().enumerate() {
                    lib[len - 1 - i] = id;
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
