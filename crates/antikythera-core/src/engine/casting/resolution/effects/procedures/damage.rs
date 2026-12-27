//! Procedures that deal damage, look back at damage dealt, or counter a
//! spell and use its card.

use crate::card::{CardType, Cost, CounteredTo, Modification, Procedure, PtValue, Recipient};
use crate::decision::{Choice, DecisionKind};
use crate::engine::casting::EffectCtx;
use crate::ids::{ObjId, PlayerId};
use crate::mana::Color;
use crate::state::{AltCast, Duration, GameState, Target, Zone};
use smallvec::smallvec;

impl GameState {
    /// The procedures of this module: `it` and `them` are the object and
    /// the player `who` names.
    #[allow(clippy::too_many_lines)] // one arm per procedure
    pub(super) fn damage_procedure(
        &mut self,
        ctx: &mut EffectCtx,
        what: Procedure,
        it: Option<ObjId>,
        them: Option<PlayerId>,
    ) {
        use Procedure as P;
        let me = ctx.controller;
        match what {
            P::DamagePerOwnArtifact => {
                // "Put into a graveyard this way": not one a replacement
                // effect sent elsewhere. "They controlled": as it was.
                let gone: Vec<PlayerId> = self
                    .this_way_moved(|m| m.destroyed && m.to == Zone::Graveyard)
                    .into_iter()
                    .filter_map(|id| {
                        let old = self
                            .this_way
                            .as_ref()?
                            .moved
                            .iter()
                            .find(|m| m.new == id)?
                            .old;
                        self.last_controller(old)
                    })
                    .collect();
                for p in self.in_turn_order() {
                    let n = gone.iter().filter(|q| **q == p).count();
                    let n = u32::try_from(n).unwrap_or(u32::MAX);
                    self.deal_damage(ctx.source, Target::Player(p), n, false);
                }
            }
            P::DamagePerOwnCreature => {
                // One event: every number is counted before any is dealt.
                let all: Vec<(PlayerId, Vec<ObjId>)> = self
                    .in_turn_order()
                    .into_iter()
                    .map(|p| (p, self.creatures_of(p).collect()))
                    .collect();
                for (p, creatures) in all {
                    let n = u32::try_from(creatures.len()).unwrap_or(u32::MAX);
                    self.deal_damage(ctx.source, Target::Player(p), n, false);
                    for c in creatures {
                        self.deal_damage(ctx.source, Target::Object(c), n, false);
                    }
                }
            }
            P::DamageForMoreLands => {
                let lands = |st: &Self, p: PlayerId| {
                    st.permanents_of(p)
                        .filter(|id| {
                            st.characteristics(*id)
                                .is_some_and(|c| c.types.contains(CardType::Land))
                        })
                        .count()
                };
                let mine = lands(self, me);
                for p in self.in_turn_order() {
                    let more = lands(self, p).saturating_sub(mine);
                    if p != me && more > 0 {
                        let more = u32::try_from(more).unwrap_or(u32::MAX);
                        self.deal_damage(ctx.source, Target::Player(p), more, false);
                    }
                }
            }
            P::DamageForWhiteInHand => {
                let Some(p) = them else { return };
                self.reveal_hand(p);
                let n = self
                    .player(p)
                    .hand
                    .iter()
                    .filter(|c| self.card_chars(**c).colors.contains(Color::White))
                    .count();
                let n = u32::try_from(n).unwrap_or(u32::MAX);
                self.deal_damage(ctx.source, Target::Player(p), n, false);
            }
            P::TwiceArtifactDamage => {
                let n = self.tallied(crate::card::TurnEvent::ArtifactDamageTaken, me);
                self.gain_life(me, 2 * n);
            }
            P::DiscardUnlessTopped => {
                let Some(p) = them else { return };
                let hand = self.player(p).hand.clone();
                if hand.is_empty() {
                    return;
                }
                if self.asks_may(p, ctx) {
                    if let Some(c) = self.pick_from(p, &hand) {
                        self.move_object(c, Zone::Library, true);
                    }
                    return;
                }
                let Some(c) = self.pick_from(p, &hand) else {
                    return;
                };
                self.discard_card(p, c);
                let creatures = self.creatures();
                for c in creatures {
                    self.deal_damage(ctx.source, Target::Object(c), 1, false);
                }
                for q in self.in_turn_order() {
                    self.deal_damage(ctx.source, Target::Player(q), 1, false);
                }
            }
            P::TopCardForced => {
                let Some(p) = them else { return };
                let Some(top) = self.player(p).library.last().copied() else {
                    return;
                };
                let card = self.move_object(top, Zone::Exile, false);
                if !self.is_in(card, Zone::Exile) {
                    return;
                }
                if self.card_chars(card).types.contains(CardType::Land) {
                    self.put_onto_battlefield(card, p);
                } else {
                    self.cast_forced(card, p);
                }
            }
            P::DamagersZeroTwo => {
                for id in self.damagers_of(ctx.source) {
                    self.effect_on(
                        ctx,
                        id,
                        smallvec![Modification::SetPt {
                            power: PtValue::Fixed(0),
                            toughness: PtValue::Fixed(2),
                        }],
                        Duration::Permanent,
                    );
                }
            }
            P::DestroyDamagersUnlessLife => {
                // CR 101.4: each controller decides, then all are destroyed
                // at once.
                let mut doomed = Vec::new();
                for id in self.damagers_of(ctx.source) {
                    let p = self.objects[id].controller;
                    let cost = Cost {
                        life: 2,
                        ..Cost::default()
                    };
                    if !self.pay_unless_cost(ctx, p, &super::payments::one(cost, "2 life")) {
                        doomed.push(id);
                    }
                }
                let together = self.begin_together(doomed.len());
                for id in doomed {
                    self.destroy_with(id, false);
                }
                self.end_together(together);
            }
            P::OneToPlayerOrPlaneswalker => {
                let Some(p) = them else { return };
                let mut options = vec![Target::Player(p)];
                options.extend(
                    self.permanents_of(p)
                        .filter(|id| {
                            self.characteristics(*id)
                                .is_some_and(|c| c.is_planeswalker())
                        })
                        .map(Target::Object),
                );
                let k = if options.len() == 1 {
                    0
                } else {
                    let def = self.source_def(ctx);
                    let kind = DecisionKind::ChooseOption { def };
                    self.choose_mid(
                        me,
                        kind,
                        options.iter().copied().map(Choice::Target).collect(),
                    )
                };
                self.deal_damage(ctx.source, options[k], 1, false);
            }
            P::SacrificeSharedReturn => {
                // The chosen card is a target (`it`), so it is still in the
                // graveyard. It may be the last thing the sacrifice asks
                // about, not what is sacrificed.
                let Some(card) = it.filter(|c| self.is_in(*c, Zone::Graveyard)) else {
                    return;
                };
                let types = self.card_chars(card).types;
                let own: Vec<ObjId> = self
                    .permanents_of(me)
                    .filter(|id| {
                        self.can_be_sacrificed(*id)
                            && self
                                .characteristics(*id)
                                .is_some_and(|c| c.types.intersects(types))
                    })
                    .collect();
                let Some(gone) = self.pick_or_stop(me, &own, Choice::Decline) else {
                    return;
                };
                self.sacrifice(gone);
                if self.is_in(card, Zone::Graveyard) {
                    let new = self.put_onto_battlefield(card, me);
                    if self.is_in(new, Zone::Battlefield) {
                        ctx.created = Some(new);
                        self.exile_on_leave_effect(ctx, Recipient::CreatedObject, false, false);
                    }
                }
            }
            P::CounterThenCast => {
                let Some(spell) = it else { return };
                if self.counter_spell(spell, CounteredTo::Exile, me) {
                    return;
                }
                let card = self
                    .this_way_moved(|m| m.old == spell && m.to == Zone::Exile)
                    .first()
                    .copied();
                if let Some(card) = card.filter(|c| self.is_in(*c, Zone::Exile)) {
                    ctx.created = Some(card);
                    self.cast_free_effect(
                        ctx,
                        &crate::card::Effect::CastFree {
                            what: Some(Recipient::CreatedObject),
                            filter: None,
                            max_mv: None,
                            exile: false,
                            play: false,
                            more: crate::card::CastFreeMore::default(),
                        },
                    );
                }
            }
            P::CounterAndTake => {
                if let Some(spell) = it {
                    self.counter_spell(spell, CounteredTo::BattlefieldIfArtifactOrCreature, me);
                }
            }
            _ => unreachable!("not one of these: {what:?}"),
        }
    }

    /// The creatures still on the battlefield that dealt damage to `id`
    /// this turn, while it was the object it is or last was.
    fn damagers_of(&self, id: ObjId) -> Vec<ObjId> {
        let mut out: Vec<ObjId> = self
            .damaged_by_this_turn
            .iter()
            .filter(|(_, hurt)| *hurt == id)
            .map(|(source, _)| *source)
            .filter(|s| {
                self.is_in(*s, Zone::Battlefield)
                    && self.characteristics(*s).is_some_and(|c| c.is_creature())
            })
            .collect();
        out.dedup();
        out
    }

    /// `p` casts the exiled `card` without paying its mana cost once this
    /// resolution is over, if it can be (Omen Machine: no choice but the
    /// face).
    fn cast_forced(&mut self, card: ObjId, p: PlayerId) {
        let mut faces = self.resolving_cast_faces(card);
        faces.retain(|f| self.exile_castable_as(p, card, AltCast::Free, *f));
        if faces.is_empty() {
            return;
        }
        self.choose_cast_face(p, card, &faces);
        let e = self.exile_casts.get_or_insert_with(Box::default);
        e.pending.push((p, card, AltCast::Free));
    }
}
