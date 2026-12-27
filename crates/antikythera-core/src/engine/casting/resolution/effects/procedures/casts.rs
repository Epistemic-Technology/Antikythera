//! Procedures that cast spells or play cards as they resolve (CR 608.2g).

use crate::card::{
    CastFreeFrom, CastFreeMore, Num, ObjFilter, Procedure, Recipient, Same, SameOf, SameWhat,
};
use crate::decision::{Choice, DecisionKind};
use crate::engine::casting::EffectCtx;
use crate::ids::{ObjId, PlayerId};
use crate::state::{GameState, Zone};

impl GameState {
    pub(super) fn casts_procedure(&mut self, ctx: &mut EffectCtx, what: Procedure) {
        use Procedure as P;
        match what {
            P::CastLesserSharingType => self.cast_lesser_sharing_type(ctx),
            P::PlayExiledFree => {
                let exiled: Vec<ObjId> = self.this_way.as_ref().map_or_else(Vec::new, |l| {
                    l.moved
                        .iter()
                        .filter(|m| m.from == Zone::Library && m.to == Zone::Exile)
                        .map(|m| m.new)
                        .collect()
                });
                self.play_lands_among(ctx.controller, &exiled);
                self.cast_among_effect(
                    ctx,
                    &crate::card::Effect::CastAmong {
                        exiled: true,
                        discarded: false,
                        graveyard: false,
                        count: None,
                        filter: None,
                        mv: None,
                        below: false,
                        cost: crate::card::AmongCost::Free,
                    },
                );
            }
            P::CastFromAnyGraveyard => {
                self.exile_casts
                    .get_or_insert_with(Box::default)
                    .any_graveyard
                    .push((ctx.controller, ctx.source));
                let cards: Vec<ObjId> = self
                    .players_in_game()
                    .flat_map(|q| self.player(q).graveyard.iter().copied())
                    .collect();
                for c in cards {
                    self.permit_from_graveyard(c, ctx.controller, ctx.source);
                }
            }
            P::PayThenDig => {
                let p = ctx.controller;
                let n = self.pay_any_amount(p, ctx.source) as usize;
                let lib = &self.player(p).library;
                let seen = lib[lib.len().saturating_sub(n)..].to_vec();
                // One must be taken (its ruling).
                for c in self.pick_exactly(p, seen.clone(), 1) {
                    self.move_object(c, Zone::Hand, false);
                }
                self.bottom_at_random(&seen);
            }
            P::PlayTopWithinDamage => self.play_top_within_damage(ctx),
            P::ShuffleInOutside => self.shuffle_in_outside(ctx.controller, 4),
            P::CopyEnchantedCard => self.cast_enchanted_copy(ctx.source, ctx.controller),
            P::CopyThoseTwice => {
                if let Some(e) = self.exile_casts.as_mut() {
                    e.then_copy = if e.pending.is_empty() { 0 } else { 2 };
                }
            }
            _ => unreachable!("not a procedure of this module"),
        }
    }

    /// A card just put into a graveyard while The Great Work lets some
    /// player cast instants and sorceries from any graveyard.
    #[cold]
    #[inline(never)]
    pub(in crate::engine) fn note_any_graveyard(&mut self, card: ObjId) {
        let players = self
            .exile_casts
            .as_ref()
            .map_or_else(Vec::new, |e| e.any_graveyard.clone());
        for (p, source) in players {
            self.permit_from_graveyard(card, p, source);
        }
    }

    /// `p` may cast `card` from the graveyard it is in this turn, as each
    /// of its faces that is an instant or sorcery (CR 715.3a, 712.11c),
    /// exiled if it would then be put into a graveyard.
    fn permit_from_graveyard(&mut self, card: ObjId, p: PlayerId, source: ObjId) {
        let spell = |d: &crate::card::CardDef| {
            d.types.contains(crate::card::CardType::Instant)
                || d.types.contains(crate::card::CardType::Sorcery)
        };
        let def = self.pool.get(self.objects[card].card);
        let mut faces = u8::from(spell(def));
        for (i, f) in def.faces.iter().enumerate().take(6) {
            faces |= u8::from(spell(self.pool.get(*f))) << (i + 1);
        }
        if faces == 0 {
            return;
        }
        let e = self.exile_casts.get_or_insert_with(Box::default);
        if e.playable
            .iter()
            .any(|q| q.card == card && q.player == p && q.source == source)
        {
            return;
        }
        e.riders = true;
        e.playable.push(crate::state::PlayableExile {
            one_of: None,
            two: false,
            card,
            player: p,
            until: crate::card::PlayUntil::ThisTurn,
            cond: None,
            own_ends: 0,
            cast_only: true,
            free: false,
            source,
            adventure: false,
            faces,
            rider: crate::card::CastRider {
                exile: true,
                ..crate::card::CastRider::default()
            },
        });
    }

    /// Baral and Kari Zev: the triggering spell as it is or last was, X as
    /// chosen for it (CR 202.3e, 608.2h). "If you don't" then sees whether
    /// a spell will be cast.
    fn cast_lesser_sharing_type(&mut self, ctx: &mut EffectCtx) {
        ctx.did = false;
        let Some(spell) = ctx.trigger_obj else { return };
        let Some(below) = self
            .mana_value_or_lki(spell)
            .and_then(|mv| mv.checked_sub(1))
        else {
            return;
        };
        let sharing = ObjFilter {
            same: Some(Same {
                of: SameOf::Source,
                what: SameWhat::SharesType,
            }),
            ..ObjFilter::default()
        };
        let sharing = self.with_same_of(&sharing, Some(spell));
        self.cast_free(
            ctx,
            None,
            Some(&sharing),
            Some(Num::N(below)),
            false,
            CastFreeMore {
                from: CastFreeFrom::Hand,
                ..CastFreeMore::default()
            },
        );
    }

    /// Lands among `cards` played as an effect resolves: only on the
    /// player's own turn, with a land play left (CR 305.1, 305.2); a modal
    /// double-faced card as its land face (CR 712.12).
    fn play_lands_among(&mut self, p: PlayerId, cards: &[ObjId]) -> bool {
        let mut any = false;
        loop {
            let lands: Vec<ObjId> = cards
                .iter()
                .copied()
                .filter(|c| {
                    self.objects
                        .get(*c)
                        .is_some_and(|o| matches!(o.zone, Zone::Exile | Zone::Library))
                        && !self.playable_land_faces(p, *c).is_empty()
                })
                .collect();
            let Some(card) = self.pick_or_stop(p, &lands, Choice::Done) else {
                break;
            };
            self.play_as_a_land(p, card);
            any = true;
        }
        any
    }

    fn play_top_within_damage(&mut self, ctx: &mut EffectCtx) {
        let p = ctx.controller;
        let Some(top) = self.player(p).library.last().copied() else {
            return;
        };
        let spell = !self.pool.get(self.objects[top].def).is_land();
        if spell {
            ctx.created = Some(top);
            self.cast_free(
                ctx,
                Some(Recipient::CreatedObject),
                None,
                Some(Num::N(ctx.trigger_amount)),
                false,
                CastFreeMore {
                    from: CastFreeFrom::Library,
                    ..CastFreeMore::default()
                },
            );
        }
        // Not cast, a modal double-faced card may be played as a land.
        let played = spell && ctx.did || self.play_lands_among(p, &[top]);
        if !played {
            // Put into the hand, not drawn (CR 121.5).
            self.move_object(top, Zone::Hand, false);
        }
        ctx.did = played;
    }

    /// Up to `most` cards from the sideboard into the library, one choice
    /// after another. CR 723.4: none for a controlled player.
    fn shuffle_in_outside(&mut self, p: PlayerId, most: usize) {
        for _ in 0..most {
            let side = self.player(p).sideboard.clone();
            if side.is_empty() || self.outside_hidden(p) {
                break;
            }
            let mut options: Vec<Choice> = side
                .iter()
                .map(|d| Choice::Discard {
                    card: ObjId::default(),
                    def: *d,
                })
                .collect();
            options.push(Choice::Done);
            let k = self.choose_mid(p, DecisionKind::ChooseCard, options);
            let Some(def) = side.get(k) else { break };
            self.player_mut(p).sideboard.remove(k);
            if k < self.player(p).outside.len() {
                let id = self.player_mut(p).outside.remove(k);
                self.remove_from_game(id);
            }
            let id = self.new_object(*def, p, Zone::Library);
            self.player_mut(p).library.push(id);
        }
        self.shuffle_library(p);
    }
}
