//! The cost parts few cards ask for (`Cost::part`, the table in
//! `card/cost_parts.rs`): whether one can be paid (CR 118.3), and paying it
//! (CR 601.2h, 602.2b), the payer choosing.

use super::payment::cost_pick_choice;
use crate::card::{CardType, CostPart, CounterKind, PaidFor, Supertype};
use crate::decision::{Choice, DecisionKind};
use crate::ids::{ObjId, PlayerId};
use crate::state::{Characteristics, GameState, ObjKind, Zone};

/// What a player gives up two of at once.
type Pairs = fn(&Characteristics, &Characteristics) -> bool;

/// The other artifacts of The Book of Vile Darkness's text.
pub(super) const VECNAS: [&str; 2] = ["Eye of Vecna", "Hand of Vecna"];

/// The other two of Urborg Panther's cost.
const NIGHTSTALKERS: [&str; 2] = ["Feral Shadow", "Breathstealer"];

fn share_color(a: &Characteristics, b: &Characteristics) -> bool {
    a.colors.iter().any(|c| b.colors.contains(c))
}

impl GameState {
    /// Whether `p` can pay `part` `times` times for `this` (the ability's
    /// source, or the spell).
    pub(crate) fn cost_part_payable(
        &self,
        p: PlayerId,
        part: CostPart,
        times: u32,
        this: ObjId,
    ) -> bool {
        use CostPart as C;
        let n = times as usize;
        match part {
            C::PlusOrCharge => !self.plus_or_charge_holders(p).is_empty(),
            C::LifePerHandCard => {
                let life = self.hand_life(p);
                life == 0 || self.payable_cost_life(p) >= life
            }
            C::PlaneswalkerLoyalty | C::LoyaltyX => self.loyalty_total(p) > 0,
            C::ExileAndPay => !self.graveyard_creatures_payable(p, this).is_empty(),
            C::ExiledCard | C::ExiledCreatureCard => {
                self.exiled_for_part(this, part == C::ExiledCreatureCard)
                    .len()
                    >= n
            }
            C::RevealSharedColor => {
                !Self::paired(&self.hand_chars(p, this), share_color).is_empty()
            }
            C::TapSharedType => !Self::paired(
                &self.untapped_creatures(p),
                Characteristics::shares_creature_type,
            )
            .is_empty(),
            C::BottomThree => self.player(p).graveyard.len() >= 3 * n,
            C::BottomTwoOfOne => {
                self.players_in_game()
                    .map(|q| self.player(q).graveyard.len() / 2)
                    .sum::<usize>()
                    >= n
            }
            C::ExileTwoOfOne => !self.graveyards_with_two_creatures().is_empty(),
            C::LifePerVelocity => {
                let life = 3 * self.velocity(this);
                life == 0 || self.payable_cost_life(p) >= life
            }
            C::ExileOwnSpell => !self.own_instants_and_sorceries(p).is_empty(),
            C::ExileHistoric => {
                self.historic_cards(p)
                    .iter()
                    .map(|c| self.mana_value(&self.objects[*c]))
                    .sum::<u32>()
                    >= 30
            }
            C::ExileMechtitan => self.mechtitan_parts(p, this).len() >= 4,
            C::SacrificeNonEldrazi => self.may_sacrifice_for(this, PaidFor::CastOrActivate),
            // "Remove all", "up to three": none is payable too.
            C::AimCounters | C::SacrificeUpToThree | C::RevealHand => true,
            // Their own land creatures under Angel of Jubilation: enough of
            // the others.
            C::SacrificeHalfLands => {
                self.sacrificable(p, Characteristics::is_land).len() >= self.half_lands(p)
            }
            C::SacrificeCreature => self.sacrificable(p, Characteristics::is_creature).len() >= n,
            C::SacrificeTwoLands => {
                let mut lands = self.sacrificable(p, Characteristics::is_land);
                lands.retain(|c| *c != this);
                self.may_sacrifice_for(this, PaidFor::CastOrActivate) && lands.len() >= 2
            }
            C::SacrificeNightstalkers => {
                self.may_sacrifice_for(this, PaidFor::CastOrActivate)
                    && NIGHTSTALKERS
                        .iter()
                        .all(|n| !self.creatures_named(p, n, this).is_empty())
            }
            C::ExileVecnas => {
                self.is_in(this, Zone::Battlefield)
                    && VECNAS
                        .iter()
                        .all(|n| !self.artifacts_named(p, n, this).is_empty())
            }
            C::CreatureCardOrLife => {
                self.payable_cost_life(p) >= 4
                    || !self
                        .sacrificable(p, Characteristics::is_creature)
                        .is_empty()
                    || self.player(p).hand.iter().any(|c| *c != this)
            }
            C::LifeOrMana => self.payable_cost_life(p) >= 2 || self.two_payable(p),
            // CR 119.8: a cost that has a player who can't gain life gain
            // some can't be paid.
            C::OpponentGainsFive => {
                let q = self.opponent(p);
                !self.cant_gain_life(q) && !self.life_cant_change(q)
            }
            C::DiscardIslandAndOther => {
                let hand = self.hand_chars(p, this);
                hand.len() >= 2 && hand.iter().any(|(_, c)| self.is_island(c))
            }
        }
    }

    /// Pay `part` `times` times.
    #[cold]
    #[allow(clippy::too_many_lines)] // one arm for each part
    pub(super) fn pay_cost_part(&mut self, p: PlayerId, part: CostPart, times: u32, this: ObjId) {
        use CostPart as C;
        match part {
            C::PlusOrCharge => self.pay_plus_or_charge(p, this),
            C::AimCounters => {
                let n = self.objects[this].counters(CounterKind::Aim);
                self.remove_counters(this, CounterKind::Aim, n);
            }
            C::LifePerHandCard => self.pay_life(p, self.hand_life(p)),
            C::RevealHand => self.reveal_hand(p),
            C::PlaneswalkerLoyalty => self.pay_loyalty(p, 1),
            C::LoyaltyX => self.pay_loyalty(p, self.x_of(this)),
            C::ExileAndPay => {
                let cands = self.graveyard_creatures_payable(p, this);
                for c in self.choose_cost_picks(p, cands, 1, None, false) {
                    let req = self.pool.get(self.objects[c].card).mana_req;
                    self.move_object(c, Zone::Exile, false);
                    self.pay(p, &req);
                }
            }
            C::ExiledCard | C::ExiledCreatureCard => {
                let cands = self.exiled_for_part(this, part == C::ExiledCreatureCard);
                for c in self.choose_cost_picks(p, cands, times as usize, None, false) {
                    self.move_object(c, Zone::Graveyard, true);
                }
            }
            C::RevealSharedColor => {
                let hand = self.hand_chars(p, this);
                for c in self.pick_pair(p, &hand, share_color) {
                    self.reveal_in_library(c);
                }
            }
            C::TapSharedType => {
                let own = self.untapped_creatures(p);
                for c in self.pick_pair(p, &own, Characteristics::shares_creature_type) {
                    self.tap(c);
                    self.note_tapped_for_cost(c);
                }
            }
            C::BottomThree => {
                let cands = self.player(p).graveyard.clone();
                let picks = self.choose_cost_picks(p, cands, 3 * times as usize, None, false);
                self.bottom_for_cost(p, &picks);
            }
            // CR 702.24a: each age counter's two from a graveyard of its
            // own choosing.
            C::BottomTwoOfOne => {
                for _ in 0..times {
                    let piles: Vec<Vec<ObjId>> = self
                        .players_in_game()
                        .map(|q| self.player(q).graveyard.clone())
                        .filter(|g| g.len() >= 2)
                        .collect();
                    let picks = self.pick_two_of_one(p, &piles);
                    self.bottom_for_cost(p, &picks);
                }
            }
            C::ExileTwoOfOne => {
                let piles = self.graveyards_with_two_creatures();
                for c in self.pick_two_of_one(p, &piles) {
                    self.move_object(c, Zone::Exile, true);
                }
            }
            C::LifePerVelocity => {
                let life = 3 * self.velocity(this);
                if life > 0 {
                    self.pay_life(p, life);
                }
            }
            C::ExileOwnSpell => {
                let cands = self.own_instants_and_sorceries(p);
                for c in self.choose_cost_picks(p, cands, 1, None, false) {
                    // CR 707.10a: a copy of a spell ceases to exist off the
                    // stack.
                    if self.objects[c].cast.copy() {
                        self.remove_from_game(c);
                    } else {
                        self.move_object(c, Zone::Exile, true);
                    }
                }
            }
            // The greatest mana values first, as few as will do; then any
            // more the payer likes.
            C::ExileHistoric => {
                let mut cands = self.historic_cards(p);
                cands.sort_by_key(|c| std::cmp::Reverse(self.mana_value(&self.objects[*c])));
                let mut total = 0;
                let mut picks = Vec::new();
                while !cands.is_empty() {
                    let enough = total >= 30;
                    let Some(c) = self.pick_or_done(p, &cands, enough, false, true) else {
                        break;
                    };
                    total += self.mana_value(&self.objects[c]);
                    cands.retain(|x| *x != c);
                    picks.push(c);
                }
                for c in picks {
                    self.move_object(c, Zone::Exile, true);
                }
            }
            C::ExileMechtitan => {
                let cands = self.mechtitan_parts(p, this);
                let mut picks = self.choose_cost_picks(p, cands, 4, None, false);
                picks.push(this);
                let together = self.begin_together(picks.len());
                for c in picks {
                    let new = self.move_object(c, Zone::Exile, true);
                    if c != this && self.objects.get(new).is_some_and(|o| o.zone == Zone::Exile) {
                        self.link_exile(this, new, false);
                    }
                }
                self.end_together(together);
            }
            C::SacrificeNonEldrazi => {
                let eldrazi = self.pool.subtype_lookup("Eldrazi");
                let mut cands = self.sacrificable(p, |c| {
                    c.is_creature() && !eldrazi.is_some_and(|e| c.has_subtype(e))
                });
                cands.retain(|c| *c != this);
                let mut picks = vec![this];
                while let Some(c) = self.pick_or_done(p, &cands, true, true, true) {
                    cands.retain(|x| *x != c);
                    picks.push(c);
                }
                self.sacrifice_for_cost_together(picks);
            }
            C::SacrificeCreature => {
                let own = self.sacrificable(p, Characteristics::is_creature);
                let picks = self.choose_cost_picks(p, own, times as usize, None, true);
                self.sacrifice_for_cost_together(picks.into_vec());
            }
            C::SacrificeTwoLands => {
                let mut lands = self.sacrificable(p, Characteristics::is_land);
                lands.retain(|c| *c != this);
                let mut picks = self.choose_cost_picks(p, lands, 2, None, true).into_vec();
                picks.push(this);
                self.sacrifice_for_cost_together(picks);
            }
            C::SacrificeNightstalkers => {
                let mut picks = vec![this];
                for n in NIGHTSTALKERS {
                    let cands = self.creatures_named(p, n, this);
                    picks.extend(self.choose_cost_picks(p, cands, 1, None, true));
                }
                self.sacrifice_for_cost_together(picks);
            }
            C::ExileVecnas => {
                let mut picks = vec![this];
                for n in VECNAS {
                    let cands = self.artifacts_named(p, n, this);
                    picks.extend(self.choose_cost_picks(p, cands, 1, None, false));
                }
                let together = self.begin_together(picks.len());
                for c in picks {
                    let new = self.move_object(c, Zone::Exile, true);
                    if c != this && self.is_in(new, Zone::Exile) {
                        self.link_exile(this, new, false);
                    }
                }
                self.end_together(together);
            }
            C::SacrificeUpToThree => {
                let mut cands = self.sacrificable(p, |_| true);
                let mut picks = Vec::new();
                while picks.len() < 3 {
                    let Some(c) = self.pick_or_done(p, &cands, true, true, false) else {
                        break;
                    };
                    cands.retain(|x| *x != c);
                    picks.push(c);
                }
                self.sacrifice_for_cost_together(picks);
            }
            C::CreatureCardOrLife => self.pay_creature_card_or_life(p, this),
            C::OpponentGainsFive => {
                self.gain_life(self.opponent(p), 5 * times);
            }
            C::LifeOrMana => {
                let life = self.payable_cost_life(p) >= 2;
                let mana = self.two_payable(p);
                let def = self.objects.get(this).map(|o| o.def);
                let k = if let (true, true, Some(def)) = (life, mana, def) {
                    self.choose_mid_labeled(
                        p,
                        DecisionKind::ChooseOption { def },
                        vec![Choice::Mode(0), Choice::Mode(1)],
                        vec!["pay 2 life".to_string(), "pay {2}".to_string()],
                    )
                } else {
                    usize::from(!life)
                };
                if k == 0 {
                    self.pay_life(p, 2);
                } else {
                    self.pay(p, &Self::two());
                }
            }
            C::DiscardIslandAndOther => {
                let islands: Vec<ObjId> = self
                    .hand_chars(p, this)
                    .iter()
                    .filter(|(_, c)| self.is_island(c))
                    .map(|(id, _)| *id)
                    .collect();
                let first = self.choose_cost_picks(p, islands, 1, None, false);
                let rest: Vec<ObjId> = self
                    .player(p)
                    .hand
                    .iter()
                    .copied()
                    .filter(|c| *c != this && !first.contains(c))
                    .collect();
                let second = self.choose_cost_picks(p, rest, 1, None, false);
                for c in first.into_iter().chain(second) {
                    self.discard_card(p, c);
                }
            }
            C::SacrificeHalfLands => {
                let cands = self.sacrificable(p, Characteristics::is_land);
                let picks = self.choose_cost_picks(p, cands, self.half_lands(p), None, true);
                self.sacrifice_for_cost_together(picks.into_vec());
            }
        }
    }

    /// "sacrifice a creature, discard a card, or pay 4 life": which, then
    /// what.
    fn pay_creature_card_or_life(&mut self, p: PlayerId, this: ObjId) {
        let creatures = self.sacrificable(p, Characteristics::is_creature);
        let hand: Vec<ObjId> = self
            .player(p)
            .hand
            .iter()
            .copied()
            .filter(|c| *c != this)
            .collect();
        let ways: Vec<(usize, &str)> = [
            (!creatures.is_empty(), "sacrifice a creature"),
            (!hand.is_empty(), "discard a card"),
            (self.payable_cost_life(p) >= 4, "pay 4 life"),
        ]
        .into_iter()
        .enumerate()
        .filter(|(_, (can, _))| *can)
        .map(|(i, (_, text))| (i, text))
        .collect();
        let k = if ways.len() > 1 {
            let def = self.objects[this].def;
            self.choose_mid_labeled(
                p,
                DecisionKind::ChooseOption { def },
                ways.iter().map(|(i, _)| Choice::Mode(*i)).collect(),
                ways.iter().map(|(_, t)| (*t).to_string()).collect(),
            )
        } else {
            0
        };
        match ways.get(k).map(|w| w.0) {
            Some(0) => {
                for c in self.choose_cost_picks(p, creatures, 1, None, true) {
                    self.sacrifice(c);
                }
            }
            Some(1) => {
                for c in self.choose_cost_picks(p, hand, 1, None, false) {
                    self.discard_card(p, c);
                }
            }
            Some(_) => self.pay_life(p, 4),
            None => {}
        }
    }

    /// Puts `cards` on the bottom of a library for a cost. Of several, their
    /// places aren't known (`put_on_bottom`).
    fn bottom_for_cost(&mut self, p: PlayerId, cards: &[ObjId]) {
        let placed: Vec<ObjId> = cards
            .iter()
            .map(|c| self.move_object(*c, Zone::Library, false))
            .collect();
        if placed.len() > 1 {
            self.known_only_to(p, &placed);
        }
    }

    fn sacrifice_for_cost_together(&mut self, picks: Vec<ObjId>) {
        let together = self.begin_together(picks.len());
        for c in picks {
            self.sacrifice(c);
        }
        self.end_together(together);
    }

    /// One of `cands`, or with `may_stop` none (`Choice::Done`, first with
    /// `stop_first`).
    fn pick_or_done(
        &mut self,
        p: PlayerId,
        cands: &[ObjId],
        may_stop: bool,
        sacrifice: bool,
        stop_first: bool,
    ) -> Option<ObjId> {
        if cands.is_empty() {
            return None;
        }
        let mut options: Vec<Choice> = cands
            .iter()
            .map(|c| cost_pick_choice(*c, sacrifice))
            .collect();
        if may_stop {
            let at = if stop_first { 0 } else { options.len() };
            options.insert(at, Choice::Done);
        }
        let k = self.choose_mid(p, DecisionKind::ChooseCard, options);
        let k = if may_stop && stop_first {
            k.checked_sub(1)?
        } else {
            k
        };
        cands.get(k).copied()
    }

    /// Two cards of one of `piles`, each of at least two.
    fn pick_two_of_one(&mut self, p: PlayerId, piles: &[Vec<ObjId>]) -> Vec<ObjId> {
        let first = self.choose_cost_picks(p, piles.concat(), 1, None, false);
        let Some(first) = first.first().copied() else {
            return Vec::new();
        };
        let pile = piles
            .iter()
            .find(|g| g.contains(&first))
            .cloned()
            .unwrap_or_default();
        self.choose_cost_picks(p, pile, 2, Some(first), false)
            .into_vec()
    }

    /// Two of `cands` that `fit` together: the first among those with a
    /// partner, then one of its partners.
    fn pick_pair(
        &mut self,
        p: PlayerId,
        cands: &[(ObjId, Characteristics)],
        fit: Pairs,
    ) -> Vec<ObjId> {
        let first = self.choose_cost_picks(p, Self::paired(cands, fit), 1, None, false);
        let Some((a, ch)) = cands.iter().find(|(c, _)| first.contains(c)) else {
            return Vec::new();
        };
        let partners = cands
            .iter()
            .filter(|(c, k)| c != a && fit(ch, k))
            .map(|(c, _)| *c)
            .collect();
        self.choose_cost_picks(p, partners, 2, Some(*a), false)
            .into_vec()
    }

    /// Those of `cands` that `fit` with another of them.
    fn paired(cands: &[(ObjId, Characteristics)], fit: Pairs) -> Vec<ObjId> {
        cands
            .iter()
            .filter(|(a, k)| cands.iter().any(|(b, l)| a != b && fit(k, l)))
            .map(|(a, _)| *a)
            .collect()
    }

    fn hand_chars(&self, p: PlayerId, this: ObjId) -> Vec<(ObjId, Characteristics)> {
        self.player(p)
            .hand
            .iter()
            .filter(|c| **c != this)
            .map(|c| (*c, self.zone_characteristics(*c, &self.objects[*c])))
            .collect()
    }

    fn untapped_creatures(&self, p: PlayerId) -> Vec<(ObjId, Characteristics)> {
        self.creatures_of(p)
            .filter(|c| !self.objects[*c].tapped)
            .filter_map(|c| Some((c, self.characteristics(c)?)))
            .collect()
    }

    fn exiled_for_part(&self, this: ObjId, creature: bool) -> Vec<ObjId> {
        self.exiled_with(this)
            .filter(|c| {
                !creature
                    || self
                        .zone_characteristics(*c, &self.objects[*c])
                        .is_creature()
            })
            .collect()
    }

    fn graveyards_with_two_creatures(&self) -> Vec<Vec<ObjId>> {
        self.players_in_game()
            .map(|q| {
                self.player(q)
                    .graveyard
                    .iter()
                    .copied()
                    .filter(|c| {
                        self.zone_characteristics(*c, &self.objects[*c])
                            .is_creature()
                    })
                    .collect::<Vec<_>>()
            })
            .filter(|g| g.len() >= 2)
            .collect()
    }

    fn velocity(&self, this: ObjId) -> i32 {
        self.objects.get(this).map_or(0, |o| {
            i32::try_from(o.counters(CounterKind::Velocity)).unwrap_or(i32::MAX / 4)
        })
    }

    /// The instant and sorcery spells `p` controls, copies too.
    fn own_instants_and_sorceries(&self, p: PlayerId) -> Vec<ObjId> {
        self.stack
            .iter()
            .copied()
            .filter(|id| {
                let o = &self.objects[*id];
                o.controller == p && !matches!(o.kind, ObjKind::Ability) && {
                    let t = self.characteristics_or_lki(*id).map(|c| c.types);
                    t.is_some_and(|t| {
                        t.contains(CardType::Instant) || t.contains(CardType::Sorcery)
                    })
                }
            })
            .collect()
    }

    /// The historic cards (CR 700.6) in `p`'s graveyard.
    fn historic_cards(&self, p: PlayerId) -> Vec<ObjId> {
        let saga = self.pool.subtype_lookup("Saga");
        self.player(p)
            .graveyard
            .iter()
            .copied()
            .filter(|c| {
                let k = self.zone_characteristics(*c, &self.objects[*c]);
                k.types.contains(CardType::Artifact)
                    || k.supertypes.contains(Supertype::Legendary)
                    || saga.is_some_and(|s| k.has_subtype(s))
            })
            .collect()
    }

    /// "other artifact creatures and/or Vehicles you control".
    fn mechtitan_parts(&self, p: PlayerId, this: ObjId) -> Vec<ObjId> {
        let vehicle = self.pool.subtype_lookup("Vehicle");
        self.permanents_of(p)
            .filter(|id| {
                *id != this
                    && self.characteristics(*id).is_some_and(|c| {
                        c.is_creature() && c.types.contains(CardType::Artifact)
                            || vehicle.is_some_and(|v| c.has_subtype(v))
                    })
            })
            .collect()
    }

    /// Half the lands `p` controls, rounded up (CR 107.1a), counted among
    /// all of them.
    fn half_lands(&self, p: PlayerId) -> usize {
        self.permanents_of(p)
            .filter(|id| self.characteristics(*id).is_some_and(|c| c.is_land()))
            .count()
            .div_ceil(2)
    }

    /// The permanents `p` could sacrifice for a part of a spell's or
    /// ability's cost.
    fn sacrificable(&self, p: PlayerId, ok: impl Fn(&Characteristics) -> bool) -> Vec<ObjId> {
        self.permanents_of(p)
            .filter(|id| {
                self.may_sacrifice_for(*id, PaidFor::CastOrActivate)
                    && self.characteristics(*id).is_some_and(|c| ok(&c))
            })
            .collect()
    }

    fn creatures_named(&self, p: PlayerId, name: &str, this: ObjId) -> Vec<ObjId> {
        let mut own = self.sacrificable(p, Characteristics::is_creature);
        own.retain(|c| *c != this && self.name_of(*c) == name);
        own
    }

    /// The other artifacts `p` controls with that name.
    fn artifacts_named(&self, p: PlayerId, name: &str, this: ObjId) -> Vec<ObjId> {
        self.permanents_of(p)
            .filter(|c| {
                *c != this
                    && self.name_of(*c) == name
                    && self
                        .characteristics(*c)
                        .is_some_and(|x| x.types.contains(CardType::Artifact))
            })
            .collect()
    }

    fn is_island(&self, c: &Characteristics) -> bool {
        self.pool
            .subtype_lookup("Island")
            .is_some_and(|s| c.has_subtype(s))
    }

    fn plus_or_charge_holders(&self, p: PlayerId) -> Vec<ObjId> {
        self.battlefield
            .iter()
            .copied()
            .filter(|c| {
                let o = &self.objects[*c];
                o.controller == p
                    && (o.counters(CounterKind::PlusOnePlusOne) > 0
                        || o.counters(CounterKind::Charge) > 0)
            })
            .collect()
    }

    fn pay_plus_or_charge(&mut self, p: PlayerId, this: ObjId) {
        let cands = self.plus_or_charge_holders(p);
        for c in self.choose_cost_picks(p, cands, 1, None, false) {
            let kinds: Vec<(CounterKind, &str)> = [
                (CounterKind::PlusOnePlusOne, "remove a +1/+1 counter"),
                (CounterKind::Charge, "remove a charge counter"),
            ]
            .into_iter()
            .filter(|(k, _)| self.objects[c].counters(*k) > 0)
            .collect();
            let k = if kinds.len() > 1 {
                let def = self.objects[this].def;
                self.choose_mid_labeled(
                    p,
                    DecisionKind::ChooseOption { def },
                    (0..kinds.len()).map(Choice::Mode).collect(),
                    kinds.iter().map(|(_, t)| (*t).to_string()).collect(),
                )
            } else {
                0
            };
            self.remove_counters(c, kinds[k].0, 1);
        }
    }

    /// 1 life for each card in `p`'s hand.
    fn hand_life(&self, p: PlayerId) -> i32 {
        i32::try_from(self.player(p).hand.len()).unwrap_or(i32::MAX)
    }

    fn loyalty_holders(&self, p: PlayerId) -> Vec<ObjId> {
        self.battlefield
            .iter()
            .copied()
            .filter(|c| {
                let o = &self.objects[*c];
                o.controller == p
                    && o.counters(CounterKind::Loyalty) > 0
                    && self
                        .characteristics(*c)
                        .is_some_and(|ch| ch.types.contains(CardType::Planeswalker))
            })
            .collect()
    }

    /// The loyalty counters among `p`'s planeswalkers.
    pub(super) fn loyalty_total(&self, p: PlayerId) -> u32 {
        self.loyalty_holders(p)
            .into_iter()
            .map(|c| self.objects[c].counters(CounterKind::Loyalty))
            .sum()
    }

    /// `n` loyalty counters from among `p`'s planeswalkers, one at a time,
    /// each from one of the player's choice.
    fn pay_loyalty(&mut self, p: PlayerId, n: u32) {
        for _ in 0..n {
            let cands = self.loyalty_holders(p);
            for c in self.choose_cost_picks(p, cands, 1, None, false) {
                self.remove_counters(c, CounterKind::Loyalty, 1);
            }
        }
    }

    /// The creature cards in `p`'s graveyard whose mana cost they can pay
    /// (X being 0), never one with none (CR 118.6).
    fn graveyard_creatures_payable(&self, p: PlayerId, this: ObjId) -> Vec<ObjId> {
        let ps = self.player(p);
        let sources = self.mana_sources(p);
        ps.graveyard
            .iter()
            .copied()
            .filter(|c| {
                let def = self.pool.get(self.objects[*c].card);
                *c != this
                    && self.characteristics(*c).is_some_and(|ch| ch.is_creature())
                    // A land has no mana cost to pay (CR 202.1b, 118.6).
                    && !def.no_mana_cost
                    && !def.is_land()
                    && self.payable(p, &sources, &ps.mana_pool, &def.mana_req, ps.life, None)
            })
            .collect()
    }

    fn two() -> crate::mana::ManaRequirement {
        crate::mana::ManaRequirement {
            generic: 2,
            ..crate::mana::ManaRequirement::default()
        }
    }

    fn two_payable(&self, p: PlayerId) -> bool {
        let ps = self.player(p);
        self.payable(
            p,
            &self.mana_sources(p),
            &ps.mana_pool,
            &Self::two(),
            ps.life,
            None,
        )
    }
}
