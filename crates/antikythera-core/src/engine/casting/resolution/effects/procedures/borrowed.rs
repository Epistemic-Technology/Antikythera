//! Procedures about cards exiled or in another player's hand for a while,
//! and what the compiler builds around them (`compile/one_card.rs` in
//! `antikythera-dsl`): The Animus, Cosima, The Omenkeel, Apple of Eden,
//! Sen Triplets.

use super::{CounterKind, EffectCtx, ObjId, PlayerId, Procedure, Zone};
use crate::card::{
    AbilityDef, AbilityId, CardRef, CardType, CastRider, Effect, ObjFilter, PlayUntil, SpendAs,
    ThisWay, TypeSet,
};
use crate::engine::replace::Enter;
use crate::state::{
    Chosen, DelayedTrigger, DelayedUntil, Duration, GameState, PlayableExile, StackAbility,
};

impl GameState {
    /// The procedures of this module: `it` is the object `who` names,
    /// `them` the player.
    #[cold]
    #[allow(clippy::too_many_lines)] // one arm per procedure
    pub(super) fn borrowed_procedure(
        &mut self,
        ctx: &mut EffectCtx,
        what: Procedure,
        it: Option<ObjId>,
        them: Option<PlayerId>,
    ) {
        use Procedure as P;
        let me = ctx.controller;
        match what {
            P::ExileWithMemory => {
                if let Some(c) = it.filter(|c| self.is_in(*c, Zone::Graveyard)) {
                    let new = self.move_object(c, Zone::Exile, false);
                    if self.is_in(new, Zone::Exile) {
                        self.objects[new].add_counters(CounterKind::Memory, 1);
                        self.bump();
                    }
                }
            }
            P::SetSail => {
                if self.is_in(ctx.source, Zone::Battlefield) && self.asks_may(me, ctx) {
                    self.move_object(ctx.source, Zone::Exile, false);
                }
            }
            P::Voyage => self.voyage(ctx),
            P::PlayThoseLands => {
                let lands = ObjFilter {
                    types: TypeSet::of([CardType::Land]),
                    ..ObjFilter::default()
                };
                for c in self.this_way_moved(|m| m.is(ThisWay::Exiled)) {
                    if self.is_in(c, Zone::Exile)
                        && let Some(faces) = self.permitted_faces(&lands, c, ctx.source, me)
                    {
                        self.let_play(ctx, c, PlayUntil::Forever, faces, CastRider::default());
                    }
                }
            }
            P::BorrowHand => {
                let Some(q) = them else { return };
                self.exile_casts.get_or_insert_with(Box::default).riders = true;
                for c in self.player(q).hand.clone() {
                    let new = self.move_object(c, Zone::Exile, false);
                    if !self.is_in(new, Zone::Exile) {
                        continue;
                    }
                    self.turn_face_down_in_exile(new, crate::card::ExileFace::Look, me);
                    let rider = CastRider {
                        spend: SpendAs::AnyType,
                        ..CastRider::default()
                    };
                    self.let_play(
                        ctx,
                        new,
                        PlayUntil::ThisTurn,
                        PlayableExile::FACES_ALL,
                        rider,
                    );
                }
            }
            P::PlayedOwnerDraws => {
                let owner = ctx.trigger_obj.and_then(|c| {
                    self.objects
                        .get(c)
                        .or_else(|| self.lki.get(&c).map(|l| &l.object))
                        .map(|o| o.owner)
                });
                if let Some(p) = owner {
                    self.draw_n(p, 1);
                }
            }
            P::ReturnBorrowed => {
                // By the resolution that made this delayed trigger (as
                // `JarReturn`).
                let back: Vec<ObjId> = (ctx.trigger_amount as usize)
                    .checked_sub(1)
                    .and_then(|i| self.remembered_exiles.get(i))
                    .map_or_else(Vec::new, |g| g.to_vec());
                for c in self.still_in(&back, Zone::Exile) {
                    self.put_in_hand(c);
                }
            }
            P::ShareHand => {
                let Some(q) = them else { return };
                self.cast_bans.push(crate::state::CastBanEffect {
                    player: q,
                    spells: ObjFilter::default(),
                    duration: Duration::UntilEndOfTurn,
                    starts: None,
                });
                let hands = &mut self.one_offs.get_or_insert_default().shared_hands;
                if !hands.contains(&(me, q)) {
                    hands.push((me, q));
                }
                // Their mana abilities are barred: the lists of mana
                // sources are kept by `cversion`.
                self.cbump();
            }
            // Giant Oyster's and Ria Ivor's are other effects by the time
            // they get here.
            _ => {}
        }
    }

    /// `ctx.controller` may play the exiled card `c`, by the ways `faces`
    /// names.
    fn let_play(
        &mut self,
        ctx: &EffectCtx,
        c: ObjId,
        until: PlayUntil,
        faces: u8,
        rider: CastRider,
    ) {
        self.exile_casts
            .get_or_insert_with(Box::default)
            .playable
            .push(PlayableExile {
                one_of: None,
                two: false,
                card: c,
                player: ctx.controller,
                until,
                cond: None,
                own_ends: 0,
                cast_only: false,
                free: false,
                source: ctx.source,
                adventure: false,
                faces,
                rider,
            });
    }

    /// Cosima's gained ability as it resolves: the card is the source.
    fn voyage(&mut self, ctx: &mut EffectCtx) {
        let card = ctx.source;
        let me = ctx.controller;
        if !self.is_in(card, Zone::Exile) {
            return;
        }
        if self.asks_may(me, ctx) {
            self.objects[card].add_counters(CounterKind::Voyage, 1);
            self.bump();
            return;
        }
        let x = self.objects[card].counters(CounterKind::Voyage);
        let enter = Enter {
            counters: (x > 0).then_some((CounterKind::PlusOnePlusOne, x)),
            ..Enter::default()
        };
        self.put_onto_battlefield_with(card, me, enter);
        self.draw_n(me, x);
    }

    /// The ability Cosima gains in exile (`Procedure::Voyage`), if
    /// `ability` is it: a trigger of the card this resolution exiled, its
    /// owner's (CR 113.8), for as long as it stays in exile.
    pub(in crate::engine::casting) fn gained_in_exile(
        &mut self,
        ability: AbilityId,
        def: CardRef,
    ) -> bool {
        let AbilityDef::Triggered(t) = self.pool.ability(ability) else {
            return false;
        };
        if !t.effects.iter().any(|e| {
            matches!(
                e,
                Effect::Procedure {
                    what: Procedure::Voyage,
                    ..
                }
            )
        }) {
            return false;
        }
        for card in self.this_way_moved(|m| m.is(ThisWay::Exiled)) {
            if !self.is_in(card, Zone::Exile) {
                continue;
            }
            self.delayed_triggers.push(DelayedTrigger {
                controller: self.objects[card].owner,
                ability: StackAbility {
                    ability,
                    source: card,
                    def,
                    trigger_obj: Some(card),
                    trigger_player: None,
                    trigger_amount: 0,
                },
                this_turn: true,
                forever: false,
                watch_source: false,
                turn: self.turn_number,
                until: DelayedUntil::WhileSourceExiled,
                chosen: Chosen::default(),
            });
        }
        true
    }
}
