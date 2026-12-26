//! Procedures for sentences of one card each that take a choice or a group
//! no ordinary form has.

use crate::card::{
    Affects, CardType, CounterKind, Keyword, KeywordSet, Modification, Procedure, PtValue,
    Recipient, Replacement, ReplacementAbility, Replaces, TypeSet,
};
use crate::engine::casting::EffectCtx;
use crate::ids::{ObjId, PlayerId};
use crate::state::{Duration, GameState, Target, Zone};
use smallvec::smallvec;

impl GameState {
    /// The procedures of this module: `it` and `them` are the object and
    /// the player `who` names.
    #[allow(clippy::too_many_lines)] // one arm per procedure
    pub(super) fn phrase_procedure(
        &mut self,
        ctx: &mut EffectCtx,
        what: Procedure,
        it: Option<ObjId>,
        them: Option<PlayerId>,
    ) {
        use Procedure as P;
        let me = ctx.controller;
        match what {
            P::DrawForLife => {
                // CR 101.4: every choice, then the draws. Who drew is
                // judged by the cards: "yes" under "Players can't draw
                // cards." draws none.
                let mut willing = self.in_turn_order();
                willing.retain(|p| self.asks_may(*p, ctx));
                let mut drew = Vec::new();
                for p in willing {
                    let before = self.drawn_this_turn.len();
                    self.draw_cards_by(p, 1);
                    let own = self.drawn_this_turn[before..]
                        .iter()
                        .any(|c| self.objects.get(*c).is_some_and(|o| o.owner == p));
                    if own {
                        drew.push(p);
                    }
                }
                for p in drew {
                    self.gain_life(p, 1);
                }
            }
            P::DestroyDamager => {
                if let Some(id) = ctx.trigger_other
                    && self.is_in(id, Zone::Battlefield)
                {
                    self.destroy(id);
                }
            }
            P::CounterEachOfBatchDraw => {
                for t in self.recipients(ctx, Recipient::BatchKept) {
                    if let Target::Object(id) = t
                        && self.is_in(id, Zone::Battlefield)
                    {
                        self.add_counters(id, CounterKind::PlusOnePlusOne, 1);
                    }
                }
                self.draw_cards_by(me, 1);
            }
            P::ExileGreatestOf => {
                let Some(p) = them else { return };
                let most = self.strongest_creatures(p);
                if let Some(id) = self.pick_from(me, &most) {
                    self.move_object(id, Zone::Exile, false);
                }
            }
            // CR 701.36a, one after another: a token made by one can be
            // copied by the next.
            P::PopulateX => {
                for _ in 0..ctx.x {
                    self.populate(ctx);
                }
            }
            P::RevealTopDuel => {
                let mut ps = vec![me];
                ps.extend(them);
                self.cross_reveal(&ps);
            }
            P::PlusOneOrTwoCharge => {
                let Some(id) = it else { return };
                let kinds = [CounterKind::PlusOnePlusOne, CounterKind::Charge];
                if let Some(k) = self.pick_kind(ctx, &kinds, "put a", false) {
                    let n = if k == CounterKind::Charge { 2 } else { 1 };
                    self.add_counters(id, k, n);
                }
            }
            // Before the cards return (the compiler puts it first): they
            // enter as 4/4 creatures (Dance of the Manse's ruling, CR
            // 614.12).
            P::ReturnedAreFourFours => {
                let targets: Vec<ObjId> = ctx
                    .targets
                    .iter()
                    .filter_map(|t| match t {
                        Target::Object(id) => Some(*id),
                        Target::Player(_) => None,
                    })
                    .collect();
                for id in self.still_in(&targets, Zone::Graveyard) {
                    self.effect_on(
                        ctx,
                        id,
                        smallvec![
                            Modification::AddTypes(TypeSet::of([CardType::Creature])),
                            Modification::SetPt {
                                power: PtValue::Fixed(4),
                                toughness: PtValue::Fixed(4),
                            },
                        ],
                        Duration::Permanent,
                    );
                    if let Some(log) = &mut self.this_way {
                        log.entering_as.push(id);
                    }
                }
            }
            P::EachMayChooseDestroyed => {
                // CR 101.4: every choice, starting with the controller,
                // then all destroyed at once.
                let mut ps = self.in_turn_order();
                if let Some(i) = ps.iter().position(|p| *p == me) {
                    ps.rotate_left(i);
                }
                let mut chosen: Vec<ObjId> = Vec::new();
                for p in ps {
                    let cands: Vec<ObjId> = self
                        .battlefield
                        .iter()
                        .copied()
                        .filter(|c| self.objects[*c].controller != me)
                        .collect();
                    let pick = self.pick_one(p, &cands, true, |c| {
                        c.types.contains(CardType::Artifact)
                            || c.types.contains(CardType::Enchantment)
                    });
                    chosen.extend(pick.filter(|c| !chosen.contains(c)));
                }
                self.destroy_all(&chosen);
            }
            P::LosersSacrificeGreatest => {
                let mut gone = Vec::new();
                for p in self.in_turn_order() {
                    if p == me || self.tallied(crate::card::TurnEvent::LifeLost, p) == 0 {
                        continue;
                    }
                    let mut cands = self.strongest_creatures(p);
                    cands.retain(|c| self.can_be_sacrificed(*c));
                    gone.extend(self.pick_from(p, &cands));
                }
                self.sacrifice_all(&gone);
            }
            P::MayDrawUpToTwo => {
                // The number is chosen before any card is drawn.
                if let Some(p) = them {
                    let n = self.pick_number(p, ctx, 0, 2);
                    self.draw_cards_by(p, n);
                }
            }
            P::ReturnArtifactInstantSorcery | P::ReturnCreatureOrLand => {
                if let Some(p) = them {
                    let cards = self.player(p).graveyard.clone();
                    let first = what == P::ReturnArtifactInstantSorcery;
                    let ok = |c: &crate::state::Characteristics| {
                        if first {
                            c.types.contains(CardType::Artifact)
                                || c.types.contains(CardType::Instant)
                                || c.types.contains(CardType::Sorcery)
                        } else {
                            c.is_creature() || c.is_land()
                        }
                    };
                    if let Some(c) = self.pick_one(p, &cards, false, ok) {
                        self.move_object(c, Zone::Hand, false);
                    }
                }
            }
            P::TwoCountersOnTheirs => {
                if let Some(p) = them {
                    let creatures: Vec<ObjId> = self
                        .permanents_of(p)
                        .filter(|c| self.characteristics(*c).is_some_and(|k| k.is_creature()))
                        .collect();
                    if let Some(c) = self.pick_from(p, &creatures) {
                        self.add_counters(c, CounterKind::PlusOnePlusOne, 2);
                    }
                }
            }
            P::CounterOnEachOfTheirs => {
                if let Some(p) = them {
                    let creatures: Vec<ObjId> = self
                        .permanents_of(p)
                        .filter(|c| self.characteristics(*c).is_some_and(|k| k.is_creature()))
                        .collect();
                    for c in creatures {
                        self.add_counters(c, CounterKind::PlusOnePlusOne, 1);
                    }
                }
            }
            P::ExileTopPlayFree => {
                if let Some(p) = them
                    && let Some(top) = self.player(p).library.last().copied()
                {
                    let card = self.move_object(top, Zone::Exile, true);
                    if self.is_in(card, Zone::Exile) {
                        let e = self.exile_casts.get_or_insert_with(Box::default);
                        e.playable.push(crate::state::PlayableExile {
                            one_of: None,
                            two: false,
                            card,
                            player: p,
                            until: crate::card::PlayUntil::YourNextEndStep,
                            cond: None,
                            own_ends: 0,
                            cast_only: false,
                            free: true,
                            source: ctx.source,
                            adventure: false,
                            faces: crate::state::PlayableExile::FACES_ALL,
                            rider: crate::card::CastRider::default(),
                        });
                    }
                }
            }
            P::ExileRevealedCreatures => {
                let ps: Vec<PlayerId> = self
                    .in_turn_order()
                    .into_iter()
                    .filter(|p| *p != me)
                    .collect();
                for p in &ps {
                    self.reveal_hand(*p);
                }
                // CR 610.3b: gone already, nothing is exiled, though the
                // hands are revealed all the same.
                if self.is_in(ctx.source, Zone::Battlefield) {
                    let mut chosen = Vec::new();
                    for p in ps {
                        let hand = self.player(p).hand.clone();
                        chosen.extend(self.pick_one(
                            me,
                            &hand,
                            false,
                            crate::state::Characteristics::is_creature,
                        ));
                    }
                    for c in chosen {
                        let new = self.move_object(c, Zone::Exile, false);
                        if self.is_in(new, Zone::Exile) {
                            self.link_exile(ctx.source, new, true);
                            // It goes back where it was (CR 610.3).
                            if let Some(l) = self.linked_exiles.iter_mut().find(|l| l.card == new) {
                                l.to_hand = true;
                            }
                        }
                    }
                }
            }
            P::BecomeExiledWithX => {
                let cards: Vec<ObjId> = self
                    .exiled_with_or_before(ctx.source)
                    .into_iter()
                    .filter(|c| {
                        self.card_chars(*c).is_creature()
                            && self.mana_value(&self.objects[*c]) == ctx.x
                    })
                    .collect();
                if self.is_in(ctx.source, Zone::Battlefield)
                    && let Some(c) = self.pick_from(me, &cards)
                {
                    self.become_copy(ctx.source, c, None);
                }
            }
            P::HandFaceDownArtifacts => {
                let hand = self.player(me).hand.clone();
                let chosen = self.pick_any(me, hand.clone(), usize::MAX);
                for c in &chosen {
                    // Face down before it moves (CR 708.3).
                    self.objects[*c].def = self.pool.face_down_artifact;
                }
                self.enter_all(chosen.iter().map(|c| (*c, me)).collect(), false);
                // Neither manifested nor cast face down: only morph or
                // disguise turns one up (CR 702.37e, 708.7).
                for c in chosen {
                    if let Some(new) = self.current_object(c)
                        && self.is_in(new, Zone::Battlefield)
                    {
                        self.turned_face_down.push(new);
                    }
                }
            }
            P::ShieldCountered => {
                // The permanents are told as this resolves, and both parts
                // are about those same ones (CR 611.2c).
                let ids: Vec<ObjId> = self
                    .permanents_of(me)
                    .filter(|c| self.objects[*c].counters.iter().any(|(_, n)| *n > 0))
                    .collect();
                let shield = ReplacementAbility {
                    replaces: Replaces::Damage {
                        from: None,
                        to: Affects::Target(0),
                        combat: None,
                    },
                    replacement: Replacement::Prevent,
                    then: Vec::new(),
                    condition: None,
                    joined: false,
                    may: false,
                };
                for id in ids {
                    self.effect_on(
                        ctx,
                        id,
                        smallvec![Modification::AddKeywords(KeywordSet::of([
                            Keyword::Hexproof,
                            Keyword::Indestructible,
                        ]))],
                        Duration::UntilEndOfTurn,
                    );
                    self.store_replacement(ctx, &shield, Some(Target::Object(id)), None);
                }
            }
            _ => unreachable!("not one of this module's procedures"),
        }
    }

    /// The creatures `p` controls with the greatest power among them.
    fn strongest_creatures(&self, p: PlayerId) -> Vec<ObjId> {
        let powers: Vec<(ObjId, i16)> = self
            .creatures_of(p)
            .filter_map(|c| Some((c, self.characteristics(c)?.power)))
            .collect();
        let most = powers.iter().map(|(_, n)| *n).max();
        powers
            .into_iter()
            .filter(|(_, n)| Some(*n) == most)
            .map(|(c, _)| c)
            .collect()
    }
}
