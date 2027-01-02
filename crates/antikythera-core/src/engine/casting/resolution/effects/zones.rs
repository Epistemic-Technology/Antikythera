//! Effects that move cards between zones as they resolve: returning to hand
//! or to the battlefield, exiling (and what is exiled "until" or linked to its
//! source), and moving cards out of graveyards.

use super::on_battlefield;
use crate::card::{
    AbilityDef, CounterKind, Effect, Layout, NameSearch, ObjFilter, PerHandExiled, Recipient,
    TargetSpec, ThisWay,
};
use crate::decision::{Choice, DecisionKind};
use crate::engine::casting::EffectCtx;
use crate::ids::{ObjId, PlayerId};
use crate::state::{DelayedTrigger, GameState, ObjKind, StackAbility, Target, Zone};
use smallvec::SmallVec;

impl GameState {
    /// Whether `id`, named by `what`, is where it can be returned to hand from.
    fn returns_from_zone(&self, ctx: &EffectCtx, id: ObjId, what: Recipient) -> bool {
        // "return Psychic Miasma to its owner's hand": the
        // resolving spell itself, from the stack (it then
        // doesn't go to the graveyard, CR 608.2n).
        // "return the exiled card to its owner's hand" (CR
        // 607.2a): a linked card, from exile.
        self.objects.get(id).is_some_and(|o| {
            matches!(o.zone, Zone::Battlefield | Zone::Graveyard)
                // "Return target card you own in exile that has an
                // Adventure to your hand": a target card in exile.
                || (o.zone == Zone::Exile
                    && matches!(
                        what,
                        crate::card::Recipient::ExiledCard
                            | crate::card::Recipient::ExiledWith(_)
                            | crate::card::Recipient::Target(_)
                            // "Then put all cards exiled this
                            // way into their owners' hands."
                            | crate::card::Recipient::ExiledThisWay
                            // "put the exiled card into your hand"
                            // (Ugin, the Ineffable).
                            | crate::card::Recipient::ThoseStillExiled
                    ))
                // "When this creature dies or is put into exile
                // from the battlefield, return it to its owner's
                // hand." (Ashnod's Intervention): the source,
                // followed into exile by its own trigger (CR 400.7e).
                // Another object's ("When enchanted creature dies,
                // return this card to its owner's hand", Angelic
                // Destiny) finds it only in the graveyard (CR 400.7f).
                || (o.zone == Zone::Exile
                    && what == crate::card::Recipient::Source
                    && ctx.trigger_obj == Some(ctx.source)
                    && self.lki.get(&ctx.source).is_some_and(|l| {
                        l.object.zone == Zone::Battlefield && l.moved_to == Some(id)
                    }))
                // "When a spell or ability an opponent controls causes
                // you to discard this card, return it to your hand"
                // (Quagnoth): the card the discard itself put into
                // exile (Leyline of the Void). A later "return this
                // card from your graveyard" (Mangara's Blessing) is a
                // delayed trigger about the card it became.
                || (o.zone == Zone::Exile
                    && matches!(
                        what,
                        crate::card::Recipient::Source
                            | crate::card::Recipient::TriggeringObject
                    )
                    && ctx.trigger_obj == Some(ctx.source)
                    && self.lki.get(&ctx.source).is_some_and(|l| {
                        l.object.zone == Zone::Hand && l.moved_to == Some(id)
                    }))
                // "Put a card exiled with this Saga into its
                // owner's hand": the one chosen from them. "exile that
                // card ... return it to your hand at the beginning of
                // the next end step" (Feather): the card the delayed
                // trigger is about.
                || (o.zone == Zone::Exile
                    && matches!(
                        what,
                        crate::card::Recipient::CreatedObject
                            | crate::card::Recipient::SameObject
                    )
                    && self.linked_exiles.iter().any(|l| l.card == id && l.is_of(ctx.source, ctx.lent)))
                // "Search your library for a card, exile it ...
                // Any opponent may have you put that card into
                // your hand." (Distant Memories): the card this
                // resolution's search exiled.
                || (o.zone == Zone::Exile
                    && what == crate::card::Recipient::CreatedObject
                    && self
                        .this_way
                        .as_ref()
                        .is_some_and(|l| l.searched_exile == Some(id)))
                || (o.zone == Zone::Stack
                    && (id == ctx.source
                        || matches!(
                            what,
                            crate::card::Recipient::Target(_)
                                // "If you lose the flip, return that
                                // spell to its owner's hand." (Krark).
                                | crate::card::Recipient::TriggeringObject
                        ))
                    && o.kind != ObjKind::Ability)
        })
    }

    /// `Effect::ReturnToHand`.
    pub(in crate::engine::casting) fn return_to_hand_effect(
        &mut self,
        ctx: &mut EffectCtx,
        whats: &[Recipient],
    ) {
        if whats == [Recipient::Source] && self.source_left_graveyard(ctx) {
            ctx.nothing_done();
            return;
        }
        // What each part names, before anything moves.
        let mut all: SmallVec<[(Recipient, Target); 2]> = SmallVec::new();
        for &what in whats {
            let ts = self.recipients(ctx, what);
            let mut ts = self.with_merged_siblings(&ctx.targets, ts);
            // "Return ... target card from your graveyard to your hand": not
            // if this resolution has already put that card onto the
            // battlefield, chosen for both targets (Badlands Revival; CR
            // 115.3, 400.7).
            if let Recipient::Target(i) = what
                && let Some(Target::Object(was)) = ctx.targets.get(i)
                && self
                    .lki
                    .get(was)
                    .is_some_and(|l| l.object.zone == Zone::Graveyard)
            {
                ts.retain(|t| {
                    !matches!(*t, Target::Object(id) if self
                        .objects
                        .get(id)
                        .is_some_and(|o| o.zone == Zone::Battlefield))
                });
            }
            all.extend(ts.into_iter().map(|t| (what, t)));
        }
        let together = self.begin_together(all.len());
        let mut returned = 0u32;
        for (what, t) in all {
            let Target::Object(id) = t else {
                continue;
            };
            if self.returns_from_zone(ctx, id, what) {
                // "Return target spell to its owner's hand."
                // (Reprieve): a copy ceases to exist (CR 707.10a);
                // one cast with flashback is exiled instead (CR
                // 702.34a), which `move_object` sees to.
                let o = &self.objects[id];
                if o.zone == Zone::Stack && o.cast.copy() {
                    self.remove_from_game(id);
                    returned += 1;
                    continue;
                }
                self.move_object(id, Zone::Hand, false);
                returned += 1;
            }
        }
        self.end_together(together);
        // "You may return this to its owner's hand. If you do, ..." with
        // it already gone (CR 608.2c).
        if returned == 0 {
            ctx.nothing_done();
        }
        // "Return all cards exiled with Asmodeus to their owner's
        // hand and you lose that much life.": outside a triggered
        // ability, "that much" is the number returned.
        if matches!(whats, [Recipient::ExiledWith(_)])
            && ctx.trigger_obj.is_none()
            && ctx.trigger_player.is_none()
            && ctx.trigger_amount == 0
        {
            ctx.trigger_amount = returned;
        }
    }

    /// `Effect::GraveyardKeep`.
    pub(in crate::engine::casting) fn graveyard_keep_effect(
        &mut self,
        ctx: &EffectCtx,
        who: Recipient,
        n: u8,
    ) {
        let n = usize::from(n);
        for t in self.recipients(ctx, who) {
            let Target::Player(q) = t else {
                continue;
            };
            let mut rest = self.player(q).graveyard.clone();
            if rest.len() <= n {
                continue;
            }
            for _ in 0..n {
                let options: Vec<Choice> = rest
                    .iter()
                    .map(|id| Choice::Discard {
                        card: *id,
                        def: self.objects[*id].def,
                    })
                    .collect();
                let k = self.choose_mid(q, DecisionKind::ChooseCard, options.clone());
                if let Choice::Discard { card, .. } = options[k] {
                    rest.retain(|c| *c != card);
                }
            }
            for id in rest {
                if self
                    .objects
                    .get(id)
                    .is_some_and(|o| o.zone == Zone::Graveyard)
                {
                    self.move_object(id, Zone::Exile, true);
                }
            }
        }
    }

    /// `Effect::ExileGraveyard`.
    pub(in crate::engine::casting) fn exile_graveyard_effect(
        &mut self,
        ctx: &EffectCtx,
        who: Recipient,
        filter: Option<&ObjFilter>,
        hand: bool,
    ) {
        for t in self.recipients(ctx, who) {
            if let Target::Player(p) = t {
                let mut cards = self.player(p).graveyard.clone();
                // Identity Crisis: the hand's cards too, all
                // exiled at once (CR 610.2 doesn't order them).
                if hand {
                    cards.extend(self.player(p).hand.iter().copied());
                }
                if let Some(f) = filter {
                    cards.retain(|id| {
                        let o = &self.objects[*id];
                        let c = self.zone_characteristics(*id, o);
                        f.matches(*id, o.owner, &c, Some(ctx.source), Some(ctx.controller))
                            // "that were put there from the
                            // battlefield this turn" (Cry of the
                            // Carnarium).
                            && self.status_ok(f, *id)
                    });
                }
                for id in cards {
                    self.move_object(id, Zone::Exile, true);
                }
            }
        }
    }

    /// `Effect::BattlefieldAndGraveyards`.
    pub(in crate::engine::casting) fn battlefield_and_graveyards_effect(
        &mut self,
        ctx: &EffectCtx,
        group: u16,
        to_hand: bool,
    ) {
        let mut all: SmallVec<[Target; 2]> = SmallVec::new();
        self.group_into(ctx, group, &mut all);
        let mut ids: Vec<ObjId> = all
            .into_iter()
            .filter_map(|t| match t {
                Target::Object(id) => Some(id),
                Target::Player(_) => None,
            })
            .collect();
        let f = self.pool.filter(group);
        for p in &self.players {
            for id in &p.graveyard {
                let o = &self.objects[*id];
                let c = self.zone_characteristics(*id, o);
                // The mana value is game state (`status_ok`).
                if f.matches(*id, o.owner, &c, Some(ctx.source), Some(ctx.controller))
                    && self.status_ok(f, *id)
                {
                    ids.push(*id);
                }
            }
        }
        let to = if to_hand { Zone::Hand } else { Zone::Exile };
        for id in ids {
            if self.objects.contains_key(id) {
                self.move_object(id, to, true);
            }
        }
    }

    /// `Effect::ExileAllGraveyards`.
    pub(in crate::engine::casting) fn exile_all_graveyards_effect(&mut self) {
        let cards: Vec<ObjId> = self
            .players
            .iter()
            .flat_map(|p| p.graveyard.iter().copied())
            .collect();
        for id in cards {
            self.move_object(id, Zone::Exile, true);
        }
    }

    /// `Effect::EachPutsFromGraveyard`.
    pub(in crate::engine::casting) fn each_puts_from_graveyard_effect(
        &mut self,
        ctx: &EffectCtx,
        who: Recipient,
        filter: &ObjFilter,
        count: u32,
    ) {
        let mut chosen: SmallVec<[(ObjId, PlayerId); 2]> = SmallVec::new();
        for t in self.recipients(ctx, who) {
            let Target::Player(p) = t else {
                continue;
            };
            for _ in 0..count {
                let options: Vec<Choice> = self
                    .player(p)
                    .graveyard
                    .iter()
                    .copied()
                    .filter(|id| {
                        let c = self.zone_characteristics(*id, &self.objects[*id]);
                        !chosen.iter().any(|(x, _)| x == id)
                            && filter.matches(*id, p, &c, Some(ctx.source), Some(p))
                            && self.status_ok(filter, *id)
                    })
                    .map(|id| Choice::Discard {
                        card: id,
                        def: self.objects[id].def,
                    })
                    .collect();
                if options.is_empty() {
                    break;
                }
                let k = self.choose_mid(p, DecisionKind::ChooseCard, options.clone());
                if let Choice::Discard { card, .. } = options[k] {
                    chosen.push((card, p));
                }
            }
        }
        self.entering.extend(chosen.iter().map(|(id, _)| *id));
        for (id, p) in chosen {
            if self
                .objects
                .get(id)
                .is_some_and(|o| o.zone == Zone::Graveyard)
            {
                self.put_onto_battlefield(id, p);
            }
        }
    }

    /// `Effect::ThosePlayersPutExiled`.
    pub(in crate::engine::casting) fn those_players_put_exiled_effect(
        &mut self,
        ctx: &EffectCtx,
        verb: ThisWay,
        filter: &ObjFilter,
    ) {
        let mut players: SmallVec<[PlayerId; 4]> = SmallVec::new();
        let mut exiled: Vec<ObjId> = Vec::new();
        if let Some(log) = self.this_way.as_ref() {
            for m in &log.moved {
                if m.is(verb)
                    && self.moved_matches(ctx, m, filter)
                    && let Some(p) = self.lki.get(&m.old).map(|l| l.object.controller)
                    && !players.contains(&p)
                {
                    players.push(p);
                }
                if m.from == Zone::Library && m.to == Zone::Exile {
                    exiled.push(m.new);
                }
            }
        }
        // CR 608.2c: one instruction, so they enter at once
        // (`held_enters`).
        for id in exiled {
            let Some(o) = self.objects.get(id) else {
                continue;
            };
            if o.zone != Zone::Exile || o.exiled_face_down() {
                continue;
            }
            let owner = o.owner;
            self.put_onto_battlefield_with(id, owner, crate::engine::replace::Enter::default());
        }
        for p in players {
            self.shuffle_library(p);
        }
    }

    /// `looker` searches `p`'s hand, and so looks at every card in it (CR
    /// 701.23a), also while something keeps them from searching libraries.
    fn look_through_hand(&mut self, looker: PlayerId, p: PlayerId) {
        let bit = 1 << looker.index().min(7);
        for i in 0..self.player(p).hand.len() {
            let id = self.player(p).hand[i];
            self.objects[id].revealed |= bit;
        }
    }

    /// `Effect::ExileSameName` with a `player`.
    pub(in crate::engine::casting) fn exile_same_name_from_player_effect(
        &mut self,
        ctx: &EffectCtx,
        what: Recipient,
        who: Recipient,
        library: bool,
    ) {
        // "Search that player's graveyard, hand, and library for all
        // cards with the same name as that card and exile them. Then
        // that player shuffles." (Shimian Specter); "For each card
        // exiled this way, search that player's library ..." (Haunting
        // Echoes): one player's zones, every name among `what` as it
        // last existed (CR 608.2h), one shuffle even with no name.
        let mut names: Vec<crate::card::NameId> = Vec::new();
        for t in self.recipients(ctx, what) {
            let Target::Object(id) = t else {
                continue;
            };
            if self.objects.contains_key(id) || self.lki.contains_key(&id) {
                let name = self.current_name(id);
                if !names.contains(&name) {
                    names.push(name);
                }
            }
        }
        // "For each card exiled this way, search ...": with none
        // exiled, no search (Reap Intellect's ruling), but "Then that
        // player shuffles" is an instruction of its own (CR 608.2c).
        let search = !(names.is_empty() && what == Recipient::ExiledThisWay);
        for t in self.recipients(ctx, who) {
            let Target::Player(p) = t else {
                continue;
            };
            if !search {
                self.shuffle_library(p);
                continue;
            }
            self.note_search(ctx.controller, p);
            if !library {
                self.look_through_hand(ctx.controller, p);
            }
            let top_limit = self.search_cap(ctx.controller, p);
            let ps = self.player(p);
            let none: &[ObjId] = &[];
            let (graveyard, hand) = if library {
                (none, none)
            } else {
                (&ps.graveyard[..], &ps.hand[..])
            };
            let cards: Vec<ObjId> = graveyard
                .iter()
                .chain(hand.iter())
                .chain(ps.library.iter().rev().take(top_limit))
                .copied()
                .filter(|c| {
                    let own = self.pool.def_name(self.objects[*c].def);
                    names.iter().any(|n| self.pool.shares_name(*n, own))
                })
                .collect();
            let cards = self.find_all(ctx.controller, cards);
            for c in cards {
                self.move_object(c, Zone::Exile, true);
            }
            self.shuffle_library(p);
        }
    }

    /// `Effect::ExileSameName` without a `player`.
    pub(in crate::engine::casting) fn exile_same_name_effect(
        &mut self,
        ctx: &EffectCtx,
        effect: &Effect,
    ) {
        let Effect::ExileSameName {
            what,
            any,
            draw,
            hand_graveyard,
            hand,
            card,
            ..
        } = effect
        else {
            unreachable!("not `Effect::ExileSameName`")
        };
        // "Exile target creature. Search its controller's graveyard, ...
        // for cards with the same name as that creature": the permanent as
        // it last existed (CR 608.2h), not the card it became, which
        // `recipients` would find.
        let named: SmallVec<[Target; 2]> = match *what {
            Recipient::Target(i) if ctx.legal.get(i).copied().unwrap_or(false) => {
                ctx.targets.get(i).copied().into_iter().collect()
            }
            r => self.recipients(ctx, r),
        };
        // "Exile that card. Delirium — If ..., search that
        // player's graveyard, hand, and library for any number of
        // cards with the same name as the exiled card ... Then
        // that player shuffles." (Pick the Brain) with no card
        // exiled: the target player's library is still searched,
        // finding nothing, and shuffled (ruling).
        if named.is_empty()
            && !*hand_graveyard
            && !*hand
            && let Some(p) = ctx.targets.iter().enumerate().find_map(|(i, t)| match t {
                Target::Player(p) if ctx.legal.get(i).copied().unwrap_or(true) => Some(*p),
                _ => None,
            })
        {
            self.shuffle_library(p);
        }
        for t in named {
            let Target::Object(id) = t else {
                continue;
            };
            // As it last existed (CR 608.2h): a countered spell or
            // an exiled permanent has moved since.
            let Some(owner_ctl) = self
                .objects
                .get(id)
                .map(|o| o.controller)
                .or_else(|| self.lki.get(&id).map(|l| l.object.controller))
            else {
                continue;
            };
            // "with the same name as that card" (Deicide): the card it is
            // now.
            let now = self.current_object(id).filter(|_| *card);
            let name = self.current_name(now.unwrap_or(id));
            // Legion's End: the hand revealed, the library left;
            // Hour of Glory: the hand alone.
            if *hand_graveyard || *hand {
                self.reveal_hand(owner_ctl);
            }
            let top_limit = if *hand_graveyard || *hand {
                0
            } else {
                self.note_search(ctx.controller, owner_ctl);
                self.look_through_hand(ctx.controller, owner_ctl);
                self.search_cap(ctx.controller, owner_ctl)
            };
            let ps = self.player(owner_ctl);
            let graveyard: &[ObjId] = if *hand { &[] } else { &ps.graveyard };
            let mut cards: Vec<ObjId> = graveyard
                .iter()
                .chain(ps.hand.iter())
                .chain(ps.library.iter().rev().take(top_limit))
                .copied()
                .filter(|c| {
                    let own = self.pool.def_name(self.objects[*c].def);
                    self.pool.shares_name(own, name)
                })
                .collect();
            // "any number of cards with the same name" (The End,
            // Pick the Brain): the searcher may find fewer (CR
            // 701.19b).
            if *any {
                cards = self.find_some(ctx.controller, cards, usize::MAX);
            } else if !*hand_graveyard && !*hand {
                cards = self.find_all(ctx.controller, cards);
            }
            let mut from_hand = 0u32;
            for c in cards {
                from_hand += u32::from(self.objects[c].zone == Zone::Hand);
                self.move_object(c, Zone::Exile, true);
            }
            if *hand_graveyard || *hand {
                continue;
            }
            self.shuffle_library(owner_ctl);
            // "That player shuffles, then draws a card for each card
            // exiled from their hand this way." (The End)
            if *draw {
                self.set_acting(Some(owner_ctl));
                self.draw_n(owner_ctl, from_hand);
                self.set_acting(None);
            }
        }
    }

    /// `Effect::ExileChosenName`.
    pub(in crate::engine::casting) fn exile_chosen_name_effect(
        &mut self,
        ctx: &EffectCtx,
        who: Recipient,
        limit: NameSearch,
        per_hand: Option<PerHandExiled>,
    ) {
        let Some(def) = self.resolution_chosen(ctx).card_ref() else {
            return;
        };
        let cap = match limit {
            crate::card::NameSearch::UpTo(n) => usize::from(n),
            _ => usize::MAX,
        };
        for t in self.recipients(ctx, who) {
            let Target::Player(p) = t else {
                continue;
            };
            self.note_search(ctx.controller, p);
            self.look_through_hand(ctx.controller, p);
            let top_limit = self.search_cap(ctx.controller, p);
            let ps = self.player(p);
            let mut cards: Vec<ObjId> = ps
                .hand
                .iter()
                .chain(ps.library.iter().rev().take(top_limit))
                .chain(ps.graveyard.iter())
                .copied()
                .filter(|c| self.pool.defs_share_name(self.objects[*c].def, def))
                .collect();
            // "up to four cards with that name" (Unmoored Ego):
            // which, and how many, the searcher chooses (CR
            // 701.19b); "all" finds every one in the graveyard.
            if limit == crate::card::NameSearch::All {
                cards = self.find_all(ctx.controller, cards);
            } else {
                cards = self.find_some(ctx.controller, cards, cap);
            }
            let mut from_hand = 0u32;
            for c in cards {
                from_hand += u32::from(self.objects[c].zone == Zone::Hand);
                self.move_object(c, Zone::Exile, true);
            }
            self.shuffle_library(p);
            // "That player shuffles, then draws a card for each card
            // exiled from their hand this way."
            match per_hand {
                Some(crate::card::PerHandExiled::Draw) => {
                    self.set_acting(Some(p));
                    self.draw_n(p, from_hand);
                    self.set_acting(None);
                }
                Some(crate::card::PerHandExiled::Create(token)) => {
                    let taker = self.token_taker(p);
                    for (def, k) in self.tokens_to_create(taker, token, from_hand) {
                        for _ in 0..k {
                            self.create_token_with(def, taker, false);
                        }
                    }
                }
                None => {}
            }
        }
    }

    /// `Effect::PutInGraveyard`.
    pub(in crate::engine::casting) fn put_in_graveyard_effect(
        &mut self,
        ctx: &EffectCtx,
        what: Recipient,
    ) {
        // "Put target creature card with mana value X exiled with this
        // creature into its owner's graveyard", "Put each card exiled
        // with this artifact into its owner's graveyard" (CR 400.3):
        // cards in exile.
        let ts = self.recipients(ctx, what);
        let together = self.begin_together(ts.len());
        for t in ts {
            let Target::Object(id) = t else {
                continue;
            };
            if self.objects.get(id).is_some_and(|o| o.zone == Zone::Exile) {
                self.move_object(id, Zone::Graveyard, false);
            }
        }
        self.end_together(together);
    }

    /// `Effect::ReorderGraveyard`.
    pub(in crate::engine::casting) fn reorder_graveyard_effect(&mut self, ctx: &EffectCtx) {
        // Fossil Find: the first card chosen ends on top.
        let p = ctx.controller;
        let mut left: Vec<ObjId> = self.player(p).graveyard.iter().rev().copied().collect();
        let mut order: Vec<ObjId> = Vec::new();
        while left.len() > 1 {
            let options: Vec<Choice> = left
                .iter()
                .map(|id| Choice::Target(Target::Object(*id)))
                .collect();
            let k = self.choose_mid(p, DecisionKind::ChooseCard, options);
            order.push(left.remove(k.min(left.len() - 1)));
        }
        order.extend(left);
        order.reverse();
        self.player_mut(p).graveyard = order;
        self.cbump();
    }

    /// `Effect::RandomGraveyardCard`.
    pub(in crate::engine::casting) fn random_graveyard_card_effect(&mut self, ctx: &mut EffectCtx) {
        // Deadbridge Chant: a card at random from the graveyard, onto
        // the battlefield if it's a creature card, else into the hand.
        let you = ctx.controller;
        let n = self.player(you).graveyard.len();
        ctx.created = None;
        if n == 0 {
            return;
        }
        let k = rand::Rng::random_range(&mut self.rng, 0..n);
        let id = self.player(you).graveyard[k];
        let creature = self.base_characteristics(&self.objects[id]).is_creature();
        ctx.created = Some(if creature {
            self.put_onto_battlefield(id, you)
        } else {
            self.move_object(id, Zone::Hand, false)
        });
    }

    /// `Effect::Champion`.
    pub(in crate::engine::casting) fn champion_effect(
        &mut self,
        ctx: &EffectCtx,
        filter: &ObjFilter,
    ) {
        // CR 702.55a: "exile it haunting target creature": the card,
        // still in its owner's graveyard, is exiled; its "When the
        // creature it haunts dies" ability watches that creature from
        // exile (702.55c).
        // CR 702.72a: another permanent of its controller's matching the
        // filter is exiled (the first option; declining sacrifices the
        // source). CR 118.12a: that may be done though the source has left
        // the battlefield; its return ability has then resolved already, so
        // the card stays exiled, and no "championed with this" triggers.
        let p = ctx.controller;
        let me = ctx.source;
        let here = self
            .objects
            .get(me)
            .is_some_and(|o| o.zone == Zone::Battlefield);
        let cands: Vec<ObjId> = self
            .permanents_of(p)
            .filter(|id| {
                *id != me
                    && self
                        .characteristics(*id)
                        .is_some_and(|c| filter.matches(*id, p, &c, Some(me), Some(p)))
            })
            .collect();
        let mut options: Vec<Choice> = cands.iter().map(|id| Choice::Sacrifice(*id)).collect();
        options.push(Choice::Done);
        let k = self.choose_mid(p, DecisionKind::ChooseCard, options.clone());
        if let Choice::Sacrifice(id) = options[k] {
            let new = self.move_object(id, Zone::Exile, true);
            if here && self.objects.get(new).is_some_and(|o| o.zone == Zone::Exile) {
                self.link_exile(me, new, false);
                // "When a Faerie is championed with this creature,
                // ..." (Mistbind Clique).
                // An ability of the permanent as it is now, controlled by
                // whoever controls it now (CR 603.3a): not `p`, if it was
                // stolen in response, nor one it has lost.
                let (def, by) = (self.objects[me].def, self.objects[me].controller);
                let abilities = self
                    .characteristics(me)
                    .map(|c| c.abilities)
                    .unwrap_or_default();
                for a in &abilities {
                    if let AbilityDef::Triggered(t) = self.pool.ability(*a)
                        && t.trigger == crate::card::TriggerSpec::Championed
                    {
                        self.queue_builtin(by, *a, me, def);
                    }
                }
            }
        } else if here && self.objects[me].controller == p {
            // CR 701.21a: a permanent another player controls now can't be
            // sacrificed.
            self.sacrifice(me);
        }
    }

    /// `Effect::ExileHaunting`.
    pub(in crate::engine::casting) fn exile_haunting_effect(&mut self, ctx: &EffectCtx) {
        let Some(card) = self
            .source_now(ctx)
            .filter(|id| self.objects[*id].zone == Zone::Graveyard)
        else {
            return;
        };
        let Some(Target::Object(creature)) = self
            .recipients(ctx, crate::card::Recipient::Target(0))
            .first()
            .copied()
        else {
            return;
        };
        let (def, owner) = (self.objects[card].def, self.objects[card].owner);
        let new = self.move_object(card, Zone::Exile, true);
        if let Some(ability) = self.pool.get(def).haunted
            && self.objects.get(new).is_some_and(|o| o.zone == Zone::Exile)
        {
            self.delayed_triggers.push(DelayedTrigger {
                controller: owner,
                ability: StackAbility {
                    ability,
                    source: new,
                    def,
                    trigger_obj: Some(creature),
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
    }

    /// `Effect::Exile`.
    pub(in crate::engine::casting) fn exile_effect(
        &mut self,
        ctx: &mut EffectCtx,
        whats: &[Recipient],
    ) {
        // "Cast the copies if able .... Exile Spelltwine.": still on the
        // stack while they are cast, it is exiled after.
        if whats == [Recipient::Source]
            && self.stack.last() == Some(&ctx.source)
            && let Some(e) = self.exile_casts.as_mut()
            && !e.pending.is_empty()
        {
            e.then_exile = true;
            return;
        }
        // What each part names, before anything moves.
        let mut all: SmallVec<[(Recipient, Target); 2]> = SmallVec::new();
        for &what in whats {
            // CR 712.21c, 730.3: "exile it" of a melded or merged permanent
            // that died exiles each of the cards it was.
            let ts = self.recipients(ctx, what);
            let ts = self.with_merged_siblings(&ctx.targets, ts);
            all.extend(ts.into_iter().map(|t| (what, t)));
        }
        // "Whenever another creature you control dies, exile this, then
        // return her ..." (Liliana, Heretical Healer) with her gone: "if
        // you do" sees nothing done, and the return doesn't find her.
        if whats == [Recipient::Source] && ctx.source_left && all.is_empty() {
            ctx.nothing_done();
            return;
        }
        let mut any = false;
        let together = self.begin_together(all.len());
        // The cards of each such permanent, the one found first: what comes
        // after ("return it to the battlefield") finds them all again.
        let parts = self.merged_parts(&ctx.targets, all.iter().map(|(_, t)| *t));
        for (what, t) in all {
            // A permanent, or a card in a graveyard ("exile target
            // card from a graveyard").
            // "Exile Flood of Recollection.": the resolving spell
            // itself, instead of its graveyard.
            let id = on_battlefield(self, t).or_else(|| match t {
                Target::Object(id)
                    if self.objects.get(id).is_some_and(|o| {
                        o.zone == Zone::Graveyard
                            || (o.zone == Zone::Stack && id == ctx.source)
                            // "Exile target spell." (Aven
                            // Interrupter): a spell, not an ability;
                            // "Exile any number of target spells."
                            // (Mindbreak Trap) too.
                            || (o.zone == Zone::Stack
                                && o.ability.is_none()
                                && matches!(
                                    what,
                                    Recipient::Target(_)
                                        | Recipient::Targets(..)
                                        // "Exile all other spells."
                                        // (Summary Dismissal).
                                        | Recipient::OtherSpells
                                ))
                            // "Look at the top card of your library.
                            // You may exile that card." (Puresight
                            // Merrow): the card looked at.
                            || (o.zone == Zone::Library
                                && matches!(what, Recipient::CreatedObject))
                    }) =>
                {
                    Some(id)
                }
                _ => None,
            });
            // CR 707.10a: a copy of a spell ceases to exist off
            // the stack.
            if let Some(id) = id
                && self.objects[id].zone == Zone::Stack
                && self.objects[id].cast.copy()
            {
                self.remove_from_game(id);
                any = true;
                continue;
            }
            // CR 406.7: a card already in exile ("whenever you sacrifice
            // another creature, exile it" under Rest in Peace) doesn't
            // change zones, but it has just been exiled, by this.
            if id.is_none()
                && what == Recipient::TriggeringObject
                && let Target::Object(card) = t
                && self.is_in(card, Zone::Exile)
            {
                self.linked_exiles.retain(|l| l.card != card);
                if let Some(src) = self.linking {
                    self.link_exile(src, card, false);
                }
                ctx.created = Some(card);
                any = true;
                continue;
            }
            if let Some(id) = id {
                let new = self.move_object(id, Zone::Exile, true);
                ctx.created = Some(new);
                any = true;
                // "Exile it, then return up to two target ... cards from
                // your graveyard" (Celestial Gatekeeper) with itself among
                // the targets: the card in exile isn't the card targeted
                // (its ruling, CR 400.7).
                if what == Recipient::Source {
                    for (i, t) in ctx.targets.iter().enumerate() {
                        if *t == Target::Object(id)
                            && let Some(l) = ctx.legal.get_mut(i)
                        {
                            *l = false;
                        }
                    }
                }
            }
        }
        self.end_together(together);
        for (top, siblings) in parts {
            ctx.created = self.exiled_merged_cards(top, &siblings).or(ctx.created);
        }
        // "You may exile it. If you do, ..." (Arena Rector) with the card
        // gone from the graveyard, or "exile up to one target ... If you
        // do, ..." (Thief of Existence) with no target: nothing was exiled
        // (CR 608.2c).
        if !any {
            ctx.nothing_done();
        }
    }

    /// `Effect::ExileUntilHost`.
    pub(in crate::engine::casting) fn exile_until_host_effect(
        &mut self,
        ctx: &mut EffectCtx,
        what: Recipient,
        host: Recipient,
    ) {
        let Some(h) = self
            .recipients(ctx, host)
            .into_iter()
            .find_map(|t| on_battlefield(self, t))
        else {
            return;
        };
        for t in self.recipients(ctx, what) {
            if let Some(id) = on_battlefield(self, t) {
                let new = self.move_object(id, Zone::Exile, true);
                ctx.created = Some(new);
                // Exiled with the ability's source (CR 607.2a),
                // returning as the host leaves.
                if self.objects.get(new).is_some_and(|o| o.zone == Zone::Exile) {
                    let mut cards = self.merged_siblings(&[], new);
                    cards.push(new);
                    for c in cards {
                        self.link_exile(ctx.source, c, false);
                        if let Some(l) = self.linked_exiles.iter_mut().rfind(|l| l.card == c) {
                            l.host = Some(h);
                        }
                    }
                }
            }
        }
    }

    /// `Effect::ExileLinked`.
    pub(in crate::engine::casting) fn exile_linked_effect(
        &mut self,
        ctx: &mut EffectCtx,
        whats: &[Recipient],
        until: bool,
    ) {
        // CR 610.3b: "until this leaves the battlefield" after it
        // already has: nothing is exiled.
        if until && !self.not_left(ctx.source) {
            return;
        }
        // CR 610.3: they are exiled at once. When the source is one of
        // them (Aligned Hedron Network as a 5/5 creature) it has left only
        // once all are exiled, and all return then (`end_untils`), itself
        // too when it is the only one.
        let mut ts: SmallVec<[Target; 2]> = SmallVec::new();
        for &what in whats {
            ts.extend(self.recipients(ctx, what));
        }
        let itself = until && ts.contains(&Target::Object(ctx.source));
        let together = self.begin_together(if itself { 2 } else { ts.len() });
        for t in ts {
            // A permanent, or (not "until") a card in a graveyard:
            // "Exile target creature card from your graveyard",
            // linked to a Saga's later chapters (The Cloning of
            // Shredder).
            let card = match t {
                Target::Object(id)
                    if !until
                        && self
                            .objects
                            .get(id)
                            .is_some_and(|o| o.zone == Zone::Graveyard) =>
                {
                    Some(id)
                }
                _ => None,
            };
            if let Some(id) = on_battlefield(self, t).or(card) {
                let new = self.move_object(id, Zone::Exile, true);
                ctx.created = Some(new);
                if self.objects.get(new).is_some_and(|o| o.zone == Zone::Exile) {
                    self.link_exile(ctx.source, new, until);
                    for c in self.merged_siblings(&[], new) {
                        self.link_exile(ctx.source, c, until);
                    }
                }
            }
        }
        self.end_together(together);
    }

    /// `Effect::ReturnToBattlefield`.
    #[allow(clippy::too_many_lines)]
    pub(in crate::engine::casting) fn return_to_battlefield_effect(
        &mut self,
        ctx: &mut EffectCtx,
        effect: &Effect,
    ) {
        let Effect::ReturnToBattlefield {
            what,
            counters,
            tapped,
            under_you,
            under_opponent,
            attached,
            more,
            if_creature,
            transformed,
        } = effect
        else {
            unreachable!("not `Effect::ReturnToBattlefield`")
        };
        if *what == crate::card::Recipient::Source
            && (self.source_left_graveyard(ctx)
                // It left before the ability resolved, and not by what the
                // ability has done since.
                || (ctx.source_left && self.recipients(ctx, *what).is_empty()))
        {
            ctx.nothing_done();
            return;
        }
        // CR 303.4f: "attached to that creature": the host must
        // still be on the battlefield. With none, an Aura stays
        // where it is (CR 303.4g) and anything else (an Equipment,
        // One Last Job) enters unattached (CR 301.5c).
        let mut hostless = false;
        // "return it to the battlefield transformed under your
        // control attached to target opponent" (Radiant Grace,
        // Accursed Witch): an Aura with "Enchant player" (CR
        // 303.4f, 702.5).
        let mut host_player = None;
        let host = match attached {
            Some(r) => {
                host_player = self.recipients(ctx, *r).into_iter().find_map(|t| match t {
                    Target::Player(p) if self.player(p).lost.is_none() => Some(p),
                    _ => None,
                });
                // "When enchanted creature dies, return that card
                // to the battlefield ... Return this card to the
                // battlefield attached to that creature at the
                // beginning of the next end step" (Gift of
                // Immortality): the permanent the returned card
                // became.
                let h = self.recipients(ctx, *r).into_iter().find_map(|t| {
                    on_battlefield(self, t).or_else(|| match t {
                        Target::Object(id) if !self.objects.contains_key(id) => self
                            .current_object(id)
                            .filter(|n| self.objects[*n].zone == Zone::Battlefield),
                        _ => None,
                    })
                });
                hostless = h.is_none() && host_player.is_none();
                h
            }
            None => None,
        };
        // "When this dies, return it ... at the beginning of the
        // next end step": a card that has left the graveyard (or
        // exile) since is a new object the ability can't find (CR
        // 400.7); "exile this, then return it" finds the exiled
        // card.
        let found: SmallVec<[Target; 2]> = if *what == crate::card::Recipient::Source {
            self.current_object_from_battlefield(ctx.source)
                // "When this dies, you may exile it ... If you do,
                // return this card to the battlefield" (Lamplight
                // Phoenix): the card this resolution just exiled.
                .or_else(|| {
                    ctx.created
                        .filter(|c| self.current_object(ctx.source) == Some(*c))
                })
                .filter(|c| !self.missed_graveyard(ctx.source, *c))
                .map(Target::Object)
                .into_iter()
                .collect()
        } else {
            self.recipients(ctx, *what)
        };
        // CR 730.3: with the other cards of a merged permanent it
        // was, each a permanent of its own.
        let found = self.with_merged_siblings(&ctx.targets, found);
        // "Put all creature cards exiled with Gisa onto the
        // battlefield under your control. They gain decayed.": the
        // permanents they became are the group (CR 400.7).
        let group = matches!(what, crate::card::Recipient::ExiledWith(_));
        let mut entered: Vec<ObjId> = Vec::new();
        let mut any = false;
        for t in &found {
            if let Target::Object(id) = t {
                let now = if self.objects.contains_key(*id) {
                    Some(*id)
                } else {
                    self.current_object(*id)
                };
                self.entering.extend(now);
            }
        }
        for t in found {
            let Target::Object(id) = t else {
                continue;
            };
            // "Exile two target creatures you control, then return
            // those cards": each target the resolution has moved
            // is found as the card it became (CR 400.7); the
            // targets were legal as it began.
            let id = if self.objects.contains_key(id) {
                id
            } else {
                match self.current_object(id) {
                    Some(c) => c,
                    None => continue,
                }
            };
            let Some(o) = self.objects.get(id) else {
                continue;
            };
            if !matches!(o.zone, Zone::Exile | Zone::Graveyard) {
                continue;
            }
            let controller = if *under_you {
                ctx.controller
            } else if *under_opponent {
                self.next_player(ctx.controller)
            } else {
                o.owner
            };
            // CR 712.14a: "return it to the battlefield
            // transformed": a double-faced card, modal or not, enters
            // back face up; any other card stays where it is.
            let was = o.def;
            if *transformed {
                let d = self.pool.get(o.card);
                // "return it to the battlefield flipped" (Homura,
                // Human Ascendant; CR 710): a flip card enters with
                // its flipped half's characteristics.
                let back = if d.layout == Layout::Flip {
                    d.faces.first().copied()
                } else {
                    self.pool.permanent_back(o.card)
                };
                let Some(back) = back.filter(|_| o.kind == ObjKind::Card) else {
                    continue;
                };
                if d.layout == Layout::Flip {
                    self.face_status_mut(id).flipped = true;
                }
                self.objects[id].def = back;
            }
            // CR 303.4g: an Aura that can't legally enchant the host stays
            // where it is; one returned transformed is judged by its back
            // face (Strangling Grasp).
            let enchant = self.pool.get(self.objects[id].def).enchant();
            let stays = match (host, enchant) {
                (Some(h), Some(spec)) => !self.could_enchant(id, spec, h, controller),
                (Some(h), None) => !self.is_legal_attachment(TargetSpec::Creature, h),
                (None, spec) => hostless && spec.is_some(),
            };
            if stays {
                if *transformed {
                    self.front_face_again(id, was);
                }
                continue;
            }
            // "If it enters as a creature" (Teferi's Time Twist):
            // judged as it would exist on the battlefield (CR
            // 614.12), an artifact under March of the Machines
            // too; likewise "if it's a planeswalker".
            let entering =
                if_creature.then(|| crate::layers::compute_entering(self, id, controller));
            let with = entering
                .as_ref()
                .is_none_or(crate::state::Characteristics::is_creature);
            let walker = entering
                .as_ref()
                .is_none_or(crate::state::Characteristics::is_planeswalker);
            // "with one fewer revival counter on it": the source's
            // as it last existed on the battlefield, less one.
            let counters = match counters {
                Some((k, crate::card::RETURN_ONE_FEWER)) => {
                    let had = self
                        .lki
                        .get(&ctx.source)
                        .map_or(0, |l| l.object.counters(*k));
                    (had > 1).then(|| (*k, had - 1))
                }
                // "with X additional +1/+1 counters on it".
                Some((k, crate::card::RETURN_X)) => (ctx.x > 0).then_some((*k, ctx.x)),
                c => *c,
            };
            // Attached by this effect when it names a host.
            self.aura_hosted = attached.is_some();
            let new = self.put_onto_battlefield_with(
                id,
                controller,
                crate::engine::replace::Enter {
                    tapped: *tapped,
                    counters: counters.filter(|_| with),
                    // With `if_creature`, "and an additional
                    // loyalty counter on it if it's a planeswalker"
                    // (Semester's End): only on a planeswalker card.
                    more: std::array::from_fn(|i| more.filter(|_| i == 0 && walker)),
                    ..crate::engine::replace::Enter::default()
                },
            );
            // Stopped (Grafdigger's Cage), it is still the card it was: a
            // back face or flipped half is only a permanent's (CR 710.2,
            // 712.8a).
            if *transformed && new == id {
                self.front_face_again(id, was);
            }
            let player = host_player.filter(|_| {
                self.objects
                    .get(new)
                    .is_some_and(|o| self.pool.get(o.def).enchant() == Some(TargetSpec::Player))
            });
            let host = host.map(Target::Object);
            self.enchant_as_entered(new, host.or(player.map(Target::Player)));
            ctx.created = Some(new);
            // One that can't enter stays where it is (CR 303.4g, 614.17),
            // and one another effect sends elsewhere isn't returned
            // (Containment Priest).
            any |= self
                .objects
                .get(new)
                .is_some_and(|o| new != id && o.zone == Zone::Battlefield);
            if group {
                entered.push(new);
            }
        }
        // "You may return target Equipment card ... to the battlefield. If
        // you do, ...": nothing was returned (CR 608.2c).
        if !any {
            ctx.nothing_done();
        }
        if group && let Some(log) = self.this_way.as_mut() {
            log.group = entered;
        }
    }

    /// The card `id`, turned to its back face or flipped half to enter that
    /// way, didn't: it is `was` again.
    fn front_face_again(&mut self, id: ObjId, was: crate::card::CardRef) {
        if let Some(o) = self.objects.get_mut(id) {
            o.def = was;
        }
        self.face_statuses.retain(|s| s.obj != id);
    }

    /// `Effect::FlickerWith`.
    pub(in crate::engine::casting) fn flicker_with_effect(
        &mut self,
        ctx: &mut EffectCtx,
        also: &ObjFilter,
    ) {
        let p = ctx.controller;
        let mut go: Vec<ObjId> = Vec::new();
        if let Some(id) = self.source_permanent(ctx) {
            go.push(id);
        }
        let mut options: Vec<Choice> = self
            .battlefield
            .iter()
            .copied()
            .filter(|id| {
                !go.contains(id)
                    && self
                        .characteristics(*id)
                        .is_some_and(|c| also.matches(*id, p, &c, Some(ctx.source), Some(p)))
                    && self.status_ok(also, *id)
                    && self.combat_with_ok(also.combat_with, Some(ctx.source), *id)
            })
            .map(|id| Choice::Target(Target::Object(id)))
            .collect();
        if !options.is_empty() {
            options.push(Choice::Done);
            let k = self.choose_mid(p, DecisionKind::ChooseCard, options.clone());
            if let Choice::Target(Target::Object(id)) = options[k] {
                go.push(id);
            }
        }
        let mut exiled: Vec<ObjId> = Vec::new();
        for id in go {
            let new = self.move_object(id, Zone::Exile, true);
            if self
                .objects
                .get(new)
                .is_some_and(|o| o.zone == Zone::Exile && o.kind == ObjKind::Card)
            {
                exiled.push(new);
                // CR 712.21c, 730.3.
                exiled.extend(self.merged_siblings(&[], new));
            }
        }
        for card in exiled {
            let owner = self.objects[card].owner;
            ctx.created = Some(self.put_onto_battlefield(card, owner));
        }
    }

    /// `Effect::ExileOnLeave`.
    pub(in crate::engine::casting) fn exile_on_leave_effect(
        &mut self,
        ctx: &EffectCtx,
        what: Recipient,
        granted: bool,
        turn: bool,
    ) {
        let duration = if turn {
            crate::state::Duration::UntilEndOfTurn
        } else {
            crate::state::Duration::Permanent
        };
        for t in self.recipients(ctx, what) {
            if let Some(id) = on_battlefield(self, t) {
                // "It gains ...": an ability, lost with the others.
                if granted {
                    let ks = crate::card::KeywordSet::of([crate::card::Keyword::ExiledOnLeave]);
                    self.effect_on(
                        ctx,
                        id,
                        smallvec::smallvec![crate::card::Modification::AddKeywords(ks)],
                        duration,
                    );
                    continue;
                }
                self.objects[id].marks |= crate::state::OBJ_EXILE_ON_LEAVE;
            }
        }
    }

    /// `Effect::PhaseOut`.
    pub(in crate::engine::casting) fn phase_out_effect(
        &mut self,
        ctx: &EffectCtx,
        what: Recipient,
    ) {
        self.last_phased.clear();
        for t in self.recipients(ctx, what) {
            if let Target::Object(id) = t {
                self.phase_out(id, false);
                if self
                    .objects
                    .get(id)
                    .is_some_and(|o| o.zone == Zone::PhasedOut)
                {
                    self.last_phased.push(id);
                }
            }
        }
    }

    /// `Effect::NoPhaseIn`.
    pub(in crate::engine::casting) fn no_phase_in_effect(&mut self, ctx: &EffectCtx) {
        let lock = match self.lasting {
            Some(crate::card::Lasting::EndOfYourNextTurn) => {
                let p = ctx.controller;
                crate::state::PhaseLock::UntilTurnEnds(p, self.player(p).turns_begun + 1)
            }
            Some(crate::card::Lasting::YouControlSource) => {
                crate::state::PhaseLock::WhileControlled(ctx.source, ctx.controller)
            }
            _ => crate::state::PhaseLock::None,
        };
        let ids = std::mem::take(&mut self.last_phased);
        for x in &mut self.phased_out {
            if ids.contains(&x.id) {
                x.lock = lock;
            }
        }
    }

    /// `Effect::ExileWithCounter`.
    pub(in crate::engine::casting) fn exile_with_counter_effect(
        &mut self,
        ctx: &mut EffectCtx,
        what: Recipient,
        kind: CounterKind,
        on_resolve: bool,
    ) {
        for t in self.recipients(ctx, what) {
            let Target::Object(id) = t else {
                continue;
            };
            let Some(o) = self.objects.get(id) else {
                continue;
            };
            if on_resolve {
                // A spell, not a copy (CR 707.10a) or an ability.
                if o.zone == Zone::Stack && o.ability.is_none() && !o.cast.copy() {
                    let objects = &self.objects;
                    self.exile_on_resolve
                        .retain(|(s, _)| objects.get(*s).is_some_and(|o| o.zone == Zone::Stack));
                    self.exile_on_resolve.push((id, kind));
                }
                continue;
            }
            if o.zone != Zone::Graveyard {
                continue;
            }
            let new = self.move_object(id, Zone::Exile, true);
            if let Some(n) = self.objects.get_mut(new)
                && n.zone == Zone::Exile
            {
                n.add_counters(kind, 1);
                ctx.created = Some(new);
            }
        }
    }

    /// `Effect::ChooseExiledCard`.
    pub(in crate::engine::casting) fn choose_exiled_card_effect(
        &mut self,
        ctx: &mut EffectCtx,
        counter: CounterKind,
    ) {
        // "Choose an exiled card an opponent owns with a void counter
        // on it." (Dauthi Voidwalker; CR 608.2d).
        let you = ctx.controller;
        let cards: Vec<ObjId> = self
            .players_in_game()
            .filter(|p| *p != you)
            .flat_map(|p| self.player(p).exile.iter().copied())
            .filter(|id| {
                self.objects
                    .get(*id)
                    .is_some_and(|o| o.zone == Zone::Exile && o.counters(counter) > 0)
            })
            .collect();
        ctx.created = None;
        if cards.is_empty() {
            return;
        }
        let k = if cards.len() == 1 {
            0
        } else {
            let options: Vec<Choice> = cards
                .iter()
                .map(|id| Choice::Discard {
                    card: *id,
                    def: self.objects[*id].def,
                })
                .collect();
            self.choose_mid(you, DecisionKind::ChooseCard, options)
        };
        ctx.created = Some(cards[k.min(cards.len() - 1)]);
    }

    /// `Effect::ChooseExiledThisWay`.
    pub(in crate::engine::casting) fn choose_exiled_this_way_effect(
        &mut self,
        ctx: &mut EffectCtx,
        filter: &ObjFilter,
    ) {
        let you = ctx.controller;
        let cards: Vec<ObjId> = self.this_way.as_ref().map_or_else(Vec::new, |log| {
            log.moved
                .iter()
                .filter(|m| m.is(crate::card::ThisWay::Exiled))
                .map(|m| m.new)
                .filter(|id| {
                    self.objects.get(*id).is_some_and(|o| {
                        o.zone == Zone::Exile && {
                            let c = self.zone_characteristics(*id, o);
                            filter.matches(*id, o.owner, &c, Some(ctx.source), Some(you))
                        }
                    })
                })
                .collect()
        });
        ctx.created = None;
        if cards.is_empty() {
            return;
        }
        let k = if cards.len() == 1 {
            0
        } else {
            let options: Vec<Choice> = cards
                .iter()
                .map(|id| Choice::Discard {
                    card: *id,
                    def: self.objects[*id].def,
                })
                .collect();
            self.choose_mid(you, DecisionKind::ChooseCard, options)
        };
        ctx.created = Some(cards[k.min(cards.len() - 1)]);
    }

    /// `Effect::ChooseExiledPlay`.
    pub(in crate::engine::casting) fn choose_exiled_play_effect(
        &mut self,
        ctx: &EffectCtx,
        filter: &ObjFilter,
    ) {
        let you = ctx.controller;
        // The cards this resolution exiled, still in exile.
        let exiled: Vec<ObjId> = self.this_way.as_ref().map_or_else(Vec::new, |log| {
            log.moved
                .iter()
                .filter(|m| m.is(crate::card::ThisWay::Exiled))
                .map(|m| m.new)
                .filter(|id| {
                    self.objects.get(*id).is_some_and(|o| {
                        o.zone == Zone::Exile && {
                            let c = self.zone_characteristics(*id, o);
                            filter.matches(*id, o.owner, &c, Some(ctx.source), Some(you))
                        }
                    })
                })
                .collect()
        });
        let opponents: Vec<PlayerId> = self.players_in_turn_order().filter(|p| *p != you).collect();
        for p in opponents {
            let theirs: Vec<ObjId> = exiled
                .iter()
                .copied()
                .filter(|id| self.objects[*id].owner == p)
                .collect();
            if theirs.is_empty() {
                continue;
            }
            // CR 608.2d: chosen as it resolves.
            let k = if theirs.len() == 1 {
                0
            } else {
                let options: Vec<Choice> = theirs
                    .iter()
                    .map(|id| Choice::Discard {
                        card: *id,
                        def: self.objects[*id].def,
                    })
                    .collect();
                self.choose_mid(you, DecisionKind::ChooseCard, options)
            };
            let card = theirs[k.min(theirs.len() - 1)];
            let own_ends = if self.active_player == you { 2 } else { 1 };
            let e = self.exile_casts.get_or_insert_with(Box::default);
            e.playable.push(crate::state::PlayableExile {
                one_of: None,
                two: false,
                card,
                player: you,
                until: crate::card::PlayUntil::Forever,
                cond: None,
                own_ends,
                cast_only: false,
                free: false,
                source: ctx.source,
                adventure: false,
                faces: crate::state::PlayableExile::FACES_ALL,
                rider: crate::card::CastRider::default(),
            });
        }
    }

    /// `Effect::GraveyardToHand`.
    pub(in crate::engine::casting) fn graveyard_to_hand_effect(
        &mut self,
        ctx: &EffectCtx,
        filter: &ObjFilter,
        each_player: bool,
    ) {
        // "Return all instant and sorcery cards from your graveyard
        // to your hand.": the matching cards, as one event.
        let filter = &*self.chosen_filter(filter, ctx);
        // "Each player returns all creature cards from their
        // graveyard to their hand.": every graveyard, starting with
        // the controller's (a card goes to its owner's hand).
        let players: SmallVec<[PlayerId; 4]> = if each_player {
            self.players_in_game().collect()
        } else {
            smallvec::smallvec![ctx.controller]
        };
        let cards: Vec<ObjId> = players
            .iter()
            .flat_map(|p| self.player(*p).graveyard.iter().copied())
            .filter(|id| {
                let o = &self.objects[*id];
                let c = self.zone_characteristics(*id, o);
                filter.matches(*id, o.owner, &c, Some(ctx.source), Some(ctx.controller))
                    && self.status_ok(filter, *id)
            })
            .collect();
        let together = self.begin_together(cards.len());
        for id in cards {
            self.move_object(id, Zone::Hand, false);
        }
        self.end_together(together);
    }

    /// `Effect::GraveyardToBattlefield`.
    pub(in crate::engine::casting) fn graveyard_to_battlefield_effect(
        &mut self,
        ctx: &mut EffectCtx,
        effect: &Effect,
    ) {
        let Effect::GraveyardToBattlefield {
            filter,
            tapped,
            all_graveyards,
            each_player_not_this_way,
            each_player,
            counters,
            creature_hosts,
        } = effect
        else {
            unreachable!("not `Effect::GraveyardToBattlefield`")
        };
        let p = ctx.controller;
        // "each creature card with mana value X": X of the spell.
        let filter = &*self.chosen_filter(filter, ctx);
        let players: SmallVec<[PlayerId; 4]> =
            if *all_graveyards || *each_player_not_this_way || *each_player {
                self.players_in_turn_order().collect()
            } else {
                smallvec::smallvec![p]
            };
        // "that weren't put there this way".
        let put_there: Vec<ObjId> = if *each_player_not_this_way {
            self.this_way.as_ref().map_or_else(Vec::new, |log| {
                log.moved
                    .iter()
                    .filter(|m| m.to == Zone::Graveyard)
                    .map(|m| m.new)
                    .collect()
            })
        } else {
            Vec::new()
        };
        let cards: Vec<ObjId> = players
            .iter()
            .flat_map(|q| self.player(*q).graveyard.iter().copied())
            .filter(|id| !put_there.contains(id))
            .filter(|id| {
                let o = &self.objects[*id];
                let c = self.zone_characteristics(*id, o);
                // "with mana value 2 or less": the mana value
                // `matches` leaves to the caller.
                filter.matches(*id, o.owner, &c, Some(ctx.source), Some(ctx.controller))
                    && self.status_ok(filter, *id)
            })
            .collect();
        let mut entered: Vec<ObjId> = Vec::with_capacity(cards.len());
        // CR 303.4f: an Aura put onto the battlefield this way is
        // attached to an object its owner chooses that it could
        // enchant; with none, it stays in the graveyard. Every
        // choice is made before any card moves (they enter at
        // once; Retether: not judged with the returning Auras).
        let mut puts: Vec<(ObjId, PlayerId, Option<Target>)> = Vec::new();
        for id in cards {
            // "under your control" from every graveyard.
            let owner = if *all_graveyards {
                p
            } else {
                self.objects[id].owner
            };
            let Ok(host) = self.aura_host_among(id, owner, *creature_hosts) else {
                continue;
            };
            puts.push((id, owner, host));
        }
        self.entering.extend(puts.iter().map(|(id, ..)| *id));
        for (id, owner, host) in puts {
            self.aura_hosted = true;
            let new = self.put_onto_battlefield_with(
                id,
                owner,
                crate::engine::replace::Enter {
                    tapped: *tapped,
                    counters: *counters,
                    ..crate::engine::replace::Enter::default()
                },
            );
            self.enchant_as_entered(new, host);
            ctx.created = Some(new);
            entered.push(new);
        }
        // "Sacrifice them at the beginning of the next end step."
        if let Some(log) = self.this_way.as_mut() {
            log.group = entered;
        }
    }

    /// `Effect::ExilePile`.
    pub(in crate::engine::casting) fn exile_pile_effect(
        &mut self,
        ctx: &mut EffectCtx,
        effect: &Effect,
    ) {
        let Effect::ExilePile {
            what,
            graveyard_of,
            filter,
            top,
            cloak,
            tapped,
        } = effect
        else {
            unreachable!("not `Effect::ExilePile`")
        };
        let p = ctx.controller;
        let mut cards: Vec<ObjId> = Vec::new();
        if let Some(w) = what {
            for t in self.recipients(ctx, *w) {
                if let Target::Object(id) = t
                    && self
                        .objects
                        .get(id)
                        .is_some_and(|o| o.zone == Zone::Battlefield)
                {
                    cards.push(id);
                }
            }
        }
        if let Some(g) = graveyard_of {
            for t in self.recipients(ctx, *g) {
                let Target::Player(q) = t else { continue };
                for id in self.player(q).graveyard.clone() {
                    let o = &self.objects[id];
                    let c = self.zone_characteristics(id, o);
                    if filter
                        .as_ref()
                        .is_none_or(|f| f.matches(id, o.owner, &c, Some(ctx.source), Some(p)))
                    {
                        cards.push(id);
                    }
                }
            }
        }
        cards.extend(
            self.player(p)
                .library
                .iter()
                .rev()
                .take(usize::from(*top))
                .copied()
                .collect::<Vec<_>>(),
        );
        let mut exiled: Vec<ObjId> = Vec::with_capacity(cards.len());
        for id in cards {
            let new = self.move_object(id, Zone::Exile, true);
            if self
                .objects
                .get(new)
                .is_some_and(|o| o.zone == Zone::Exile && o.kind == crate::state::ObjKind::Card)
            {
                exiled.push(new);
            }
        }
        // "shuffle that pile": nobody knows which is which.
        rand::seq::SliceRandom::shuffle(exiled.as_mut_slice(), &mut self.rng);
        for card in exiled {
            self.objects[card].def = self.pool.face_down(*cloak);
            let new = self.put_onto_battlefield_with(
                card,
                p,
                crate::engine::replace::Enter {
                    tapped: *tapped,
                    ..crate::engine::replace::Enter::default()
                },
            );
            ctx.created = Some(new);
        }
    }

    /// `Effect::ChooseLinked`.
    pub(in crate::engine::casting) fn choose_linked_effect(
        &mut self,
        ctx: &mut EffectCtx,
        f: &ObjFilter,
    ) {
        let p = ctx.controller;
        let source = ctx.source;
        let cands: Vec<ObjId> = self
            .exiled_with(source)
            .filter(|id| {
                let o = &self.objects[*id];
                !o.exiled_face_down()
                    && f.matches(
                        *id,
                        o.owner,
                        &self.base_characteristics(o),
                        Some(source),
                        Some(p),
                    )
            })
            .collect();
        if !cands.is_empty() {
            let k = if cands.len() == 1 {
                0
            } else {
                let options: Vec<Choice> = cands
                    .iter()
                    .map(|c| Choice::Target(Target::Object(*c)))
                    .collect();
                self.choose_mid(p, DecisionKind::ChooseCard, options)
            };
            let pick = cands[k];
            for l in &mut self.linked_exiles {
                if l.source == source {
                    l.chosen = l.card == pick;
                }
            }
            // "Choose a card exiled with this artifact. You may
            // play that card this turn." (Muse Vessel).
            ctx.created = Some(pick);
            // What the source's static ability grants changed.
            self.cbump();
        }
    }

    /// `Effect::PlayOneExiledWith`.
    pub(in crate::engine::casting) fn play_one_exiled_with_effect(&mut self, ctx: &EffectCtx) {
        let (p, source) = (ctx.controller, ctx.source);
        let plays = &mut self
            .exile_casts
            .get_or_insert_with(Box::default)
            .one_of_plays;
        match plays.iter_mut().find(|(q, s, _)| (*q, *s) == (p, source)) {
            Some((_, _, n)) => *n += 1,
            None => plays.push((p, source, 1)),
        }
        let cards: Vec<ObjId> = self.exiled_with(source).collect();
        for card in cards {
            self.open_one_of(source, card);
        }
    }

    /// `Effect::ReturnAsAura`: under the control of the ability's
    /// controller, who chooses what it enchants as it enters (CR 303.4f);
    /// with nothing to enchant it stays in its graveyard as it was (CR
    /// 303.4g).
    pub(in crate::engine::casting) fn return_as_aura_effect(
        &mut self,
        ctx: &mut EffectCtx,
        template: crate::card::CardRef,
    ) {
        let Some(id) = self
            .source_now(ctx)
            .filter(|id| self.objects[*id].zone == Zone::Graveyard)
        else {
            return;
        };
        let o = &self.objects[id];
        let Some(face) = self.pool.aura_return(o.card, template) else {
            return;
        };
        let was = o.def;
        self.objects[id].def = face;
        self.cbump();
        let new = self.put_onto_battlefield(id, ctx.controller);
        if let Some(o) = self.objects.get_mut(id)
            && o.zone != Zone::Battlefield
            && o.def == face
        {
            o.def = was;
            self.cbump();
        } else {
            ctx.created = Some(new);
        }
    }

    /// `Effect::ReturnTransformed`.
    pub(in crate::engine::casting) fn return_transformed_effect(&mut self, ctx: &mut EffectCtx) {
        // CR 702.167a, 712.14: the card exiled to pay the cost
        // returns with its back face up, under its owner's control.
        if let Some(id) = self.source_now(ctx)
            && self.objects[id].zone == Zone::Exile
        {
            let card = self.objects[id].card;
            if let Some(back) = self.pool.permanent_back(card) {
                let owner = self.objects[id].owner;
                self.objects[id].def = back;
                let new = self.put_onto_battlefield(id, owner);
                ctx.created = Some(new);
                // CR 702.167c: "the exiled cards used to craft it"
                // are the materials the cost exiled, still in
                // exile, linked to the permanent it returned as.
                if self.objects.get(new).is_some_and(|o| {
                    o.zone == Zone::Battlefield && self.pool.get(o.def).links_exile
                }) && let Some(log) = &self.this_way
                {
                    let used: Vec<ObjId> = log
                        .moved
                        .iter()
                        .filter(|m| m.to == Zone::Exile && m.from != Zone::Exile)
                        .map(|m| m.new)
                        .filter(|c| self.objects.get(*c).is_some_and(|o| o.zone == Zone::Exile))
                        .collect();
                    for c in used {
                        self.link_exile(new, c, false);
                    }
                }
            }
        }
    }
}

/// What only this family calls.
impl GameState {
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

    /// CR 400.7f: "When enchanted creature dies, return this card to the
    /// battlefield" finds the Aura only in its owner's graveyard. Whether
    /// `card`, what the Aura `source` became as the creature it was
    /// attached to died, was sent to exile instead (Leyline of the Void).
    fn missed_graveyard(&self, source: ObjId, card: ObjId) -> bool {
        self.is_in(card, Zone::Exile)
            && self.lki.get(&source).is_some_and(|l| {
                l.object.zone == Zone::Battlefield
                    && l.moved_to == Some(card)
                    && l.object
                        .attached_to
                        .is_some_and(|h| self.died_this_turn.iter().any(|d| d.0 == h))
            })
    }

    /// What `searcher` finds of `cands`, "all cards with that name" in a
    /// graveyard, hand, and library: every one in the graveyard, and those
    /// they choose of the ones in the hidden zones, where a search needn't
    /// find a card with a stated quality (CR 701.23b; Extirpate's ruling).
    fn find_all(&mut self, searcher: PlayerId, cands: Vec<ObjId>) -> Vec<ObjId> {
        let (mut out, hidden): (Vec<ObjId>, Vec<ObjId>) = cands
            .into_iter()
            .partition(|c| self.objects[*c].zone == Zone::Graveyard);
        out.extend(self.find_some(searcher, hidden, usize::MAX));
        out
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
}
