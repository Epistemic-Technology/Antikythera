//! What the parts of a total cost other than its mana take, and what that
//! leaves for the mana (CR 118.3, 601.2h).
//!
//! A cost is paid only by a player who has what every part of it takes: a
//! Treasure sacrificed for its mana isn't there to be sacrificed for
//! bargain, a creature tapped for mana doesn't crew, and life paid to a Mana
//! Confluence is gone when "Pay 2 life" is paid. `rest_held` works out what
//! has to be kept for the other parts, as little as will do, and every check
//! of the mana and every payment leaves that aside (`Barred`). An offer and
//! the payment that follows it ask the same functions.

use smallvec::SmallVec;

use super::payment::{Barred, CrewWay, Held};
use super::{CostBasis, Sources, Spend};
use crate::card::{AbilityDef, ActivatedAbility, Cost, PaidFor, SacCost};
use crate::ids::{ObjId, PlayerId};
use crate::mana::ManaRequirement;
use crate::state::{AltCast, GameState, ObjKind, Zone};

/// Most permanents whose subsets are tried for what a cost must keep.
const MAX_TRIED: usize = 12;

/// The subsets of the first `MAX_TRIED` of `all`, the smallest first.
fn subsets(all: &[ObjId]) -> impl Iterator<Item = SmallVec<[ObjId; 4]>> + '_ {
    let n = all.len().min(MAX_TRIED);
    (0..=n).flat_map(move |size| {
        (0u32..(1u32 << n))
            .filter(move |mask| mask.count_ones() as usize == size)
            .map(move |mask| {
                all.iter()
                    .take(n)
                    .enumerate()
                    .filter(|(i, _)| (mask >> i) & 1 == 1)
                    .map(|(_, id)| *id)
                    .collect()
            })
    })
}

impl Held {
    fn leaving_too(&self, more: &[ObjId]) -> Held {
        let mut all = self.clone();
        all.leaving.extend_from_slice(more);
        all
    }
}

impl GameState {
    /// What `cost`, paid for `source` with X as `x`, needs kept beside what
    /// `held` keeps already: the permanents it sacrifices, returns or
    /// exiles (`sacrifice` one of them if chosen) and the cards it discards
    /// (`discard`), where those would otherwise make mana by leaving. `None`
    /// if the mana can't be paid without them (`pays`). Life and what is
    /// tapped are the caller's.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::engine) fn rest_held(
        &self,
        p: PlayerId,
        cost: &Cost,
        source: ObjId,
        x: u32,
        (sacrifice, discard): (Option<ObjId>, Option<ObjId>),
        held: &Held,
        pays: &dyn Fn(&Held) -> bool,
    ) -> Option<Held> {
        let mut held = held.clone();
        if let Some(SacCost::Filter(f)) = &cost.sacrifice
            && cost.gives_up_chosen()
            && cost.sacrifice_any != 5
        {
            let n = if cost.sacrifice_any > 0 {
                x as usize
            } else {
                cost.chosen_count()
            };
            if n > 0 {
                let mut cands = self.sacrifice_candidates(
                    p,
                    f,
                    source,
                    cost.sacrifices_for(PaidFor::CastOrActivate),
                );
                cands.retain(|c| !held.leaving.contains(c));
                let keep =
                    self.cost_reserve(&cands, n, sacrifice, |keep| pays(&held.leaving_too(keep)))?;
                held.leaving.extend(keep);
            }
        }
        // "Exile one or more other artifacts you control with total mana value
        // X": enough of them are left to make the total.
        if let Some(SacCost::Filter(f)) = &cost.sacrifice
            && cost.sacrifice_any == 5
            && (1..64).contains(&x)
        {
            let cands = self.sacrifice_candidates(p, f, source, None);
            let (own, other): (Vec<ObjId>, Vec<ObjId>) =
                cands.into_iter().partition(|c| self.leaves_for_mana(*c));
            if !own.is_empty() {
                let add = |sums: u64, c: &ObjId| match self.mana_value(&self.objects[*c]) {
                    mv @ 0..64 => sums | (sums << mv),
                    _ => sums,
                };
                let plain = other.iter().fold(1u64, add);
                let keep = subsets(&own).find(|keep| {
                    keep.iter().fold(plain, add) & (1u64 << x) != 0
                        && (keep.is_empty() || pays(&held.leaving_too(keep)))
                })?;
                held.leaving.extend(keep);
            }
        }
        let n = cost.discard as usize + if cost.discard_x { x as usize } else { 0 };
        if n > 0 && self.hand_mana_cards > 0 {
            let mut cands = self.discard_candidates(p, cost.discard_filter.as_ref(), source);
            cands.retain(|c| !held.leaving.contains(c));
            let keep =
                self.cost_reserve(&cands, n, discard, |keep| pays(&held.leaving_too(keep)))?;
            held.leaving.extend(keep);
        }
        // "Sacrifice a Swamp and a Forest"; craft's materials.
        let lists: Vec<Vec<ObjId>> = match (cost.sac_also.as_deref(), cost.craft.as_deref()) {
            (Some(fs), _) => fs
                .iter()
                .map(|f| self.sac_also_candidates(p, f, cost, source))
                .collect(),
            (None, Some(craft)) => craft
                .materials
                .iter()
                .map(|f| self.craft_candidates(p, f, source))
                .collect(),
            (None, None) => Vec::new(),
        };
        if !lists.is_empty() {
            // A card sacrificed for its mana is in the graveyard for craft to
            // exile; a token isn't a card (CR 108.2b, 702.167a).
            let gone = |c: ObjId| {
                let o = &self.objects[c];
                self.leaves_for_mana(c)
                    && (cost.sac_also.is_some() || o.kind == ObjKind::Token || o.owner != p)
            };
            let keep = self.lists_reserve(&lists, gone, |keep| pays(&held.leaving_too(keep)))?;
            held.leaving.extend(keep);
        }
        Some(held)
    }

    /// `cost_reserve` for a cost that takes a different object from each of
    /// `lists`, those that are `gone` once they make mana.
    fn lists_reserve(
        &self,
        lists: &[Vec<ObjId>],
        gone: impl Fn(ObjId) -> bool,
        pays: impl Fn(&[ObjId]) -> bool,
    ) -> Option<SmallVec<[ObjId; 4]>> {
        let mut own: Vec<ObjId> = Vec::new();
        for c in lists.iter().flatten() {
            if !own.contains(c) && gone(*c) {
                own.push(*c);
            }
        }
        if own.is_empty() {
            return Some(SmallVec::new());
        }
        let fits = |keep: &[ObjId]| {
            let left: Vec<Vec<ObjId>> = lists
                .iter()
                .map(|l| {
                    l.iter()
                        .copied()
                        .filter(|c| !own.contains(c) || keep.contains(c))
                        .collect()
                })
                .collect();
            GameState::craft_assign(&left, 0, &mut Vec::new())
        };
        subsets(&own).find(|keep| fits(keep) && (keep.is_empty() || pays(keep)))
    }

    /// What the activation cost of `source`'s ability `ab` takes beside its
    /// mana, X as `x` (`rest_held`), with its life, and the source where it
    /// taps or gives itself up. A creature whose counter the cost removes
    /// isn't tapped for mana by an ability that would remove it first.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::engine) fn ability_held(
        &self,
        p: PlayerId,
        source: ObjId,
        ab: &ActivatedAbility,
        x: u32,
        chosen: (Option<ObjId>, Option<ObjId>),
        pays: &dyn Fn(&Held) -> bool,
    ) -> Option<Held> {
        let cost = &ab.cost;
        let mut held = Held {
            life: cost.life + if cost.life_x { x } else { 0 },
            ..Held::default()
        };
        if cost.tap {
            held.tapped.push(source);
        }
        if super::leaves_as_cost(ab) {
            held.leaving.push(source);
        }
        let held = self.rest_held(p, cost, source, x, chosen, &held, pays)?;
        if let Some((kind, n)) = cost.remove_counters
            && cost.remove_from_creature
        {
            let cands: Vec<ObjId> = self
                .creatures_of(p)
                .filter(|c| self.objects[*c].counters(kind) >= n)
                .collect();
            let spends = |c: ObjId| {
                self.has_mana_ability_now(c)
                    && self.characteristics(c).is_some_and(|ch| {
                        ch.abilities.iter().any(|a| {
                            matches!(self.pool.ability(*a), AbilityDef::Activated(ab)
                            if ab.is_mana_ability()
                                && ab.cost.remove_counters.is_some_and(|(k, m)| {
                                    k == kind && self.objects[c].counters(kind) < n + m
                                }))
                        })
                    })
            };
            if !cands.is_empty() && cands.iter().all(|c| spends(*c)) {
                return cands.into_iter().find_map(|c| {
                    let mut with = held.clone();
                    with.tapped.push(c);
                    pays(&with).then_some(with)
                });
            }
        }
        Some(held)
    }

    /// Whether the mana `req` of `source`'s ability `ab` can be paid from
    /// `sources` with the rest of its cost (`ability_held`).
    #[allow(clippy::too_many_arguments)]
    pub(in crate::engine) fn ability_rest_payable(
        &self,
        p: PlayerId,
        source: ObjId,
        ab: &ActivatedAbility,
        x: u32,
        chosen: (Option<ObjId>, Option<ObjId>),
        sources: &Sources,
        req: &ManaRequirement,
    ) -> bool {
        let ps = self.player(p);
        let pays = |held: &Held| {
            let barred = held.barred(Some(source));
            self.payable_barred(p, sources, &ps.mana_pool, req, ps.life, barred)
        };
        self.ability_held(p, source, ab, x, chosen, &pays)
            .is_some_and(|held| pays(&held))
    }

    /// Whether `p` can pay for the ability `ab` of the card `id`, in a
    /// hand, a graveyard or exile, from `sources` and mana for abilities
    /// only, with the rest of its cost, `chosen` for it.
    pub(in crate::engine) fn ability_offer_payable(
        &self,
        p: PlayerId,
        id: ObjId,
        ab: &ActivatedAbility,
        sources: &Sources,
        chosen: (Option<ObjId>, Option<ObjId>),
    ) -> bool {
        let req = self.activation_mana(id, ab, p);
        let chars = self.characteristics(id);
        let spend = Spend::Ability(chars.as_ref(), self.ability_ways(id, ab));
        if !ab.cost.takes_beside_mana() {
            return self.payable_for(p, sources, &req, spend);
        }
        let all = self
            .restricted_mana_possible()
            .then(|| self.with_restricted(p, sources, spend.paying(&req)))
            .flatten();
        let from = all.as_ref().unwrap_or(sources);
        self.ability_rest_payable(p, id, ab, 0, chosen, from, &req)
    }

    /// Those of `cands` that could be chosen for the ability `ab` of the
    /// card `id`, to sacrifice or (`discarding`) to discard, with the mana
    /// still payable (`ability_offer_payable`).
    #[allow(clippy::too_many_arguments)]
    pub(in crate::engine) fn offer_spared(
        &self,
        p: PlayerId,
        id: ObjId,
        ab: &ActivatedAbility,
        sources: &Sources,
        mut cands: Vec<ObjId>,
        discarding: bool,
    ) -> Vec<ObjId> {
        cands.retain(|c| {
            let chosen = if discarding {
                (None, Some(*c))
            } else {
                (Some(*c), None)
            };
            !self.leaves_for_mana(*c) || self.ability_offer_payable(p, id, ab, sources, chosen)
        });
        cands
    }

    /// Whether `req` can be paid with the creatures `crew` tapped for
    /// `source`'s ability `ab` as well as the rest of its cost.
    pub(in crate::engine) fn tapping_pays(
        &self,
        p: PlayerId,
        source: ObjId,
        ab: &ActivatedAbility,
        sources: &Sources,
        req: &ManaRequirement,
        crew: &[ObjId],
    ) -> bool {
        let mut tapped: SmallVec<[ObjId; 4]> = crew.iter().copied().collect();
        if ab.cost.tap {
            tapped.push(source);
        }
        let ps = self.player(p);
        let barred = Barred {
            source: Some(source),
            leaving: &[],
            tapped: &tapped,
            life: ab.cost.life,
        };
        self.payable_barred(p, sources, &ps.mana_pool, req, ps.life, barred)
    }

    /// Whether `spell`, being cast with X as `x`, can pay `req` from
    /// `sources` with the rest of its cost (`spell_held`).
    pub(in crate::engine) fn spell_rest_payable(
        &self,
        spell: ObjId,
        x: u32,
        chosen: (Option<ObjId>, Option<ObjId>),
        sources: &Sources,
        req: &ManaRequirement,
    ) -> bool {
        let p = self.objects[spell].controller;
        let ps = self.player(p);
        let pays = |held: &Held| {
            self.payable_barred(p, sources, &ps.mana_pool, req, ps.life, held.barred(None))
        };
        pays(&self.spell_held(spell, x, chosen, &pays))
    }

    /// The filter of "Spend only mana produced by creatures to cast this
    /// spell", where it holds for the way `spell` is cast (CR 106.6).
    pub(in crate::engine) fn spends_only(&self, spell: ObjId) -> Option<&crate::card::ObjFilter> {
        let o = &self.objects[spell];
        self.pool
            .get(o.def)
            .spend_from
            .as_ref()
            .filter(|(_, this_way)| !*this_way || o.alt == AltCast::AltCost)
            .map(|(f, _)| &**f)
    }

    /// Whether `spell`'s mana cost `req` can be paid from `sources` as its
    /// payment would: with the pool, unless it may be paid only with some
    /// permanents' mana.
    pub(in crate::engine) fn cast_pays(
        &self,
        spell: ObjId,
        req: &ManaRequirement,
        sources: &Sources,
        barred: Barred<'_>,
    ) -> bool {
        let p = self.objects[spell].controller;
        let ps = self.player(p);
        if let Some(from) = self.spends_only(spell) {
            let only = self.sources_only_from(p, from, sources);
            let none = crate::mana::ManaPool::default();
            return self.payable_barred(p, &only, &none, req, ps.life, barred);
        }
        self.payable_barred(p, sources, &ps.mana_pool, req, ps.life, barred)
    }

    /// The life `spell`, being cast, costs beside its mana: its own, and
    /// for its targets (CR 601.2f, 119.4).
    pub(in crate::engine) fn spell_life(&self, spell: ObjId) -> u32 {
        self.spell_life_at(spell, self.x_of(spell))
    }

    /// `spell_life` with X as `x`.
    pub(in crate::engine) fn spell_life_at(&self, spell: ObjId, x: u32) -> u32 {
        self.life_owed_at(spell, x)
            + if self.pool.targeted_life {
                self.targets_life(spell, None)
            } else {
                0
            }
    }

    /// The life the way `b` casts its spell costs beside its mana: an
    /// alternative cost's (Bolas's Citadel's, "Pay 1 life" of Force of
    /// Will) or a flashback cost's. Not an additional cost's.
    #[inline]
    pub(in crate::engine) fn way_life(&self, b: &CostBasis, changers: &[ObjId]) -> u32 {
        let life = match b.alt {
            AltCast::PayLife if b.stack => self.mana_value(&self.objects[b.id]),
            AltCast::PayLife => b.def.mana_cost.mana_value(),
            AltCast::Warp => u32::from(b.def.warp_life),
            AltCast::AltCost => self
                .pool
                .get(self.objects[b.id].card)
                .alt_cost
                .as_ref()
                .map_or(0, |a| a.cost.life),
            AltCast::Granted => self
                .granted_alt(b.p, b.def, b.id, changers, b.stack)
                .map_or(0, |g| g.2.life),
            _ => 0,
        };
        let back = b.flashback && !matches!(b.alt, AltCast::Flashback | AltCast::Free);
        life + b
            .def
            .flashback
            .as_deref()
            .filter(|_| back)
            .map_or(0, |fb| fb.life)
    }

    /// What the total cost of `spell`, being cast, takes beside its mana,
    /// with `chosen` the permanent and card chosen for it already. Its
    /// bargain, casualty and conspire permanents aren't repeated here
    /// (`GameState::to_leave`, `to_tap`). Where the mana can't be paid with
    /// all of that kept (`pays`), it is kept all the same: the cast is then
    /// illegal.
    pub(in crate::engine) fn spell_held(
        &self,
        spell: ObjId,
        x: u32,
        chosen: (Option<ObjId>, Option<ObjId>),
        pays: &dyn Fn(&Held) -> bool,
    ) -> Held {
        let o = &self.objects[spell];
        let p = o.controller;
        let mut held = Held {
            life: self.spell_life_at(spell, x),
            ..Held::default()
        };
        let main = self.chosen_cost_of(spell);
        // Beside a granted cost, or the discard of retrace or jump-start,
        // the additional cost's too (CR 118.9d).
        let own = matches!(
            o.alt,
            AltCast::Granted | AltCast::Retrace | AltCast::JumpStart
        )
        .then(|| self.own_additional_of(spell).clone())
        .filter(|c| *c != main);
        let rider = self
            .grave_cast_spells
            .iter()
            .find(|(s, _)| *s == spell)
            .map(|(_, r)| r.cost());
        for (i, c) in std::iter::once(&main)
            .chain(own.as_ref())
            .chain(rider.as_ref())
            .enumerate()
        {
            let chosen = if i == 0 { chosen } else { (None, None) };
            held = self
                .rest_held(p, c, spell, x, chosen, &held, pays)
                .or_else(|| self.rest_held(p, c, spell, x, chosen, &held, &|_| true))
                .unwrap_or(held);
        }
        let n = self.pool.get(o.def).teamwork;
        if o.cast.teamwork()
            && let Some(cs) = self.teamwork_held(p, n, |cs| {
                let mut with = held.clone();
                with.tapped.extend_from_slice(cs);
                pays(&with)
            })
        {
            held.tapped.extend(cs);
        }
        held
    }

    /// Whether `spell`, being cast, could pay `req` with its costs as
    /// chosen so far and `leaving` and `tapped` given up too, or couldn't
    /// have paid it anyway (what is still to be chosen may lower it).
    pub(in crate::engine) fn mana_spares(
        &self,
        spell: ObjId,
        req: &ManaRequirement,
        leaving: &[ObjId],
        tapped: &[ObjId],
    ) -> bool {
        let p = self.objects[spell].controller;
        let sources = self.spell_sources(spell);
        let ps = self.player(p);
        let life = self.spell_life(spell);
        let pays = |leaving: &[ObjId], tapped: &[ObjId]| {
            let barred = Barred {
                source: None,
                leaving,
                tapped,
                life,
            };
            self.payable_barred(p, &sources, &ps.mana_pool, req, ps.life, barred)
        };
        pays(leaving, tapped) || !pays(&[], &[])
    }

    /// CR 702.166a: the permanents `spell`'s caster could sacrifice to
    /// bargain it: not one whose mana, made by sacrificing it, the
    /// bargained spell needs.
    pub(in crate::engine) fn bargain_options(&self, spell: ObjId) -> Vec<ObjId> {
        let mut out = self.bargain_candidates(self.objects[spell].controller);
        out.retain(|c| !self.bargains.contains(&(spell, *c)));
        if out.iter().any(|c| self.leaves_for_mana(*c)) {
            let req = self.requirements_with(spell, |c| c.set_bargained(true));
            self.retain_spared(spell, &req, &mut out);
        }
        out
    }

    /// Keep those of `out` that `spell` can give up and still pay `req`.
    pub(in crate::engine) fn retain_spared(
        &self,
        spell: ObjId,
        req: &ManaRequirement,
        out: &mut Vec<ObjId>,
    ) {
        out.retain(|c| !self.leaves_for_mana(*c) || self.mana_spares(spell, req, &[*c], &[]));
    }

    /// What `spell`'s caster could sacrifice for its buyback ("Buyback—
    /// Sacrifice two Islands"), beside those chosen for it already, with
    /// the mana still paid and enough others for the rest.
    pub(in crate::engine) fn buyback_options(&self, spell: ObjId) -> Vec<ObjId> {
        let o = &self.objects[spell];
        let def = self.pool.get(o.def);
        let Some(f) = def.buyback_sacrifice.as_deref() else {
            return Vec::new();
        };
        let why = Some(PaidFor::CastOrActivate);
        let mut all = self.sacrifice_candidates(o.controller, f, spell, why);
        let before = all.len();
        all.retain(|c| !self.bargains.contains(&(spell, *c)));
        let need = usize::from(def.buyback_sacrifices.max(1)).saturating_sub(before - all.len());
        if all.len() < need {
            return Vec::new();
        }
        if !all.iter().any(|c| self.leaves_for_mana(*c)) {
            return all;
        }
        let req = self.requirements_with(spell, |c| c.set_bought_back(true));
        all.iter()
            .copied()
            .filter(|c| {
                self.cost_reserve(&all, need, Some(*c), |keep| {
                    self.mana_spares(spell, &req, keep, &[])
                })
                .is_some()
            })
            .collect()
    }

    /// Creatures with total power `need` or more among `cands`, tapping
    /// which leaves the mana payable (`ok`): `first` if it does, else the
    /// fewest that do.
    fn power_picks(
        cands: &[(ObjId, u32)],
        need: u32,
        first: SmallVec<[ObjId; 4]>,
        ok: impl Fn(&[ObjId]) -> bool,
    ) -> Option<SmallVec<[ObjId; 4]>> {
        let power = |id: &ObjId| cands.iter().find(|(c, _)| c == id).map_or(0, |(_, n)| *n);
        if first.iter().map(power).sum::<u32>() >= need && ok(&first) {
            return Some(first);
        }
        let mut by: Vec<(ObjId, u32)> = cands.iter().copied().filter(|(_, n)| *n > 0).collect();
        by.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
        let ids: Vec<ObjId> = by.iter().map(|(id, _)| *id).collect();
        subsets(&ids).find(|set| {
            let total: u32 = set.iter().map(power).sum();
            // One it can do without only takes more mana away.
            total >= need && set.iter().all(|c| total - power(c) < need) && ok(set)
        })
    }

    /// The creatures that crew or saddle `vehicle` with total power `need`,
    /// `taken` among them already, and leave the rest of the cost payable.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn crew_picks(
        &self,
        p: PlayerId,
        vehicle: ObjId,
        need: u32,
        way: CrewWay,
        taken: &[ObjId],
        ok: impl Fn(&[ObjId]) -> bool,
    ) -> Option<SmallVec<[ObjId; 4]>> {
        let mut cands = self.crew_candidates(p, vehicle, way);
        let have: u32 = cands
            .iter()
            .filter(|(c, _)| taken.contains(c))
            .map(|(_, n)| n)
            .sum();
        cands.retain(|(c, _)| !taken.contains(c));
        let need = need.saturating_sub(have);
        let first = if taken.is_empty() {
            self.crew_choice(p, vehicle, need, way)
        } else {
            SmallVec::new()
        };
        let with = |more: &[ObjId]| {
            let mut all: SmallVec<[ObjId; 4]> = taken.iter().copied().collect();
            all.extend_from_slice(more);
            all
        };
        Self::power_picks(&cands, need, first, |more| ok(&with(more))).map(|m| with(&m))
    }

    /// The creatures teamwork `n` could tap with the mana still payable
    /// (`pays`), `teamwork_tappers`' own if they do.
    pub(in crate::engine) fn teamwork_held(
        &self,
        p: PlayerId,
        n: u8,
        pays: impl Fn(&[ObjId]) -> bool,
    ) -> Option<SmallVec<[ObjId; 4]>> {
        let first = self.teamwork_tappers(p, n)?;
        let cands: Vec<(ObjId, u32)> = self
            .creatures_of(p)
            .filter(|id| !self.objects[*id].tapped)
            .filter_map(|id| {
                let power = self.characteristics(id)?.power;
                Some((id, u32::try_from(power).unwrap_or(0)))
            })
            .collect();
        Self::power_picks(&cands, u32::from(n), first.into(), pays)
    }

    /// Whether `spell`'s caster could tap creatures for its teamwork `n`
    /// and still pay the mana.
    pub(in crate::engine) fn teamwork_payable(&self, spell: ObjId, n: u8) -> bool {
        let req = self.requirements_with(spell, |c| c.set_teamwork(true));
        self.teamwork_held(self.objects[spell].controller, n, |cs| {
            self.mana_spares(spell, &req, &[], cs)
        })
        .is_some()
    }

    /// Of `cands`, those that can be tapped for conspire as one of `left`
    /// still to be chosen, the mana payable without them all (CR 702.78a).
    pub(in crate::engine) fn conspire_spared(
        &self,
        spell: ObjId,
        cands: Vec<ObjId>,
        left: usize,
    ) -> Vec<ObjId> {
        if left == 0 || cands.len() < left {
            return Vec::new();
        }
        let req = self.open_requirements(spell, 0);
        let ok = |set: &[ObjId]| self.mana_spares(spell, &req, &[], set);
        cands
            .iter()
            .copied()
            .filter(|c| {
                let others: Vec<ObjId> = cands.iter().copied().filter(|d| d != c).collect();
                let with = |more: &[ObjId]| {
                    let mut all: SmallVec<[ObjId; 4]> = smallvec::smallvec![*c];
                    all.extend_from_slice(more);
                    all
                };
                // Those that make no mana come first.
                ok(&with(&others[..left - 1]))
                    || subsets(&others)
                        .filter(|set| set.len() == left - 1)
                        .any(|set| ok(&with(&set)))
            })
            .collect()
    }

    /// The cards of `p`'s graveyard that the cost of casting `id` `alt`'s
    /// way exiles beside delve, by part: how many, and which could be. Each
    /// part takes cards of its own (CR 118.3, 601.2h).
    pub(in crate::engine) fn grave_parts(
        &self,
        p: PlayerId,
        id: ObjId,
        def: &crate::card::CardDef,
        alt: AltCast,
        x: u32,
    ) -> SmallVec<[(usize, SmallVec<[ObjId; 8]>); 2]> {
        let mut parts = SmallVec::new();
        let given = alt == AltCast::GrantedEscape || alt == AltCast::Escape && def.escape.is_none();
        let escape = if given {
            self.granted_escape(id)
        } else if alt == AltCast::Escape {
            def.escape.as_deref().filter(|e| e.2 == 0).map(|e| e.1)
        } else {
            None
        };
        if let Some(n) = escape.filter(|n| *n > 0) {
            let others = self.graveyard_no_tokens(p).into_iter();
            parts.push((n as usize, others.filter(|c| *c != id).collect()));
        }
        let alt_cost = def.alt_cost.as_deref().filter(|_| alt == AltCast::AltCost);
        let back = def.flashback.as_deref().filter(|_| {
            self.objects[id].cast.flashback() && !matches!(alt, AltCast::Flashback | AltCast::Free)
        });
        for c in std::iter::once(&def.additional)
            .chain(alt_cost.map(|a| &a.cost))
            .chain(back)
        {
            if let Some(g) = &c.exile_cards
                && !g.any
            {
                let n = if g.x { x } else { g.n } as usize;
                if n > 0 {
                    parts.push((n, self.exile_candidates(p, g, id)));
                }
            }
        }
        parts
    }

    /// One card for each that `parts` (`grave_parts`) exile, all different
    /// and none of `gone`; `None` if there aren't enough.
    pub(in crate::engine) fn grave_kept(
        parts: &[(usize, SmallVec<[ObjId; 8]>)],
        gone: &[ObjId],
    ) -> Option<Vec<ObjId>> {
        // The part with the least to choose from first.
        let mut order: SmallVec<[&(usize, SmallVec<[ObjId; 8]>); 2]> = parts.iter().collect();
        order.sort_by_key(|(_, cards)| cards.len());
        let mut kept: Vec<ObjId> = Vec::new();
        for (n, cards) in order {
            let free = cards
                .iter()
                .copied()
                .filter(|c| !gone.contains(c) && !kept.contains(c));
            let take: Vec<ObjId> = free.take(*n).collect();
            if take.len() < *n {
                return None;
            }
            kept.extend(take);
        }
        Some(kept)
    }

    /// The cards in `p`'s graveyard: not a token there until state-based
    /// actions are next checked, sacrificed for mana (CR 108.2b, 704.5d).
    pub(in crate::engine) fn graveyard_no_tokens(&self, p: PlayerId) -> Vec<ObjId> {
        let cards = self.player(p).graveyard.iter().copied();
        cards
            .filter(|c| self.objects[*c].kind == ObjKind::Card)
            .collect()
    }

    /// Take the graveyard cards the other parts of the cost exile
    /// (`grave_parts`) out of `sources`, where delve listed them.
    pub(in crate::engine) fn spare_from_delve(
        &self,
        sources: &mut Sources,
        p: PlayerId,
        id: ObjId,
        def: &crate::card::CardDef,
        alt: AltCast,
        x: u32,
    ) {
        let parts = self.grave_parts(p, id, def, alt, x);
        if !parts.is_empty() {
            let kept = Self::grave_kept(&parts, &[]).unwrap_or_default();
            sources.retain(|(c, _)| !kept.contains(c));
        }
    }

    /// Of the graveyard cards `cands`, those `spell` can exile for one part
    /// of its cost with enough left for the others, `parts`.
    pub(in crate::engine) fn grave_spared(
        parts: &[(usize, SmallVec<[ObjId; 8]>)],
        cands: &[ObjId],
    ) -> Vec<ObjId> {
        let spares = |c: &ObjId| Self::grave_kept(parts, &[*c]).is_some();
        cands.iter().copied().filter(spares).collect()
    }

    /// CR 702.138a: exile the `n` other cards escape asks for, each the
    /// caster's choice (unanswered, the oldest), leaving those the spell's
    /// own costs exile too (Corpse Lunge's creature card).
    pub(in crate::engine) fn pay_escape_exile(&mut self, p: PlayerId, spell: ObjId, n: usize) {
        let def = std::sync::Arc::clone(&self.pool);
        let def = def.get(self.objects[spell].def);
        let mut parts = self.grave_parts(p, spell, def, AltCast::None, self.x_of(spell));
        parts.retain(|(_, cards)| !cards.is_empty());
        if parts.is_empty() || Self::grave_kept(&parts, &[]).is_none() {
            let cands = self.graveyard_no_tokens(p);
            for id in self.choose_cost_picks(p, cands, n, None, false) {
                self.move_object(id, Zone::Exile, true);
            }
            return;
        }
        for left in (1..=n).rev() {
            for (_, cards) in &mut parts {
                cards.retain(|c| self.player(p).graveyard.contains(c));
            }
            let all = self.graveyard_no_tokens(p);
            let cands = Self::grave_spared(&parts, &all);
            // With no more than are needed, nothing is asked.
            let kept = parts.iter().map(|(n, _)| n).sum::<usize>();
            let first = (all.len() <= left + kept)
                .then(|| cands.first().copied())
                .flatten();
            for id in self.choose_cost_picks(p, cands, 1, first, false) {
                self.move_object(id, Zone::Exile, true);
            }
        }
    }

    /// How many cards retrace's or jump-start's discard takes from the hand
    /// beside `spell`'s own costs.
    pub(in crate::engine) fn rider_discards(&self, spell: ObjId) -> usize {
        let way = super::grants::granted_way_additional(self.objects[spell].alt)
            .map_or(0, |c| c.discard as usize);
        let rider = self
            .grave_cast_spells
            .iter()
            .find(|(s, _)| *s == spell)
            .map_or(0, |(_, r)| r.cost().discard as usize);
        way + rider
    }

    /// Whether `id` is a card in a hand with a mana ability that exiles it
    /// (Simian Spirit Guide).
    pub(in crate::engine) fn exiled_for_mana(&self, id: ObjId) -> bool {
        self.hand_mana_cards > 0
            && self.objects.get(id).is_some_and(|o| {
                o.zone == Zone::Hand
                    && self.pool.get(o.def).ability_ids.iter().any(|a| {
                        matches!(self.pool.ability(*a), AbilityDef::Activated(ab)
                            if ab.from_hand && ab.cost.exile_hand && ab.is_mana_ability())
                    })
            })
    }
}
