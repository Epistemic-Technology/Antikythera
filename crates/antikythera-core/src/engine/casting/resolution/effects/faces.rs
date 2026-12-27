//! Effects on which face a permanent shows as they resolve: transforming,
//! flipping and melding, turning face up or face down, manifesting and
//! cloaking.

use super::on_battlefield;
use crate::card::{CardRef, Layout, Num, Recipient};
use crate::decision::{Choice, DecisionKind};
use crate::engine::casting::EffectCtx;
use crate::event::Event;
use crate::ids::{ObjId, PlayerId, Timestamp};
use crate::state::{GameState, ObjKind, Target, Zone};
use smallvec::SmallVec;

impl GameState {
    /// `Effect::Flip`.
    pub(in crate::engine::casting) fn flip_effect(&mut self, ctx: &EffectCtx, what: Recipient) {
        for t in self.recipients(ctx, what) {
            if let Target::Object(id) = t {
                self.flip_now(id);
            }
        }
    }

    /// `Effect::Transform`.
    pub(in crate::engine::casting) fn transform_effect(
        &mut self,
        ctx: &EffectCtx,
        what: Recipient,
    ) {
        // CR 701.27f: an ability of a permanent transforms it only
        // if it hasn't transformed since the ability was put on
        // the stack, or, a delayed one, since it was created
        // (three "transform Archangel Avacyn" at one upkeep).
        let ability = self
            .stack
            .last()
            .and_then(|s| self.objects.get(*s))
            .and_then(|o| Some((o.ability?, o.timestamp)))
            .filter(|(a, _)| a.source == ctx.source)
            .map(|(a, since)| (a.def, since));
        for t in self.recipients(ctx, what) {
            if let Target::Object(id) = t {
                if id == ctx.source
                    && ability.is_some_and(|(def, since)| self.has_turned_over(id, def, since))
                {
                    continue;
                }
                self.transform_by_effect(id);
            }
        }
    }

    /// `Effect::TurnFaceUp`.
    pub(in crate::engine::casting) fn turn_face_up_effect(
        &mut self,
        ctx: &mut EffectCtx,
        what: Recipient,
    ) {
        ctx.did = true;
        for t in self.recipients(ctx, what) {
            // "Turn the exiled card face up." (Clone Shell, CR
            // 406.3): a face-down card in exile becomes an
            // ordinary face-up one, the same object.
            if let Target::Object(id) = t
                && self
                    .objects
                    .get(id)
                    .is_some_and(crate::state::GameObject::exiled_face_down)
            {
                let o = &mut self.objects[id];
                o.marks &= !crate::state::OBJ_FACE_DOWN_EXILE;
                o.revealed = u8::MAX;
                // "If it's a creature card, put it onto the
                // battlefield": the resolution's card.
                ctx.created = Some(id);
                self.cbump();
                continue;
            }
            let Some(id) = on_battlefield(self, t) else {
                continue;
            };
            let o = &self.objects[id];
            if !self.pool.is_face_down(o.def) {
                continue;
            }
            // "Turn this creature face up. If you can't, ..."
            // (Etrata, Deadly Fugitive): it stays face down.
            if self.face_up_banned(id) {
                ctx.did = false;
                continue;
            }
            if self.all_permanent_cards(id) {
                self.turn_face_up(id, false);
                self.log_event(crate::card::TurnEvent::TurnedFaceUp, ctx.controller, 1);
            } else {
                // CR 701.40g: revealed, it stays face down.
                self.objects[id].revealed = u8::MAX;
                ctx.did = false;
            }
        }
    }

    /// `Effect::TurnFaceDown`.
    pub(in crate::engine::casting) fn turn_face_down_effect(
        &mut self,
        ctx: &EffectCtx,
        what: Recipient,
    ) {
        for t in self.recipients(ctx, what) {
            let Some(id) = on_battlefield(self, t) else {
                continue;
            };
            let o = &self.objects[id];
            // CR 708.2b, 712.16: nothing happens (a double-faced
            // or melded permanent can't be turned face down).
            if self.pool.is_face_down(o.def)
                || matches!(
                    self.pool.get(o.card).layout,
                    Layout::Transform | Layout::ModalDfc
                )
                || self.melded.iter().any(|(m, _)| *m == id)
                // CR 730.2j: nor a merged permanent with a
                // double-faced card among its components.
                || self.merged.iter().any(|m| {
                    m.perm == id
                        && m.cards.iter().any(|c| {
                            self.objects.get(*c).is_some_and(|o| {
                                matches!(
                                    self.pool.get(o.card).layout,
                                    Layout::Transform | Layout::ModalDfc
                                )
                            })
                        })
                })
            {
                continue;
            }
            self.turn_face_down(id);
        }
    }

    /// `Effect::ReturnFaceDownTurnUp`.
    pub(in crate::engine::casting) fn return_face_down_turn_up_effect(
        &mut self,
        ctx: &mut EffectCtx,
        what: Recipient,
    ) {
        for t in self.recipients(ctx, what) {
            let Target::Object(id) = t else {
                continue;
            };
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
            if o.zone != Zone::Graveyard
                || o.kind != ObjKind::Card
                || !self.pool.get(o.card).is_permanent_card()
            {
                continue;
            }
            let owner = o.owner;
            self.objects[id].def = self.pool.face_down(false);
            let new = self.put_onto_battlefield(id, owner);
            self.note_returned_face_down(new);
            ctx.created = Some(new);
            if self
                .objects
                .get(new)
                .is_some_and(|o| o.zone == Zone::Battlefield && self.pool.is_face_down(o.def))
                && !self.face_up_banned(new)
            {
                self.turn_face_up(new, false);
                self.log_event(crate::card::TurnEvent::TurnedFaceUp, ctx.controller, 1);
            }
        }
    }

    /// `Effect::ReturnFaceDown`.
    pub(in crate::engine::casting) fn return_face_down_effect(
        &mut self,
        ctx: &mut EffectCtx,
        what: Recipient,
        yours: bool,
        either: bool,
    ) {
        for t in self.recipients(ctx, what) {
            let Target::Object(id) = t else {
                continue;
            };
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
            if !matches!(o.zone, Zone::Graveyard | Zone::Exile) || o.kind != ObjKind::Card {
                continue;
            }
            let who = if yours { ctx.controller } else { o.owner };
            let card = o.card;
            // "face up or face down": face up is the first option.
            if either
                && self.choose_mid(
                    ctx.controller,
                    DecisionKind::ChooseOption { def: card },
                    vec![Choice::Mode(0), Choice::Mode(1)],
                ) == 0
            {
                ctx.created = Some(self.put_onto_battlefield(id, who));
                continue;
            }
            self.objects[id].def = self.pool.face_down(false);
            self.objects[id].marks &= !crate::state::OBJ_FACE_DOWN_EXILE;
            let new = self.put_onto_battlefield(id, who);
            self.note_returned_face_down(new);
            ctx.created = Some(new);
        }
    }

    /// `Effect::RevealFaceDown`.
    pub(in crate::engine::casting) fn reveal_face_down_effect(
        &mut self,
        ctx: &EffectCtx,
        what: Recipient,
    ) {
        for t in self.recipients(ctx, what) {
            let Some(id) = on_battlefield(self, t) else {
                continue;
            };
            let (def, card) = (self.objects[id].def, self.objects[id].card);
            if !self.pool.is_face_down(def) {
                continue;
            }
            self.objects[id].revealed = u8::MAX;
            if !self.pool.get(card).is_creature()
                || !self.all_permanent_cards(id)
                || self.face_up_banned(id)
            {
                continue;
            }
            let p = ctx.controller;
            // The question names the ability's source.
            let def = self.objects.get(ctx.source).map_or(card, |o| o.def);
            if self.choose_mid(
                p,
                DecisionKind::YouMay { def },
                vec![Choice::Accept, Choice::Decline],
            ) == 0
            {
                self.turn_face_up(id, false);
                self.log_event(crate::card::TurnEvent::TurnedFaceUp, p, 1);
            }
        }
    }

    /// `Effect::LookAtFaceDown`.
    pub(in crate::engine::casting) fn look_at_face_down_effect(
        &mut self,
        ctx: &EffectCtx,
        what: Recipient,
    ) {
        for t in self.recipients(ctx, what) {
            if let Some(id) = on_battlefield(self, t)
                && self.pool.is_face_down(self.objects[id].def)
            {
                self.objects[id].revealed |= 1 << ctx.controller.index().min(7);
            }
        }
    }

    /// `Effect::CloakTop`.
    pub(in crate::engine::casting) fn cloak_top_effect(
        &mut self,
        ctx: &mut EffectCtx,
        of: Recipient,
    ) {
        // CR 701.58a: face down as a 2/2 creature with ward {2}.
        for t in self.recipients(ctx, of) {
            let Target::Player(p) = t else { continue };
            let Some(&top) = self.player(p).library.last() else {
                continue;
            };
            ctx.created = Some(self.cloak_card(top, ctx.controller));
        }
    }

    /// `Effect::Manifest`.
    pub(in crate::engine::casting) fn manifest_effect(&mut self, ctx: &mut EffectCtx) {
        let p = ctx.controller;
        if let Some(top) = self.player(p).library.last().copied() {
            // Face down before it moves, so nothing sees the card's
            // own characteristics enter (CR 701.34a).
            self.objects[top].def = self.pool.face_down(false);
            let new = self.put_onto_battlefield(top, p);
            ctx.created = Some(new);
        }
    }

    /// `Effect::ManifestOneOfTopTwo`.
    pub(in crate::engine::casting) fn manifest_one_of_top_two_effect(
        &mut self,
        ctx: &mut EffectCtx,
    ) {
        let p = ctx.controller;
        let top: Vec<ObjId> = self
            .player(p)
            .library
            .iter()
            .rev()
            .take(2)
            .copied()
            .collect();
        // "Look at the top two cards": the controller knows them.
        let bits = 1u8 << p.index().min(7);
        for id in &top {
            self.objects[*id].revealed |= bits;
        }
        if let Some(&first) = top.first() {
            let pick = if top.len() > 1 {
                let options: Vec<Choice> = top
                    .iter()
                    .map(|id| Choice::Target(Target::Object(*id)))
                    .collect();
                let pick = top[self.choose_mid(p, DecisionKind::ChooseCard, options)];
                // Nobody else sees which of the two it is.
                self.objects[pick].revealed &= bits;
                pick
            } else {
                first
            };
            self.objects[pick].def = self.pool.face_down(false);
            ctx.created = Some(self.put_onto_battlefield(pick, p));
            // "then put the other on the top or bottom of your
            // library": its owner's choice (`accept` the top).
            for id in top {
                if id != pick
                    && self
                        .objects
                        .get(id)
                        .is_some_and(|o| o.zone == Zone::Library)
                {
                    self.put_in_library(id, crate::card::LibraryPlace::TopOrBottom);
                    // Still known to the controller where it went.
                    if let Some(new) = self.current_object(id)
                        && let Some(o) = self.objects.get_mut(new)
                    {
                        o.revealed |= bits;
                    }
                }
            }
        }
    }

    /// `Effect::DreadCardToHand`.
    pub(in crate::engine::casting) fn dread_card_to_hand_effect(&mut self, ctx: &mut EffectCtx) {
        let cards: Vec<ObjId> = [ctx.trigger_obj, ctx.trigger_other]
            .into_iter()
            .flatten()
            .filter(|id| {
                self.objects
                    .get(*id)
                    .is_some_and(|o| o.zone == Zone::Graveyard)
            })
            .collect();
        let card = match cards.as_slice() {
            [] => {
                ctx.nothing_done();
                return;
            }
            [one] => *one,
            _ => {
                let options = cards
                    .iter()
                    .map(|id| Choice::Target(Target::Object(*id)))
                    .collect();
                cards[self.choose_mid(ctx.controller, DecisionKind::ChooseCard, options)]
            }
        };
        self.move_object(card, Zone::Hand, false);
    }

    /// `Effect::ManifestDreadTimes`.
    pub(in crate::engine::casting) fn manifest_dread_times_effect(
        &mut self,
        ctx: &mut EffectCtx,
        count: Num,
    ) {
        let n = self.eval_num(count, ctx);
        let mut group = Vec::new();
        for _ in 0..n {
            self.next_event();
            if let Some(new) = self.manifest_dread(ctx.controller) {
                ctx.created = Some(new);
                group.push(new);
            }
        }
        // "then put X +1/+1 counters on each of those creatures".
        if let Some(log) = self.this_way.as_mut() {
            log.group = group;
        }
    }

    /// `Effect::ManifestDreadBy`.
    pub(in crate::engine::casting) fn manifest_dread_by_effect(
        &mut self,
        ctx: &mut EffectCtx,
        who: Recipient,
    ) {
        for t in self.recipients(ctx, who) {
            if let Target::Player(p) = t
                && let Some(new) = self.manifest_dread(p)
            {
                ctx.created = Some(new);
            }
        }
    }
}

/// What only this family calls.
impl GameState {
    /// A card returned to the battlefield face down is neither manifested
    /// nor cloaked: only a morph or disguise cost turns it up (CR 702.37e,
    /// 708.7), not its mana cost.
    fn note_returned_face_down(&mut self, id: ObjId) {
        if self
            .objects
            .get(id)
            .is_some_and(|o| o.zone == Zone::Battlefield && self.pool.is_face_down(o.def))
        {
            self.turned_face_down.push(id);
        }
    }

    /// Whether the permanent `id` has transformed since its ability, now
    /// resolving, was put on the stack at `since` (CR 701.27f). A delayed
    /// ability remembers only the definition `id` had as it was created:
    /// it has if that is the other face of its card.
    fn has_turned_over(&self, id: ObjId, def: CardRef, since: Timestamp) -> bool {
        let Some(o) = self.objects.get(id) else {
            return false;
        };
        let status = self.face_status(id);
        if status.is_some_and(|s| s.turned_over > since) {
            return true;
        }
        let back = self.pool.get(o.card).faces.first().copied();
        let up = match status {
            Some(s) if s.copy && s.back_up => back.unwrap_or(o.card),
            Some(s) if s.copy => o.card,
            _ => self.pool.unchanged_text(o.def),
        };
        let def = self.pool.unchanged_text(def);
        up != def && (def == o.card || back == Some(def))
    }

    /// CR 710.4: the permanent `id` is flipped, for good, whatever it is a
    /// copy of (CR 110.5c); it stays the same object. If what it is now is
    /// a flip card and it is face up, it has its flipped half's
    /// characteristics (CR 710.2).
    pub(super) fn flip_now(&mut self, id: ObjId) {
        if self
            .objects
            .get(id)
            .is_none_or(|o| o.zone != Zone::Battlefield)
            || self.face_status(id).is_some_and(|s| s.flipped)
        {
            return;
        }
        self.face_status_mut(id).flipped = true;
        self.flip_components(id);
        let o = &self.objects[id];
        if !self.pool.is_face_down(o.def) {
            let (def, except, sized) = (o.def, o.except, o.sized);
            self.show_def(id, def, except, sized);
        }
    }

    /// Player `p` manifests dread (CR 701.62a): looks at the top two cards
    /// of their library, manifests one, and puts the other into their
    /// graveyard; both, if the one chosen can't be manifested (CR 701.40f:
    /// Grafdigger's Cage). The manifested permanent, if any; "whenever you
    /// manifest dread" triggers either way.
    pub(in crate::engine::casting) fn manifest_dread(&mut self, p: PlayerId) -> Option<ObjId> {
        let top: Vec<ObjId> = self
            .player(p)
            .library
            .iter()
            .rev()
            .take(2)
            .copied()
            .collect();
        let mut new = None;
        let mut milled: SmallVec<[ObjId; 2]> = SmallVec::new();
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
            let entered = self.put_onto_battlefield(pick, p);
            new = self
                .objects
                .get(entered)
                .is_none_or(|o| o.zone != Zone::Library)
                .then_some(entered);
            let gone = if new.is_none() { top.len() } else { 1 };
            let together = self.begin_together(gone);
            for id in top {
                if id != pick || new.is_none() {
                    let card = self.move_object(id, Zone::Graveyard, true);
                    // Not if a replacement put it elsewhere (CR 614.6).
                    if self
                        .objects
                        .get(card)
                        .is_some_and(|o| o.zone == Zone::Graveyard)
                    {
                        milled.push(card);
                    }
                }
            }
            self.end_together(together);
        }
        self.emit(Event::ManifestedDread {
            player: p,
            milled: milled.first().copied(),
            also: milled.get(1).copied(),
        });
        new
    }
}
