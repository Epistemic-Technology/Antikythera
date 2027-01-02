//! The parts of a total cost (CR 601.2f, 602.2b): what static abilities
//! and the spell's own text add to or take off a spell's cost, the
//! requirement of a spell being cast, and what an activated ability or a
//! special action costs. `cost_of` (`ways`) adds a spell's parts up for
//! both the offer and the payment; nothing here pays (`payment`).

use super::ways::CostTargets;
use super::{CostBasis, EffectCtx, grants};
use crate::card::{AbilityDef, ActivatedAbility, ActivatedKeyword, Cost};
use crate::ids::{ObjId, PlayerId};
use crate::mana::ManaRequirement;
use crate::state::{AltCast, Characteristics, Flow, GameState, StaticKinds, Target, Zone};
use smallvec::SmallVec;

/// {3}: what a face-down spell costs (CR 702.37c).
fn three() -> ManaRequirement {
    ManaRequirement {
        generic: 3,
        ..ManaRequirement::default()
    }
}

/// Apply a cost change to the generic part (CR 601.2f): a reduction
/// takes off generic mana only, and never below zero.
pub(super) fn adjust_generic(req: &mut ManaRequirement, delta: i32) {
    if delta < 0 {
        // The generic half of a `{2/c}` symbol too (CR 107.4e).
        req.reduce_generic(delta.unsigned_abs());
    } else {
        req.generic = req.generic.saturating_add(delta.unsigned_abs());
    }
}

/// Where an instance of replicate comes from (CR 702.56b), or what is asked
/// the same way.
#[derive(Copy, Clone, PartialEq, Eq)]
pub(in crate::engine) enum Replicate {
    /// The spell's own (`CardDef::replicate`).
    Own,
    /// Given by a static ability, for the spell's mana cost.
    Granted,
    /// Any amount of mana, for that many +1/+1 counters.
    Counters,
}

/// Which statics `GameState::static_activation_cost` applies.
#[derive(Copy, Clone, PartialEq, Eq)]
enum CostPass {
    More,
    /// "This effect can't reduce the mana in that cost to less than one
    /// mana."
    LessToOne,
    Less,
}

impl GameState {
    /// CR 702.37c: a face-down spell costs {3}, less what "face-down
    /// spells you cast this turn cost {1} less" takes off for `p`.
    pub(super) fn face_down_cost(&self, p: PlayerId) -> ManaRequirement {
        let mut req = three();
        let less = self.turn_log.face_down_less[p.index().min(3)];
        req.generic = req.generic.saturating_sub(less.into());
        req
    }

    /// The life `caster`'s spell pays for targeting `t` (CR 601.2f, 119.4):
    /// "Spells your opponents cast that target this creature cost an
    /// additional 3 life to cast." of a permanent an opponent controls.
    #[cold]
    #[inline(never)]
    pub(in crate::engine) fn targeted_life(&self, caster: PlayerId, t: Target) -> u32 {
        let Target::Object(id) = t else {
            return 0;
        };
        let Some(o) = self.objects.get(id) else {
            return 0;
        };
        if o.zone != Zone::Battlefield || o.controller == caster {
            return 0;
        }
        self.printed_in_force(id)
            .iter()
            .map(|a| match self.pool.ability(*a) {
                AbilityDef::TargetedLife(n) => *n,
                _ => 0,
            })
            .sum()
    }

    /// The life `spell`'s targets make it pay (`targeted_life`), each
    /// permanent once, with `extra` among them.
    pub(in crate::engine) fn targets_life(&self, spell: ObjId, extra: Option<Target>) -> u32 {
        let o = &self.objects[spell];
        let ts = &o.targets;
        // Each target once, with no allocation: this runs for every
        // target offered.
        let mut life: u32 = ts
            .iter()
            .enumerate()
            .filter(|(i, t)| !ts[..*i].contains(t))
            .map(|(_, t)| self.targeted_life(o.controller, *t))
            .sum();
        if let Some(t) = extra
            && !ts.contains(&t)
        {
            life += self.targeted_life(o.controller, t);
        }
        life
    }

    /// The life `spell`, being cast, costs besides its targets
    /// (`targets_life`) and its Phyrexian symbols (CR 601.2f).
    pub(in crate::engine) fn life_owed(&self, spell: ObjId) -> u32 {
        self.life_owed_at(spell, self.x_of(spell))
    }

    /// `life_owed` with X as `x`.
    #[cold]
    #[inline(never)]
    pub(in crate::engine) fn life_owed_at(&self, spell: ObjId, x: u32) -> u32 {
        let o = &self.objects[spell];
        let of = |c: &Cost| c.life + if c.life_x { x } else { 0 };
        let mut life = match o.alt {
            AltCast::PayLife => self.mana_value(o),
            AltCast::Warp => u32::from(self.pool.get(o.def).warp_life),
            AltCast::AltCost => {
                let alt = self.pool.get(o.card).alt_cost.as_ref();
                alt.map_or(0, |a| of(&a.cost))
            }
            AltCast::Granted => self.granted_alt_rest(spell).as_ref().map_or(0, of),
            _ => 0,
        };
        let add = self.additional_of(spell);
        life += of(add);
        if let Some(fb) = self.own_flashback_cost(spell)
            && !std::ptr::eq(fb, add)
        {
            life += of(fb);
        }
        if let Some((_, r)) = self.grave_cast_spells.iter().find(|(s, _)| *s == spell) {
            life += of(&r.cost());
        }
        life
    }

    /// Whether what a cost change of the card `id` counts may change as the
    /// card goes on the stack: it is counted in the graveyard itself, or it
    /// leaves a hand whose size a permanent's characteristics read (Maro).
    #[inline]
    fn cost_counts_card(&self, id: ObjId) -> bool {
        self.objects.get(id).is_some_and(|o| match o.zone {
            Zone::Graveyard => true,
            Zone::Hand => self
                .battlefield
                .iter()
                .any(|b| self.pool.get(self.objects[*b].def).hand_static),
            _ => false,
        })
    }

    /// The game with the card `id` on the stack as `p`'s spell (also
    /// returned), as it is when the total cost is fixed (CR 601.2a, 601.2f).
    #[cold]
    #[inline(never)]
    pub(super) fn once_cast(&self, id: ObjId, p: PlayerId) -> (Box<GameState>, ObjId) {
        let mut st = Box::new(self.clone());
        let from = st.objects[id].zone;
        let spell = st.move_object(id, Zone::Stack, true);
        st.objects[spell].controller = p;
        st.objects[spell].cast.set_cast_from(from);
        st.cbump();
        (st, spell)
    }

    /// `chars`, those of the spell `id` that `p` casts as `def`, with the
    /// power and toughness its characteristic-defining ability gives it
    /// (CR 604.3), if it has one and the cost change `cc` looks at them
    /// ("Creature spells you cast with power 4 or greater cost {2} less",
    /// Goreclaw).
    #[inline]
    fn spell_cda_chars(
        &self,
        cc: &crate::card::CostChange,
        p: PlayerId,
        def: &crate::card::CardDef,
        id: ObjId,
        chars: &Characteristics,
    ) -> Option<Characteristics> {
        if !def.has_cda() || !cc.spells.reads_pt() {
            return None;
        }
        let (power, toughness) = self.spell_cda_pt(p, def, id)?;
        Some(Characteristics {
            power,
            toughness,
            ..*chars
        })
    }

    /// The power and toughness of `spell_cda_chars`, counted with the card
    /// on the stack (CR 601.2a, f): Maro isn't in the hand it counts, and
    /// "you" is the caster.
    #[cold]
    #[inline(never)]
    fn spell_cda_pt(
        &self,
        p: PlayerId,
        def: &crate::card::CardDef,
        id: ObjId,
    ) -> Option<(i16, i16)> {
        let c = if self.objects.get(id)?.zone == Zone::Stack {
            self.characteristics(id)?
        } else {
            let (mut st, spell) = self.once_cast(id, p);
            // Cast as one of its faces, it is that face.
            st.objects[spell].def = def.printed.as_ref()?.def;
            st.cbump();
            st.characteristics(spell)?
        };
        Some((c.power, c.toughness))
    }

    /// What plotting for `cost` costs `p` (CR 702.170a): less generic mana
    /// by the permanents they control that make plotting cheaper ("Plotting
    /// cards from your hand costs {2} less.").
    /// The cost for which `p` may plot `card`, the top card of their
    /// library, by "You may plot nonland cards from the top of your
    /// library." (Fblthp; CR 702.170a): its own plot cost, or its mana cost
    /// by "The top card of your library has plot. The plot cost is equal to
    /// its mana cost." A hand's plot discount doesn't apply.
    #[cold]
    #[inline(never)]
    pub(in crate::engine) fn top_plot_cost(
        &self,
        p: PlayerId,
        card: ObjId,
    ) -> Option<crate::mana::ManaCost> {
        let o = self.objects.get(card)?;
        if o.zone != Zone::Library || self.player(o.owner).library.last() != Some(&card) {
            return None;
        }
        let def = self.pool.get(o.def);
        if def.is_land() || !self.has_player_static(p, crate::card::PlayerStaticKind::PlotFromTop) {
            return None;
        }
        if let Some(c) = def.plot.as_deref() {
            return Some(c.clone());
        }
        (!def.no_mana_cost && self.has_player_static(p, crate::card::PlayerStaticKind::TopHasPlot))
            .then(|| def.mana_cost.clone())
    }

    pub(in crate::engine) fn plot_requirements(
        &self,
        p: PlayerId,
        cost: &crate::mana::ManaCost,
    ) -> ManaRequirement {
        let mut req = cost.requirements(0);
        if self.pool.plot_discounts {
            let less: u32 = self
                .permanents_of(p)
                .flat_map(|id| self.printed_in_force(id).iter())
                .map(|a| match self.pool.ability(*a) {
                    AbilityDef::PlotLess(n) => *n,
                    _ => 0,
                })
                .sum();
            adjust_generic(&mut req, -i32::try_from(less).unwrap_or(i32::MAX));
        }
        self.special_cost(p, req)
    }

    /// What turning the face-down permanent `id` face up costs: its morph
    /// or disguise cost, or a manifested creature card's mana cost (CR
    /// 701.40b); `None` if it isn't face down or can't be turned up. A
    /// morph or disguise cost only if it would have one face up (CR
    /// 702.37e, 702.168d): not under Humility.
    pub(in crate::engine) fn face_up_cost(&self, id: ObjId) -> Option<Cost> {
        let o = self.objects.get(id)?;
        if !self.pool.is_face_down(o.def) || o.zone != Zone::Battlefield {
            return None;
        }
        // CR 708.10, 702.37e: the morph cost it would have face up, a copy's
        // the copied one.
        // CR 730.2g: not with an instant or sorcery card under it.
        if !self.merged.is_empty() && !self.all_permanent_cards(id) {
            return None;
        }
        // Under the top card of a merged permanent, too (CR 702.140e).
        let up = self.face_up_def(id);
        let with_morph = self.face_up_morph(id).unwrap_or(up);
        let (card, face_up) = (self.pool.get(o.card), self.pool.get(with_morph));
        if face_up.morph.is_some() && self.no_abilities_face_up(id) {
            return None;
        }
        match face_up.morph.as_deref() {
            // "This cost is reduced by {1} for each instant and sorcery
            // card in your graveyard." (Fugitive Codebreaker).
            Some((cost, _)) if face_up.morph_less.is_some() => {
                let sc = face_up.morph_less.as_ref().expect("checked");
                // Counted by the card's own counts: face down, the
                // permanent's definition has none.
                let ctx = EffectCtx {
                    counts: Some(with_morph),
                    ..EffectCtx::new(id, o.controller)
                };
                let n = sc.per.saturating_mul(self.eval_num(sc.times, &ctx));
                Some(Cost {
                    mana: cost.mana.less_generic(n),
                    ..cost.clone()
                })
            }
            Some((cost, _)) => Some(cost.clone()),
            // Turned face down by an effect, not manifested or cloaked: no
            // way up without morph (Ixidron).
            None if !self.turned_face_down.is_empty() && self.turned_face_down.contains(&id) => {
                None
            }
            // Nor cast face down, and a copy of a card without morph since.
            None if up != o.card && o.cast.cast_from().is_some() => None,
            // "... if it's a creature card and it has a mana cost" (CR
            // 701.40b, 701.58b): not Dryad Arbor, a land, nor another card
            // without one.
            None if card.is_creature() && !card.is_land() && !card.no_mana_cost => Some(Cost {
                mana: card.mana_cost.clone(),
                ..Cost::default()
            }),
            None => None,
        }
    }

    /// Whether the face-down permanent `id` would have lost the abilities
    /// its card gives it if it were face up (CR 702.37e, 702.168d): to
    /// Humility, to Turn to Frog; not a land card to Humility, being no
    /// creature then (Zoetic Cavern), but to Blood Moon (CR 305.7).
    fn no_abilities_face_up(&self, id: ObjId) -> bool {
        let takes = |parts: &[crate::card::Modification]| {
            use crate::card::Modification as M;
            parts.iter().any(|p| {
                matches!(
                    p,
                    M::RemoveAllAbilities
                        | M::RemoveAllButManaAbilities
                        | M::SetLandType(_)
                        | M::ChosenLandType
                )
            })
        };
        let gives = |a: &crate::card::AbilityId| matches!(self.pool.ability(*a), AbilityDef::Static(s) if takes(&s.parts));
        // Seldom anything does: only then is the board worked out with the
        // permanent face up. An effect's source may have lost the ability
        // to it (Humility animated), so the printed ones are read too.
        let any = self.effects.iter().any(|e| takes(&e.parts))
            || self.battlefield.iter().chain(&self.emblems).any(|s| {
                self.own_abilities(*s).iter().any(gives)
                    || self
                        .characteristics(*s)
                        .is_some_and(|c| c.abilities.iter().any(gives))
            });
        any && self.loses_abilities_face_up(id)
    }

    /// CR 701.40c, 701.58c: a manifested or cloaked permanent whose card is
    /// a creature card with morph or disguise may also be turned face up
    /// for its mana cost: that cost, beside `face_up_cost`'s morph cost.
    /// None for one cast face down (it remembers being cast) or turned face
    /// down by an effect (Ixidron).
    pub(in crate::engine) fn face_up_mana_cost(&self, id: ObjId) -> Option<Cost> {
        let o = self.objects.get(id)?;
        if !self.pool.is_face_down(o.def)
            || o.zone != Zone::Battlefield
            || o.cast.cast_from().is_some()
            || self.turned_face_down.contains(&id)
            || (!self.merged.is_empty() && !self.all_permanent_cards(id))
        {
            return None;
        }
        let card = self.pool.get(o.card);
        let costed = !card.is_land() && !card.no_mana_cost;
        let morph = self.face_up_morph(id).is_some();
        (morph && card.is_creature() && costed).then(|| Cost {
            mana: card.mana_cost.clone(),
            ..Cost::default()
        })
    }

    /// Whether the spell's own conditional cost change (the pool's
    /// condition `cond`, `CardDef::cond_cost`) applies to `p` casting `id`.
    pub(in crate::engine) fn cond_cost_holds(&self, p: PlayerId, cond: u16, id: ObjId) -> bool {
        self.condition_now(self.pool.condition(cond), p, id)
    }

    /// The colored mana the spell's own reduction takes off
    /// (`CardDef::less_colors`), by color: the first conditional one while
    /// it holds, else the counted one that many times.
    #[cold]
    #[inline(never)]
    pub(in crate::engine) fn less_colors(
        &self,
        p: PlayerId,
        def: &crate::card::CardDef,
        id: ObjId,
        chosen_x: u32,
    ) -> [u32; 5] {
        let times = if let Some((_, cond)) = def.cond_cost {
            u32::from(self.cond_cost_holds(p, cond, id))
        } else if let Some(sc) = &def.self_cost {
            self.eval_num_x(sc.times, id, p, chosen_x)
        } else {
            0
        };
        def.less_colors.map(|n| u32::from(n).saturating_mul(times))
    }

    /// `n` evaluated for the spell `id` its controller `p` is casting, X
    /// being `x`.
    fn eval_num_x(&self, n: crate::card::Num, id: ObjId, p: PlayerId, x: u32) -> u32 {
        let ctx = EffectCtx {
            x,
            ..EffectCtx::new(id, p)
        };
        self.eval_num(n, &ctx)
    }

    pub(in crate::engine) fn cost_changers(&self) -> SmallVec<[ObjId; 2]> {
        if self.cost_change_sources == 0 {
            return SmallVec::new();
        }
        // An emblem's static ability (CR 114.4): "You get an emblem with
        // \"Instant and sorcery spells you cast have storm.\"".
        self.battlefield
            .iter()
            .chain(self.emblems.iter())
            .copied()
            .filter(|id| {
                self.flags_of(&self.objects[*id]).has_cost_change() && !self.abilities_lost(*id)
            })
            .collect()
    }

    /// CR 601.2f: how much more (or, below zero, less) generic mana `basis`'s
    /// way of casting costs, from the spell's own text and from
    /// `changers`' static abilities.
    pub(in crate::engine) fn cost_delta(
        &self,
        basis: &CostBasis,
        changers: &[ObjId],
        chosen_x: u32,
    ) -> i32 {
        let (p, def, id) = (basis.p, basis.def, basis.id);
        let mut d = -i32::from(self.next_spell_less[p.index().min(3)]);
        if !self.turn_spell_changes.is_empty() {
            d -= self.turn_spell_less(p, def, id, chosen_x);
        }
        for (delta, cond) in [def.cond_cost, def.cond_cost2].into_iter().flatten() {
            if self.cond_cost_holds(p, cond, id) {
                d += delta;
            }
        }
        // "if you pay {1} more to cast it for each other creature card in
        // your graveyard" (Risen Executioner): cast from the graveyard.
        if let Some((per, times)) = def.grave_more
            && self.objects.get(id).is_some_and(|o| {
                o.zone == Zone::Graveyard
                    || (o.zone == Zone::Stack && o.cast.cast_from() == Some(Zone::Graveyard))
            })
        {
            let n = per.saturating_mul(self.eval_num_x(times, id, p, chosen_x));
            d += i32::try_from(n).unwrap_or(i32::MAX);
        }
        if let Some(sc) = &def.self_cost {
            let times = if self.cost_counts_card(id) {
                let (st, spell) = self.once_cast(id, p);
                st.eval_num_x(sc.times, spell, p, chosen_x)
            } else {
                self.eval_num_x(sc.times, id, p, chosen_x)
            };
            let mut n = sc.per.saturating_mul(times);
            // "can't reduce ... by more than {5}" (Valiant Changeling).
            if sc.max > 0 {
                n = n.min(sc.max);
            }
            d -= i32::try_from(n).unwrap_or(i32::MAX);
        }
        // "Creatures you control have 'Spells your opponents cast that
        // target this creature cost {1} more to cast.'" (Callaphe).
        if self.pool.granted_target_costs {
            d = d.saturating_add(self.granted_target_costs(basis, changers, chosen_x));
        }
        for src in changers {
            let o = &self.objects[*src];
            for a in self.own_abilities(*src) {
                if let AbilityDef::CostChange(cc) = self.pool.ability(*a)
                    && self.cost_change_applies_as(cc, p, def, id, *src, chosen_x, false)
                {
                    // "Spells your opponents cast that target this creature
                    // cost {2} more to cast.": by the spell's targets.
                    if let Some(ct) = &cc.target {
                        let times = self.cost_target_times(ct, cc.generic, basis, *src);
                        d += cc
                            .generic
                            .saturating_mul(i32::try_from(times).unwrap_or(i32::MAX));
                        continue;
                    }
                    // "for each card with the same name as that spell in
                    // your graveyard": counted against the spell.
                    if let Some(ps) = cc.per_spell {
                        let times = self.per_spell_times(ps, def, id, *src);
                        d += cc
                            .generic
                            .saturating_mul(i32::try_from(times).unwrap_or(i32::MAX));
                        continue;
                    }
                    d += match cc.per {
                        None => cc.generic,
                        Some(per) => {
                            // "for each artifact its controller controls":
                            // the caster's count.
                            let who = if cc.per_caster { p } else { o.controller };
                            let times = if self.cost_counts_card(id) {
                                self.once_cast(id, p).0.eval_num_of(per, *src, who)
                            } else {
                                self.eval_num_of(per, *src, who)
                            };
                            cc.generic
                                .saturating_mul(i32::try_from(times).unwrap_or(i32::MAX))
                        }
                    };
                    // CR 702.41a: affinity, given to the spell.
                    if let Some(f) = cc.grant.as_ref().and_then(|g| g.affinity.as_ref()) {
                        let n = self
                            .permanents_of(p)
                            .filter(|q| {
                                self.characteristics(*q)
                                    .is_some_and(|c| f.matches(*q, p, &c, Some(*src), Some(p)))
                            })
                            .count();
                        d -= i32::try_from(n).unwrap_or(i32::MAX);
                    }
                }
            }
        }
        d
    }

    /// The part of `cost_delta` from cost changes looking at targets that
    /// one of `changers` grants to other permanents: each permanent's
    /// current abilities but its printed ones, which `cost_delta` counts.
    #[cold]
    #[inline(never)]
    fn granted_target_costs(&self, b: &CostBasis, changers: &[ObjId], x: u32) -> i32 {
        let targets = |a: &crate::card::AbilityId| matches!(self.pool.ability(*a), AbilityDef::CostChange(cc) if cc.target.is_some());
        let grants = |src: &ObjId| {
            self.pool
                .get(self.objects[*src].def)
                .abilities
                .iter()
                .any(|a| {
                    matches!(a, AbilityDef::Static(sa) if sa.parts.iter().any(|m|
                    matches!(m, crate::card::Modification::AddAbility(g) if targets(g))))
                })
        };
        if !changers.iter().any(grants) {
            return 0;
        }
        let mut d = 0i32;
        for src in &self.battlefield {
            let Some(chars) = self.characteristics(*src) else {
                continue;
            };
            let printed = self.own_abilities(*src);
            for a in chars.abilities.iter().filter(|a| !printed.contains(a)) {
                if let AbilityDef::CostChange(cc) = self.pool.ability(*a)
                    && let Some(ct) = &cc.target
                    && self.cost_change_applies_as(cc, b.p, b.def, b.id, *src, x, false)
                {
                    let times = self.cost_target_times(ct, cc.generic, b, *src);
                    d = d.saturating_add(
                        cc.generic
                            .saturating_mul(i32::try_from(times).unwrap_or(i32::MAX)),
                    );
                }
            }
        }
        d
    }

    /// How many times a `CostChange` of `src` counted by `ps` applies to
    /// `def`, cast as `id` (CR 601.2f).
    #[cold]
    #[inline(never)]
    fn per_spell_times(
        &self,
        ps: crate::card::PerSpell,
        def: &crate::card::CardDef,
        id: ObjId,
        src: ObjId,
    ) -> u32 {
        let Some(s) = self.objects.get(src) else {
            return 0;
        };
        match ps {
            // Locket of Yesterdays: the card being cast isn't counted, even
            // while it is still in the graveyard (cast from there).
            crate::card::PerSpell::SameNameInGraveyard => {
                let name = def
                    .printed
                    .as_ref()
                    .map_or(crate::card::NameId::NONE, |c| c.name);
                let n = self
                    .player(s.controller)
                    .graveyard
                    .iter()
                    .filter(|c| {
                        **c != id
                            && self
                                .pool
                                .shares_name(self.pool.def_name(self.objects[**c].def), name)
                    })
                    .count();
                u32::try_from(n).unwrap_or(u32::MAX)
            }
            // Cemetery Prowler: a card exiled face down has no card types
            // (CR 406.3a).
            crate::card::PerSpell::TypesSharedWithExiled => {
                let Some(chars) = def.printed_elsewhere() else {
                    return 0;
                };
                let mut exiled = crate::card::TypeSet::default();
                for e in self.exiled_with(src) {
                    let o = &self.objects[e];
                    if !o.exiled_face_down() {
                        exiled = exiled.union(self.base_characteristics(o).types);
                    }
                }
                chars.types.intersection(exiled).len()
            }
        }
    }

    /// Whether `t` is a target the cost change `ct` of `src` looks for.
    fn cost_target_fits(&self, ct: &crate::card::CostTarget, t: Target, src: ObjId) -> bool {
        let Some(s) = self.objects.get(src) else {
            return false;
        };
        if t.is_none() {
            return false;
        }
        if !ct.this && !ct.you && ct.filter.is_none() {
            return true;
        }
        match t {
            // "Spells you cast that target enchanted player cost {1} less
            // to cast." (Infectious Curse): the player the Aura enchants.
            Target::Player(q) => {
                (ct.you && q == s.controller)
                    || ct.filter.as_ref().is_some_and(|f| {
                        f.enchanted && s.zone == Zone::Battlefield && s.attached_player() == Some(q)
                    })
            }
            Target::Object(id) => {
                (ct.this && id == src && s.zone == Zone::Battlefield)
                    || ct.filter.as_ref().is_some_and(|f| {
                        self.objects
                            .get(id)
                            .is_some_and(|o| o.zone == Zone::Battlefield)
                            // "that target enchanted creature".
                            && (!f.enchanted || s.attached_to == Some(id))
                            && self.target_fits(f, t, s.controller, src)
                    })
            }
        }
    }

    /// How many times the cost change `ct` of `src` (`generic` more or,
    /// below zero, less) applies to `b`'s spell (CR 601.2f): by its
    /// targets, each object or player once (`target_times`).
    #[cold]
    #[inline(never)]
    fn cost_target_times(
        &self,
        ct: &crate::card::CostTarget,
        generic: i32,
        b: &CostBasis,
        src: ObjId,
    ) -> u32 {
        let most = if ct.each { usize::MAX } else { 1 };
        let n = self.target_times(b, generic, most, |t| self.cost_target_fits(ct, t, src));
        u32::try_from(n).unwrap_or(u32::MAX)
    }

    /// Makes the colored symbols the cost changers in play let `p` pay
    /// with life (`CostChange::pay_life`) Phyrexian in `req`, the cost of
    /// `def` cast as `id` (CR 107.4f: each paid with {C} or 2 life).
    #[cold]
    #[inline(never)]
    pub(in crate::engine) fn changer_pay_life(
        &self,
        p: PlayerId,
        def: &crate::card::CardDef,
        id: ObjId,
        changers: &[ObjId],
        x: u32,
        req: &mut ManaRequirement,
    ) {
        for src in changers {
            for a in self.own_abilities(*src) {
                if let AbilityDef::CostChange(cc) = self.pool.ability(*a)
                    && !cc.pay_life.is_colorless()
                    && self.cost_change_applies_as(cc, p, def, id, *src, x, false)
                {
                    Self::make_phyrexian(req, cc.pay_life, cc.pay_life_all);
                }
            }
        }
    }

    /// One symbol (`all`: every symbol) of each color of `colors` in
    /// `req` made Phyrexian.
    fn make_phyrexian(req: &mut ManaRequirement, colors: crate::mana::ColorSet, all: bool) {
        for c in colors.iter() {
            let i = c as usize;
            // "Those spells cost {U} less to cast if you paid life this
            // way.": of a hybrid symbol too, if it is paid as {U} (CR
            // 601.2b before 601.2f).
            if !all && req.colored[i] == 0 {
                req.life_off[i] = req.life_off[i].saturating_add(1);
                continue;
            }
            let n = if all {
                req.colored[i]
            } else {
                req.colored[i].min(1)
            };
            let n8 = u8::try_from(n).unwrap_or(u8::MAX);
            req.colored[i] -= u32::from(n8);
            req.phyrexian[i] = req.phyrexian[i].saturating_add(n8);
            req.not_phyrexian = req.not_phyrexian.saturating_add(n8);
        }
        // "For each {B} in a cost, you may pay 2 life rather than pay that
        // mana." applies as the cost is paid: a {B/P} announced as {B} too,
        // and a {B/R} or {2/B} the player pays as {B} (K'rrik's ruling; CR
        // 107.4e), but never generic mana.
        if all {
            for (i, (a, b)) in crate::mana::HYBRID_PAIRS.iter().enumerate() {
                if colors.contains(*a) || colors.contains(*b) {
                    let n = std::mem::take(&mut req.hybrid[i]);
                    req.hybrid_phyrexian[i] = req.hybrid_phyrexian[i].saturating_add(n);
                    req.not_phyrexian = req.not_phyrexian.saturating_add(n);
                }
            }
            for c in colors.iter() {
                let n = std::mem::take(&mut req.two_hybrid[c as usize]);
                req.two_hybrid_life[c as usize] += n;
                req.not_phyrexian = req.not_phyrexian.saturating_add(n);
            }
            let has = |i: usize| {
                let (a, b) = crate::mana::HYBRID_PAIRS[i];
                colors.contains(a) || colors.contains(b)
            };
            let hybrid = (0..10).filter(|i| has(*i)).map(|i| req.hybrid_phyrexian[i]);
            let n = colors
                .iter()
                .flat_map(|c| [req.phyrexian[c as usize], req.two_hybrid_life[c as usize]])
                .chain(hybrid)
                .fold(0, u8::saturating_add);
            req.life_as_mana = req.life_as_mana.max(n);
        }
    }

    /// "For each {B} in a cost, you may pay 2 life rather than pay that
    /// mana." (K'rrik, Son of Yawgmoth): the colored symbols of an
    /// activated ability's cost that `p`, its activator, may pay with
    /// life by the permanents they control.
    #[cold]
    #[inline(never)]
    fn activation_pay_life(&self, p: PlayerId, req: &mut ManaRequirement) {
        for id in self.permanents_of(p) {
            for a in self.printed_in_force(id) {
                if let AbilityDef::CostChange(cc) = self.pool.ability(*a)
                    && cc.pay_life_all
                {
                    Self::make_phyrexian(req, cc.pay_life, true);
                }
            }
        }
    }

    /// The requirement `req` of a cost apart from a spell's or an ability's
    /// (a special action's, CR 116.2: turning a permanent face up,
    /// suspending, plotting, unlocking) or of a part of a spell's still to
    /// be chosen, as `p` may pay it: "any cost you pay, including ... costs for special actions (such
    /// as morph)" (K'rrik's ruling).
    pub(crate) fn special_cost(&self, p: PlayerId, mut req: ManaRequirement) -> ManaRequirement {
        if self.pool.life_for_mana && self.cost_change_sources > 0 {
            self.activation_pay_life(p, &mut req);
        }
        self.spent_freely(p, &req)
    }

    /// `req` as `p` may pay it whatever it is the cost of (CR 609.4b): "You
    /// may spend mana as though it were mana of any color." (Chromatic
    /// Orrery), which isn't only about spells or the abilities of some
    /// permanents. Applying it again changes nothing.
    #[inline]
    pub(in crate::engine) fn spent_freely(
        &self,
        p: PlayerId,
        req: &ManaRequirement,
    ) -> ManaRequirement {
        if self.pool.spend_grants && self.cost_change_sources > 0 {
            return self.spent_by_grants(p, *req);
        }
        *req
    }

    /// `spent_freely` with something in play that may say so.
    #[cold]
    #[inline(never)]
    fn spent_by_grants(&self, p: PlayerId, mut req: ManaRequirement) -> ManaRequirement {
        let mut spend = crate::card::SpendAs::Normal;
        for src in self.cost_changers() {
            let you = self.objects[src].controller;
            for a in self.own_abilities(src) {
                if let AbilityDef::CostChange(cc) = self.pool.ability(*a)
                    && let Some(g) = &cc.grant
                    && g.spend_abilities
                    && !g.abilities_only
                    && cc.spells == crate::card::ObjFilter::default()
                    && match cc.whose {
                        crate::card::Who::Any => true,
                        crate::card::Who::You => p == you,
                        crate::card::Who::Opponents => p != you,
                    }
                {
                    spend = spend.or(g.spend);
                }
            }
        }
        spend.apply(&mut req);
        req
    }

    /// The colored mana the cost changers in play take off `def`'s cost
    /// (`CostChange::less_colors`), by color: one of each of a changer's
    /// colors for each applying changer (that many times with a count);
    /// those that reduce only colored mana apart, then those that raise the
    /// cost by colored mana (`CostChange::more_colors`).
    pub(in crate::engine) fn changer_less_colors(
        &self,
        p: PlayerId,
        def: &crate::card::CardDef,
        id: ObjId,
        changers: &[ObjId],
        x: u32,
    ) -> ([u32; 5], [u32; 5], [u32; 5]) {
        let mut out = [0u32; 5];
        let mut only = [0u32; 5];
        let mut more = [0u32; 5];
        for src in changers {
            let o = &self.objects[*src];
            for a in self.own_abilities(*src) {
                if let AbilityDef::CostChange(cc) = self.pool.ability(*a)
                    && !(cc.less_colors.is_colorless() && cc.more_colors.is_colorless())
                    && self.cost_change_applies_as(cc, p, def, id, *src, x, false)
                {
                    // "costs {U} (or {1}) less to cast for each land you
                    // control with a flood counter on it" (Eluge, the
                    // Shoreless Sea): that many of each color.
                    let times = cc
                        .per
                        .map_or(1, |per| self.eval_num_of(per, *src, o.controller));
                    let to = if cc.less_colored_only {
                        &mut only
                    } else {
                        &mut out
                    };
                    for c in cc.less_colors.iter() {
                        to[c as usize] = to[c as usize].saturating_add(times);
                    }
                    for c in cc.more_colors.iter() {
                        more[c as usize] = more[c as usize].saturating_add(times);
                    }
                }
            }
        }
        (out, only, more)
    }

    /// Whether the turn's change `tc` (`Effect::SpellsThisTurn`) applies
    /// to `def`, the card or spell `id` that `p` casts with X as `x`.
    pub(super) fn turn_change_applies(
        &self,
        tc: &crate::state::TurnSpellChange,
        p: PlayerId,
        def: &crate::card::CardDef,
        id: ObjId,
        x: u32,
    ) -> bool {
        tc.player == p
            && def.printed_elsewhere().is_some_and(|c| {
                tc.spells.mana_value.is_none_or(|(cmp, n)| {
                    cmp.holds(self.pool.mana_value_cost(def).mana_value_x(x), u32::from(n))
                }) && tc.spells.matches(id, p, &c, None, Some(p))
            })
    }

    /// How much less generic mana the turn's changes make `def`'s card
    /// `id` cost `p` (`Effect::SpellsThisTurn`): their amounts, and
    /// affinity they give it (CR 702.41a).
    #[cold]
    #[inline(never)]
    fn turn_spell_less(&self, p: PlayerId, def: &crate::card::CardDef, id: ObjId, x: u32) -> i32 {
        let mut d = 0i32;
        for tc in &self.turn_spell_changes {
            if !self.turn_change_applies(tc, p, def, id, x) {
                continue;
            }
            d = d.saturating_add(i32::try_from(tc.less).unwrap_or(i32::MAX));
            d = d.saturating_sub(i32::try_from(tc.more).unwrap_or(i32::MAX));
            if let Some(f) = tc.grant.as_ref().and_then(|g| g.affinity.as_ref()) {
                let n = self
                    .permanents_of(p)
                    .filter(|q| {
                        self.characteristics(*q)
                            .is_some_and(|c| f.matches(*q, p, &c, None, Some(p)))
                    })
                    .count();
                d = d.saturating_add(i32::try_from(n).unwrap_or(i32::MAX));
            }
        }
        d
    }

    /// Whether the cost change (or grant) `cc` of `src` applies to `def`,
    /// the card or spell `id` that `p` casts, with X as chosen for a spell
    /// on the stack (CR 202.3e) and 0 before.
    pub(super) fn cost_change_applies(
        &self,
        cc: &crate::card::CostChange,
        p: PlayerId,
        def: &crate::card::CardDef,
        id: ObjId,
        src: ObjId,
    ) -> bool {
        self.cost_change_applies_as(cc, p, def, id, src, self.x_of(id), false)
    }

    /// `cost_change_applies` with X as `x`, which may still be being
    /// weighed (CR 601.2b, f), and the spell taken as kicked if `kicking`
    /// (its kicker being weighed, `kicked_discount`).
    #[allow(clippy::too_many_arguments)] // the spell and how it is weighed
    fn cost_change_applies_as(
        &self,
        cc: &crate::card::CostChange,
        p: PlayerId,
        def: &crate::card::CardDef,
        id: ObjId,
        src: ObjId,
        x: u32,
        kicking: bool,
    ) -> bool {
        let Some(chars) = def.printed_elsewhere() else {
            return false;
        };
        // "Zombie spells you cast cost {1} less" with Leyline of
        // Transformation: the spell has the type it will have on the stack
        // (CR 601.2f).
        let typed;
        let chars = if self.zone_type_sources > 0 {
            let mut c = *chars;
            self.add_zone_types_for(p, &mut c);
            typed = c;
            &typed
        } else {
            &*chars
        };
        let defined = self.spell_cda_chars(cc, p, def, id, chars);
        let chars = defined.as_ref().unwrap_or(chars);
        let o = &self.objects[src];
        // "Spells of the chosen type cost {1} more to cast." (Arachne,
        // Psionic Weaver): the source's choice (CR 607.2a).
        let filled;
        let spells = if cc.spells.chosen {
            filled = cc.spells.with_chosen(o.chosen, &self.pool);
            &filled
        } else if cc
            .spells
            .same
            .is_some_and(|s| matches!(s.of, crate::card::SameOf::Exiled(_)))
        {
            // "Spells you cast that share a card type with the exiled card
            // cost {2} less to cast." (Semblance Anvil, CR 607.2a).
            filled = self.with_same_of(&cc.spells, Some(src));
            &filled
        } else {
            &cc.spells
        };
        // "Spells with the chosen name enchanted player casts cost {2} more
        // to cast." (Curse of Silence, CR 303.4): cast by the player the
        // source Aura is attached to (a spell's controller is its caster).
        let enchanted;
        let spells = if spells.enchanted_player {
            enchanted = spells.with_enchanted_player(self.attached_player_of(src));
            &enchanted
        } else {
            spells
        };
        let whose = match cc.whose {
            crate::card::Who::Any => true,
            crate::card::Who::You => p == o.controller,
            crate::card::Who::Opponents => p != o.controller,
        };
        // "Instant and sorcery spells you cast from your hand have
        // cascade", "Spells you cast from your graveyard cost {2} less":
        // from there, or cast from it.
        let from_ok = self.from_ok(cc.from, id, p);
        // "Creature spells you cast with mana value 6 or greater": the
        // mana value isn't a characteristic `matches` sees.
        let mv_ok = cc
            .spells
            .mana_value
            .is_none_or(|(cmp, n)| cmp.holds(self.pool.mana_value_cost(def).mana_value_x(x), u32::from(n)))
            // "a spell you cast with mana value X or less, where X is the
            // number of time counters on this enchantment" (As Foretold):
            // a count of the source's.
            && cc.spells.status.bound.is_none_or(|b| {
                b.stat != crate::card::Stat::ManaValue || {
                    let v = b.threshold(self.eval_num_of(b.n, src, o.controller));
                    b.cmp.holds(i64::from(self.pool.mana_value_cost(def).mana_value_x(x)), v)
                }
            });
        // "The first creature spell you cast each turn": none cast before
        // it this turn (the spell being cast isn't cast until its costs
        // are paid, CR 601.2i); each judged as it was cast
        // (`casts_this_turn`).
        //
        // "The first spell you cast each turn has cascade" (Maelstrom
        // Nexus) is judged after the spell was cast: its own record isn't
        // one before it.
        let first_ok = !cc.first
            || !(0..self.cast_this_turn.len()).any(|i| {
                if self.cast_this_turn[i].spell == id {
                    return false;
                }
                let s = self.cast_seen(i);
                s.caster == p
                    && (!cc.spells.status.kicked || self.cast_this_turn[i].kicked)
                    && spells.matches_characteristics(&s.chars)
                    && cc
                        .spells
                        .mana_value
                        .is_none_or(|(cmp, n)| cmp.holds(s.mana_value, u32::from(n)))
            });
        // "Permanent spells you cast that have an Adventure".
        // "Each creature spell you cast costs {1} less to cast if it has
        // mutate." (Pollywog Symbiote).
        let card_ok = !(cc.spells.status.x_in_cost
            || cc.spells.status.adventure
            || cc.spells.status.has_mutate)
            || GameState::card_quals_ok(&cc.spells.status, def);
        // "Face-down creature spells you cast cost {1} less to cast."
        // (Obscuring Aether, CR 708.2): only a spell cast face down.
        let face_down_ok = !cc.spells.status.face_down || self.pool.is_face_down(chars.def);
        // "The first kicked spell you cast each turn costs {1} less"
        // (Vine Gecko; CR 702.33d, 601.2f): a spell on the stack with its
        // kicker (or multikicker) paid, the kicker chosen before the total
        // cost is (CR 601.2b); a card not yet cast only while its kicker is
        // being weighed (`kicker_payable_as`).
        let kicked_ok = !cc.spells.status.kicked
            || self.objects.get(id).is_some_and(|s| {
                (kicking || s.zone == Zone::Stack && s.cast.kicked())
                    && (def.kicker.is_some()
                        || def.kicker_cost.is_some()
                        || def.multikicker.is_some())
            });
        whose
            && face_down_ok
            && kicked_ok
            && from_ok
            && mv_ok
            && first_ok
            && card_ok
            && spells.matches(id, p, chars, Some(src), Some(o.controller))
            && cc
                .cond
                .is_none_or(|i| self.condition_now(self.pool.condition(i), o.controller, src))
            // "except during its controller's turn" (the caster's).
            && !(cc.off_turn && self.active_player == p)
    }

    /// The least total mana cost the cost changes `changers` give `p`
    /// casting `def` as `id` ("each spell that would cost less than three
    /// mana to cast costs three mana to cast"); 0 for none.
    pub(in crate::engine) fn cost_floor(
        &self,
        p: PlayerId,
        def: &crate::card::CardDef,
        id: ObjId,
        changers: &[ObjId],
        x: u32,
    ) -> u32 {
        let mut floor = 0;
        for src in changers {
            for a in self.own_abilities(*src) {
                if let AbilityDef::CostChange(cc) = self.pool.ability(*a)
                    && cc.floor > 0
                    && self.cost_change_applies_as(cc, p, def, id, *src, x, false)
                {
                    floor = floor.max(u32::from(cc.floor));
                }
            }
        }
        floor
    }

    /// The loyalty counters added to the cost of a loyalty ability of
    /// `source` as `p` activates it ("Planeswalkers' loyalty abilities you
    /// activate cost an additional [+1]", Carth the Lion).
    #[cold]
    #[inline(never)]
    pub(in crate::engine) fn loyalty_cost_add(&self, p: PlayerId, source: ObjId) -> u8 {
        if !self.is_planeswalker(source) {
            return 0;
        }
        self.player_statics_of()
            .map(|(who, kind, _)| match kind {
                crate::card::PlayerStaticKind::LoyaltyCostAdd { n } if who == p => n,
                _ => 0,
            })
            .fold(0u8, u8::saturating_add)
    }

    /// The card's own flashback cost, if `spell` was cast for it: not for
    /// one given to the card (`AltCast::Flashback`, or `Free` for {0}).
    pub(in crate::engine) fn own_flashback_cost(&self, spell: ObjId) -> Option<&Cost> {
        let o = &self.objects[spell];
        self.pool
            .get(o.def)
            .flashback
            .as_deref()
            .filter(|_| o.cast.flashback() && !matches!(o.alt, AltCast::Flashback | AltCast::Free))
    }

    /// Whether spell `id`, `o`, is exiled as it leaves the stack for having
    /// been cast with flashback (CR 702.34a), or by jump-start for another
    /// cost (CR 702.133a). A card with retrace of its own isn't (CR
    /// 702.81a), cast for that.
    pub(in crate::engine) fn flashback_exiles(
        &self,
        id: ObjId,
        o: &crate::state::GameObject,
    ) -> bool {
        (o.cast.flashback() && (!self.pool.get(o.def).retrace || o.alt != AltCast::None))
            || self
                .grave_cast_spells
                .iter()
                .any(|(s, r)| *s == id && r.jump_start && r.exile)
    }

    /// The additional cost a spell being cast pays: the second of two if
    /// that was chosen (CR 601.2b).
    pub(in crate::engine) fn additional_of(&self, spell: ObjId) -> &Cost {
        // Jump-start or retrace a permanent gave it: its discard.
        grants::granted_way_additional(self.objects[spell].alt)
            .unwrap_or_else(|| self.own_additional_of(spell))
    }

    /// `additional_of` for the spell's own costs, paid beside those of the
    /// way it is cast (CR 118.9d).
    pub(in crate::engine) fn own_additional_of(&self, spell: ObjId) -> &Cost {
        let o = &self.objects[spell];
        let def = self.pool.get(o.def);
        // Offering's sacrifice (CR 702.48a); such a card has no additional
        // cost of its own.
        if let Some(c) = def.offering.as_deref()
            && self.offered.contains(&spell)
        {
            return c;
        }
        // "Flashback—Sacrifice three creatures.": the flashback cost's
        // chosen permanents are settled like an additional cost's (CR
        // 702.34a, 601.2h); such a card has no additional cost of its own.
        if let Some(fb) = self.own_flashback_cost(spell)
            && (fb.sacrifice.is_some() || fb.discard > 0 || fb.discard_x)
        {
            return fb;
        }
        // "Kicker—Sacrifice an artifact or creature.": likewise (CR
        // 702.33a); such a card has no additional cost either.
        if let Some(k) = def.kicker_cost.as_deref()
            && o.cast.kicked()
        {
            return k;
        }
        // "Entwine—Sacrifice three lands.", "Escalate—Discard a card.":
        // likewise, with the mode that asks for it (CR 702.42a, 702.120a).
        if def.mode_cost.is_some()
            && let Some(c) = self.mode_cost_for(spell, o.cast.mode())
        {
            return c;
        }
        match &def.additional_or {
            Some(c) if o.cast.other_cost() => c,
            _ => &def.additional,
        }
    }

    /// The entwine or escalate cost that isn't mana alone
    /// (`CardDef::mode_cost`) the spell `spell` pays with its mode `mode`:
    /// entwine's with the set of every mode, escalate's once for each mode
    /// beyond the first (the mode is the set's bits less 1).
    pub(in crate::engine) fn mode_cost_for(&self, spell: ObjId, mode: u8) -> Option<&Cost> {
        let mc = self
            .pool
            .get(self.objects[spell].def)
            .mode_cost
            .as_deref()?;
        if mc.entwine {
            return self
                .is_entwined_mode(spell, mode)
                .then(|| mc.costs.first())
                .flatten();
        }
        let extra = (u32::from(mode) + 1).count_ones().checked_sub(1)?;
        mc.costs.get(usize::try_from(extra).ok()?.checked_sub(1)?)
    }

    /// How much generic mana the cost changes naming kicked spells take
    /// off `spell` (being cast, not yet kicked) if it were kicked.
    #[inline]
    pub(super) fn kicked_discount(&self, spell: ObjId) -> u32 {
        if self.cost_change_sources == 0 || self.objects[spell].cast.kicked() {
            return 0;
        }
        self.kicked_discount_slow(spell)
    }

    #[cold]
    #[inline(never)]
    fn kicked_discount_slow(&self, spell: ObjId) -> u32 {
        let o = &self.objects[spell];
        let def = self.pool.get(o.def);
        let p = o.controller;
        let mut off = 0i32;
        for src in self.cost_changers() {
            for a in self.own_abilities(src) {
                if let AbilityDef::CostChange(cc) = self.pool.ability(*a)
                    && cc.spells.status.kicked
                    && cc.target.is_none()
                    && cc.per.is_none()
                    && self.cost_change_applies_as(cc, p, def, spell, src, self.x_of(spell), true)
                {
                    off -= cc.generic;
                }
            }
        }
        u32::try_from(off).unwrap_or(0)
    }

    /// The instances of replicate `spell` has as it is cast (CR 702.56b):
    /// its own, then those static abilities give it, then what is asked the
    /// same way (Chorus of the Conclave).
    pub(in crate::engine) fn replicates(&self, spell: ObjId) -> SmallVec<[Replicate; 2]> {
        let mut out = SmallVec::new();
        let Some(o) = self.objects.get(spell) else {
            return out;
        };
        let def = self.pool.get(o.def);
        if def.replicate.is_some() {
            out.push(Replicate::Own);
        }
        if self.cost_change_sources > 0 {
            let mut mana = 0;
            self.for_spell_grants(o.controller, def, spell, |g| match g.counters {
                _ if !g.replicate => {}
                0 => out.push(Replicate::Granted),
                _ => mana += 1,
            });
            out.extend((0..mana).map(|_| Replicate::Counters));
        }
        out
    }

    /// The cost of `which` instance of `spell`'s replicate (CR 702.56a).
    fn replicate_cost(&self, spell: ObjId, which: Replicate) -> Option<crate::mana::ManaCost> {
        let def = self.pool.get(self.objects.get(spell)?.def);
        match which {
            Replicate::Own => def.replicate.clone(),
            // "The replicate cost is equal to its mana cost." (Djinn
            // Illuminatus).
            Replicate::Granted => Some(def.mana_cost.clone()),
            // "you may pay any amount of mana" (Chorus of the Conclave).
            Replicate::Counters => Some(crate::mana::ManaCost::generic(1)),
        }
    }

    /// Whether what `spell` is being asked as its replicate is the mana paid
    /// for that many +1/+1 counters (Chorus of the Conclave), not a
    /// replicate of its own or one given to it (Hatchery Sliver).
    pub(crate) fn replicate_is_counters(&self, spell: ObjId) -> bool {
        let instance = match self.flow {
            Flow::ChoosingReplicate { spell: s, instance } if s == spell => instance,
            _ => 0,
        };
        self.replicates(spell).get(usize::from(instance)) == Some(&Replicate::Counters)
    }

    /// The mana a spell being cast costs with X fixed: its mana cost (or
    /// its flashback cost, CR 702.34a) plus its kicker if kicked.
    pub(in crate::engine) fn spell_requirements(&self, spell: ObjId, x: u32) -> ManaRequirement {
        let cast = self.objects[spell].cast;
        self.cost_of(
            &self.spell_basis(spell, x, cast.other_cost(), cast.mode()),
            &self.cost_changers(),
        )
    }

    /// `spell_basis` before `spell`'s targets are chosen: "Spells you cast
    /// that target a creature cost {2} less" (Killian) counts if one could
    /// be, for a kicker, a mode, or X that only that makes payable.
    pub(in crate::engine) fn open_basis(
        &self,
        spell: ObjId,
        x: u32,
        other: bool,
        mode: u8,
    ) -> CostBasis<'_> {
        CostBasis {
            targets: CostTargets::Open,
            ..self.spell_basis(spell, x, other, mode)
        }
    }

    /// What `spell` costs with X as `x`, its targets not yet chosen
    /// (`open_basis`).
    pub(in crate::engine) fn open_requirements(&self, spell: ObjId, x: u32) -> ManaRequirement {
        let cast = self.objects[spell].cast;
        self.cost_of(
            &self.open_basis(spell, x, cast.other_cost(), cast.mode()),
            &self.cost_changers(),
        )
    }

    /// The splice costs of the cards spliced onto `spell` (CR 702.47a,
    /// 601.2f), strive's cost once for each target beyond the first, and
    /// the replicate cost once for each of the `times` it is paid (CR
    /// 702.56a). An {X} in a replicate cost equal to the spell's mana cost
    /// is the spell's `x` (Djinn Illuminatus's ruling).
    pub(super) fn add_splice_and_strive(
        &self,
        spell: ObjId,
        def: &crate::card::CardDef,
        targets: usize,
        times: u32,
        x: u32,
        req: &mut ManaRequirement,
    ) {
        if !self.splices.is_empty()
            && let Some(sp) = self.splices.iter().find(|s| s.spell == spell)
        {
            for (_, d) in &sp.cards {
                if let Some(c) = &self.pool.get(*d).splice {
                    req.add(&c.mana.requirements(0));
                }
            }
        }
        if let Some(s) = &def.strive {
            for _ in 1..targets {
                req.add(&s.requirements(0));
            }
        }
        // CR 702.56a: the replicate cost, once for each time it was paid.
        if times > 0 {
            self.add_replicate(spell, 0, times, x, req);
        }
        for &(s, instance, n) in &self.more_replicates {
            if s == spell {
                self.add_replicate(spell, instance, n, x, req);
            }
        }
    }

    /// The cost of the `instance`th replicate of `spell`, `times` over.
    #[cold]
    pub(super) fn add_replicate(
        &self,
        spell: ObjId,
        instance: u8,
        times: u32,
        x: u32,
        req: &mut ManaRequirement,
    ) {
        let which = self.replicates(spell).get(usize::from(instance)).copied();
        if let Some(r) = which.and_then(|w| self.replicate_cost(spell, w)) {
            for _ in 0..times {
                req.add(&r.requirements(x));
            }
        }
    }

    /// What `spell` costs being cast, its targets not yet chosen, paying
    /// the second of two additional costs if `other` (CR 601.2b, 601.2f:
    /// the total cost includes it), with `mode` chosen, for a spree
    /// spell's mode costs (CR 702.172a): `cost_of` the spell, the
    /// requirement its offer judged.
    pub(in crate::engine) fn open_requirements_as(
        &self,
        spell: ObjId,
        other: bool,
        mode: u8,
    ) -> ManaRequirement {
        self.cost_of(
            &self.open_basis(spell, 0, other, mode),
            &self.cost_changers(),
        )
    }

    /// `open_requirements` with the card `card` spliced onto the spell too
    /// (CR 601.2f: its cost added before the total is reduced).
    pub(in crate::engine) fn spell_requirements_splicing(
        &self,
        spell: ObjId,
        card: crate::card::CardRef,
    ) -> ManaRequirement {
        let cast = self.objects[spell].cast;
        let b = CostBasis {
            weighed: super::ways::Weighed::Splice(card),
            ..self.open_basis(spell, 0, cast.other_cost(), cast.mode())
        };
        self.cost_of(&b, &self.cost_changers())
    }

    /// The mana an activated ability of `source` costs `p`, its
    /// activator: CR 702.193a, a power-up ability of a permanent that
    /// entered this turn costs its mana cost less (702.193b, 118.7).
    pub(in crate::engine) fn activation_mana(
        &self,
        source: ObjId,
        ab: &ActivatedAbility,
        p: PlayerId,
    ) -> ManaRequirement {
        self.activation_mana_x(source, ab, self.least_x(source, ab), p, &[])
    }

    /// "X can't be 0": the least `ab` may cost is with X 1; "X is the mana
    /// value of that card": X is that (Soul Foundry).
    fn least_x(&self, source: ObjId, ab: &ActivatedAbility) -> u32 {
        if ab.cost.x_exiled_mv {
            self.exiled_mv_x(source).unwrap_or(0)
        } else {
            u32::from(ab.cost.x_not_zero)
        }
    }

    /// "X is the mana value of the exiled card" (Soul Foundry, Prototype
    /// Portal; CR 107.3): the mana value of the card exiled with `source`,
    /// of all of them together when its trigger exiled several (Delney,
    /// Streetwise Lookout; CR 607.3), or `None` with none.
    pub(in crate::engine) fn exiled_mv_x(&self, source: ObjId) -> Option<u32> {
        self.exiled_with(source)
            .filter_map(|card| self.objects.get(card))
            .map(|o| self.mana_value(o))
            .reduce(|a, b| a + b)
    }

    /// `activation_mana` with X as `x` (CR 107.3) and `targets` chosen;
    /// "Spend only black mana on X." pays X as that many black symbols.
    /// What the targets take off comes after (`reduce_for_targets`).
    pub(in crate::engine) fn activation_mana_x(
        &self,
        source: ObjId,
        ab: &ActivatedAbility,
        x: u32,
        p: PlayerId,
        targets: &[Target],
    ) -> ManaRequirement {
        // CR 118.9d, 601.2f: an alternative cost of {0} takes the place of
        // the printed mana before any increase or reduction. It has no {X},
        // so a greater X is the printed cost's (Shark Typhoon); so are the
        // permanents and cards given up for a cost (`free_activation`).
        let mut req = if x == 0
            && ab.cost.sacrifice.is_none()
            && ab.cost.discard == 0
            && self.activation_free(source, ab, p)
        {
            ManaRequirement::default()
        } else {
            ab.cost.mana.requirements(x)
        };
        // "The embalm cost is equal to its mana cost." (CR 702.128a).
        if ab.cost.own_mana
            && let Some(o) = self.objects.get(source)
        {
            req.add(&self.pool.get(o.def).mana_cost.requirements(x));
        }
        // Bludgeon Brawl's equip {X}: not a variable, and paid by a free
        // equip ("rather than pay the equip cost") as any cost is.
        if ab.keyword == Some(ActivatedKeyword::OwnManaValue)
            && !self.activation_free(source, ab, p)
            && let Some(o) = self.objects.get(source)
        {
            req.generic += self.mana_value(o);
        }
        // CR 601.2f (by way of 602.2b): increases first, then reductions.
        let changes = self.static_in_play(StaticKinds::ACTIVATION_COST);
        if changes {
            self.static_activation_cost(source, ab, p, CostPass::More, &mut req);
        }
        if !targets.is_empty() && self.target_taxed(ab) {
            self.static_target_cost(p, source, ab, targets, true, &mut req);
        }
        let before = req.generic;
        // CR 601.2f: the player applies reductions in any order. One that
        // "can't reduce the mana in that cost to less than one mana"
        // (Training Grounds) stops only its own reduction there, so it does
        // most before the others.
        if changes {
            self.static_activation_cost(source, ab, p, CostPass::LessToOne, &mut req);
        }
        if ab.keyword == Some(ActivatedKeyword::PowerUp)
            && let Some(o) = self.objects.get(source)
            && o.zone == Zone::Battlefield
            && o.timestamp >= self.turn_started_at
        {
            req.reduce_by(&self.pool.get(o.def).mana_cost);
        }
        if let Some(r) = &ab.reduction {
            self.reduce_activation(source, r, &mut req);
        }
        if changes {
            self.static_activation_cost(source, ab, p, CostPass::Less, &mut req);
        }
        if x > 0
            && let Some(o) = self.objects.get(source)
        {
            self.color_x(self.pool.get(o.def), x, before, &mut req);
        }
        if self.pool.life_for_mana && self.cost_change_sources > 0 {
            self.activation_pay_life(p, &mut req);
        }
        // CR 609.4b: "You may spend mana as though it were mana of any
        // color." (after the cost is determined).
        if self.pool.spend_grants && self.cost_change_sources > 0 {
            self.activation_spend(source).apply(&mut req);
        }
        req
    }

    /// CR 118.9: whether `p` may pay {0} rather than the cost of `ab`, an
    /// ability of `source`: "rather than pay cycling costs" (New
    /// Perspectives), "rather than pay the equip cost of the first equip
    /// ability you activate each turn" (Bruenor Battlehammer).
    #[inline]
    pub(in crate::engine) fn activation_free(
        &self,
        source: ObjId,
        ab: &ActivatedAbility,
        p: PlayerId,
    ) -> bool {
        self.player_static_sources > 0
            && (ab.cycling || ab.is_equip())
            && self.activation_free_now(source, ab, p)
    }

    #[cold]
    #[inline(never)]
    fn activation_free_now(&self, source: ObjId, ab: &ActivatedAbility, p: PlayerId) -> bool {
        use crate::card::PlayerStaticKind;
        self.objects.contains_key(source)
            && self.battlefield.iter().any(|id| {
                let holder = &self.objects[*id];
                holder.controller == p
                    && self.flags_of(holder).has_player_static()
                    && self
                        .printed_in_force(*id)
                        .iter()
                        .chain(
                            self.excepts(holder.except)
                                .flat_map(|x| &self.pool.get(x).except_ability_ids),
                        )
                        .any(|a| {
                            let AbilityDef::PlayerStatic { kind, condition } =
                                self.pool.ability(*a)
                            else {
                                return false;
                            };
                            (match kind {
                                PlayerStaticKind::CyclingFree => ab.cycling,
                                PlayerStaticKind::FirstEquipFree { your_turns } => {
                                    ab.is_equip()
                                        && self.tallied(crate::card::TurnEvent::Equipped, p) == 0
                                        && (!*your_turns || self.active_player == p)
                                }
                                _ => false,
                            }) && condition
                                .is_none_or(|i| self.condition_now(self.pool.condition(i), p, *id))
                        })
            })
    }

    /// `ab` as activated for {0} (`activation_free`), where its printed
    /// cost has more than mana to waive ("Cycling—Pay 2 life.",
    /// "Equip—Sacrifice a creature."): the card is still discarded for
    /// cycling (New Perspectives' ruling). An activation that names a
    /// permanent or card to give up pays the printed cost instead.
    pub(in crate::engine) fn free_activation(
        &self,
        source: ObjId,
        ab: &ActivatedAbility,
        p: PlayerId,
    ) -> Option<ActivatedAbility> {
        if !self.activation_free(source, ab, p) {
            return None;
        }
        let cost = Cost {
            discard_self: ab.cost.discard_self,
            ..Cost::default()
        };
        let more = Cost {
            mana: crate::mana::ManaCost::default(),
            ..ab.cost.clone()
        } != cost;
        more.then(|| ActivatedAbility { cost, ..ab.clone() })
    }

    /// "Activated abilities of artifacts you control cost {1} less to
    /// activate", "Activated abilities cost {2} more to activate unless
    /// they're mana abilities" (`PlayerStaticKind::ActivationCost`; CR
    /// 601.2f by way of 602.2b): the static abilities on the battlefield
    /// that raise or reduce `ab`, an ability of `source` activated by `p`,
    /// as `pass` says.
    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_lines)] // one arm per kind of player static
    fn static_activation_cost(
        &self,
        source: ObjId,
        ab: &ActivatedAbility,
        p: PlayerId,
        pass: CostPass,
        req: &mut ManaRequirement,
    ) {
        use crate::card::{AbilitySources, PlayerStaticKind, RulePlayers};
        let Some(obj) = self.objects.get(source) else {
            return;
        };
        for id in &self.battlefield {
            let holder = &self.objects[*id];
            if !self.flags_of(holder).has_player_static() {
                continue;
            }
            // A copy exception's abilities too ("except it has 'This
            // Equipment's equip abilities cost {2} less to activate.'",
            // Firion, Wild Rose Warrior).
            let except = self
                .excepts(holder.except)
                .flat_map(|x| &self.pool.get(x).except_ability_ids);
            for a in self.printed_in_force(*id).iter().chain(except) {
                let AbilityDef::PlayerStatic {
                    kind:
                        PlayerStaticKind::ActivationCost {
                            sources,
                            by,
                            more,
                            min_one,
                            class,
                            activator,
                            per,
                            // Judged once the targets are known
                            // (`static_target_cost`).
                            target: None,
                        },
                    condition,
                } = self.pool.ability(*a)
                else {
                    continue;
                };
                let you = holder.controller;
                let kind = match (*more, *min_one) {
                    (true, _) => CostPass::More,
                    (false, true) => CostPass::LessToOne,
                    (false, false) => CostPass::Less,
                };
                if kind != pass
                    || !class.includes(ab)
                    || *class == crate::card::AbilityClass::FirstOfArtifact
                        && self.artifact_ability_used & (1 << p.index().min(7)) != 0
                    || match activator {
                        Some(RulePlayers::You) => p != you,
                        Some(RulePlayers::Opponents) => p == you,
                        _ => false,
                    }
                    || !match sources {
                        AbilitySources::Any => true,
                        // Only permanents' abilities ("of artifacts you
                        // control").
                        AbilitySources::Filter(f) => {
                            self.filter_matches(self.pool.filter(*f), source, *id, you)
                        }
                        // "of creature cards in your graveyard".
                        AbilitySources::GraveyardCards(f) => {
                            obj.zone == crate::state::Zone::Graveyard
                                && obj.owner == you
                                && self.characteristics(source).is_some_and(|c| {
                                    self.pool.filter(*f).matches(
                                        source,
                                        you,
                                        &c,
                                        Some(*id),
                                        Some(you),
                                    )
                                })
                        }
                        // CR 201.3: the chosen name, in any zone.
                        AbilitySources::ChosenName => holder.chosen.card_ref().is_some_and(|d| {
                            let name = self.current_name(source);
                            self.pool.shares_name(self.pool.def_name(d), name)
                        }),
                    }
                    || condition
                        .is_some_and(|i| !self.condition_now(self.pool.condition(i), you, *id))
                {
                    continue;
                }
                let mut off = u32::from(*by);
                // "cost {X} less to activate, where X is Agatha's power".
                if let Some(n) = per {
                    off = off.saturating_mul(self.eval_num_of(*n, *id, you));
                }
                if *more {
                    req.generic += off;
                    continue;
                }
                // "This effect can't reduce the mana in that cost to less
                // than one mana."
                if *min_one {
                    off = off.min(req.total().saturating_sub(1));
                }
                req.generic -= off.min(req.generic);
            }
        }
    }

    /// Whether `ab`'s cost depends on its first target: "This ability
    /// costs {1} less to activate if it targets a creature with power 3
    /// or less", or an equip ability while some card has "Equip abilities
    /// you activate that target this creature cost {2} less".
    pub(in crate::engine) fn target_reduces(&self, ab: &ActivatedAbility) -> bool {
        ab.reduction
            .as_ref()
            .is_some_and(|r| r.target.is_some() || r.per_target.is_some())
            || (self.pool.equip_discounts && ab.is_equip())
            || (self.pool.equip_discounts && !ab.targets.is_empty())
            || self.target_taxed(ab)
    }

    /// Whether `ab` has targets and some permanent has "Abilities your
    /// opponents activate that target a Merfolk you control cost {2} more".
    pub(in crate::engine) fn target_taxed(&self, ab: &ActivatedAbility) -> bool {
        !ab.targets.is_empty() && self.target_costs_in_play()
    }

    /// Whether a permanent on the battlefield may raise the cost of plain
    /// mana abilities (`plain_mana_taxed`).
    #[inline]
    pub(in crate::engine) fn mana_taxes_in_play(&self) -> bool {
        self.pool.mana_ability_taxes
            && self.static_in_play(StaticKinds::ACTIVATION_COST)
            && self.battlefield.iter().any(|id| {
                self.flags_of(&self.objects[*id]).has_player_static()
                    && self
                        .printed_in_force(*id)
                        .iter()
                        .any(|a| self.pool.ability(*a).taxes_mana_abilities())
            })
    }

    /// Whether `{T}: Add {G}` of `source` costs `p` mana (Oppressive Rays:
    /// "Activated abilities of enchanted creature cost {3} more to
    /// activate."; CR 605.1a, 602.2b). Such a permanent is no plain source
    /// of mana. Only asked while `mana_taxes_in_play`.
    #[cold]
    #[inline(never)]
    pub(in crate::engine) fn plain_mana_taxed(&self, p: PlayerId, source: ObjId) -> bool {
        let plain = ActivatedAbility {
            free_targets: 0,
            cost: Cost {
                tap: true,
                ..Cost::default()
            },
            targets: Vec::new(),
            effects: vec![crate::card::Effect::AddMana(vec![
                crate::mana::Mana::Colorless,
            ])],
            sorcery_speed: false,
            per_turn: 0,
            conditions: Vec::new(),
            once_ever: false,
            from_hand: false,
            cycling: false,
            from_graveyard: false,
            from_exile: false,
            also_battlefield: false,
            keyword: None,
            text: String::new(),
            reduction: None,
            counted: false,
            equip: false,
            activators: None,
        };
        self.activation_mana(source, &plain, p).total() > 0
    }

    /// Whether a permanent on the battlefield changes activated abilities'
    /// costs by their targets (`static_target_cost`).
    #[inline]
    pub(in crate::engine) fn target_costs_in_play(&self) -> bool {
        self.pool.activation_target_costs
            && self.static_in_play(StaticKinds::TARGET_COST)
            && self.battlefield.iter().any(|id| {
                self.flags_of(&self.objects[*id]).has_player_static()
                    && self.printed_in_force(*id).iter().any(|a| {
                        matches!(
                            self.pool.ability(*a),
                            AbilityDef::PlayerStatic {
                                kind: crate::card::PlayerStaticKind::ActivationCost {
                                    target: Some(_),
                                    ..
                                },
                                ..
                            }
                        )
                    })
            })
    }

    /// "Abilities your opponents activate that target a Merfolk you
    /// control cost {2} more to activate.", "Equip abilities you activate
    /// that target enchanted creature cost {3} less to activate." (CR
    /// 601.2f by way of 602.2b): what the static abilities on the
    /// battlefield that look at targets add to (`more_pass`) or take off
    /// `ab`, an ability of `source` that `p` activates with `targets`,
    /// each once.
    #[cold]
    #[inline(never)]
    pub(in crate::engine) fn static_target_cost(
        &self,
        p: PlayerId,
        source: ObjId,
        ab: &ActivatedAbility,
        targets: &[Target],
        more_pass: bool,
        req: &mut ManaRequirement,
    ) {
        use crate::card::{AbilitySources, PlayerStaticKind, RulePlayers};
        for id in &self.battlefield {
            let holder = &self.objects[*id];
            if !self.flags_of(holder).has_player_static() {
                continue;
            }
            let you = holder.controller;
            for a in self.printed_in_force(*id) {
                let AbilityDef::PlayerStatic {
                    kind:
                        PlayerStaticKind::ActivationCost {
                            sources,
                            by,
                            more,
                            class,
                            activator,
                            target: Some(f),
                            ..
                        },
                    condition,
                } = self.pool.ability(*a)
                else {
                    continue;
                };
                let f = self.pool.filter(*f);
                let aimed = targets.iter().any(|t| {
                    matches!(t, Target::Object(x) if !f.enchanted
                        || holder.attached_to == Some(*x))
                        && self.target_fits(f, *t, you, *id)
                });
                if *more != more_pass
                    || !aimed
                    || !class.includes(ab)
                    || match activator {
                        Some(RulePlayers::You) => p != you,
                        Some(RulePlayers::Opponents) => p == you,
                        _ => false,
                    }
                    || match sources {
                        AbilitySources::Filter(s) => {
                            !self.filter_matches(self.pool.filter(*s), source, *id, you)
                        }
                        _ => false,
                    }
                    || condition
                        .is_some_and(|i| !self.condition_now(self.pool.condition(i), you, *id))
                {
                    continue;
                }
                if *more {
                    req.generic += u32::from(*by);
                } else {
                    req.generic -= u32::from(*by).min(req.generic);
                }
            }
        }
    }

    /// What `targets` take off the cost `req` of `ab`, an ability of
    /// `source` (their increases are in it already, `activation_mana_x`).
    #[cold]
    pub(in crate::engine) fn reduce_for_targets(
        &self,
        p: PlayerId,
        source: ObjId,
        ab: &ActivatedAbility,
        targets: &[Target],
        req: &mut ManaRequirement,
    ) {
        if let Some(t) = targets.first() {
            self.reduce_for_target(p, source, ab, *t, req);
            if self.target_taxed(ab) {
                self.static_target_cost(p, source, ab, targets, false, req);
            }
        }
    }

    /// CR 601.2f (by way of 602.2b): what `t` as the first target takes
    /// off the cost of `ab`, an ability of `source`.
    #[cold]
    fn reduce_for_target(
        &self,
        p: PlayerId,
        source: ObjId,
        ab: &ActivatedAbility,
        t: Target,
        req: &mut ManaRequirement,
    ) {
        if let Some(r) = &ab.reduction
            && let Some(f) = &r.target
            && self.target_fits(f, t, p, source)
        {
            req.reduce_by(&r.by);
        }
        if let Some(r) = &ab.reduction
            && let Some(per) = r.per_target
            && let Target::Object(id) = t
        {
            let n = match per {
                crate::card::PerTarget::Counters(k) => {
                    self.objects.get(id).map_or(0, |o| o.counters(k))
                }
                crate::card::PerTarget::Colors => self.characteristics(id).map_or(0, |c| {
                    u32::try_from(c.colors.iter().count()).unwrap_or(u32::MAX)
                }),
            };
            for _ in 0..n.min(64) {
                req.reduce_by(&r.by);
            }
        }
        if self.pool.equip_discounts
            && ab.is_equip()
            && let Target::Object(id) = t
            && let Some(o) = self.objects.get(id)
        {
            // (None from a creature that has lost its abilities: Humility.)
            let off = u32::from(self.pool.get(o.def).equip_discount);
            let off = if off > 0 && self.printed_abilities_lost(id) {
                0
            } else {
                off
            };
            req.generic -= off.min(req.generic);
        } else if self.pool.equip_discounts
            && let Target::Object(id) = t
            && let Some(o) = self.objects.get(id)
            && self.pool.get(o.def).equipment_discount
            && !self.printed_abilities_lost(id)
            && self.objects.get(source).is_some_and(|s| s.controller == p)
            && self
                .characteristics(source)
                .is_some_and(|c| c.has_subtype(crate::card::Subtype::EQUIPMENT))
        {
            // "Activated abilities of Equipment you control that target
            // this creature cost {1} less to activate." (Bladegraft
            // Aspirant): any ability of an Equipment, equip or not.
            let off = u32::from(self.pool.get(o.def).equip_discount);
            req.generic -= off.min(req.generic);
        }
    }

    /// `req` for `ab` with its cheapest legal first target (an ability
    /// whose cost depends on it is offered if some target makes it
    /// payable; the targets are then limited to those, CR 601.2c).
    #[cold]
    #[inline(never)]
    pub(super) fn cheapest_target_mana(
        &self,
        p: PlayerId,
        source: ObjId,
        ab: &ActivatedAbility,
        req: ManaRequirement,
    ) -> ManaRequirement {
        let Some(spec) = ab.targets.first() else {
            return req;
        };
        let taxed = self.target_taxed(ab);
        self.legal_targets(p, *spec, Some(source))
            .into_iter()
            .map(|t| {
                let mut r = if taxed {
                    self.activation_mana_x(source, ab, self.least_x(source, ab), p, &[t])
                } else {
                    req
                };
                self.reduce_for_targets(p, source, ab, &[t], &mut r);
                r
            })
            .min_by_key(ManaRequirement::total)
            .unwrap_or(req)
    }

    /// CR 601.2f (by way of 602.2b): "This ability costs {1} less to
    /// activate for each Town you control", "... if you've drawn three or
    /// more cards this turn".
    #[cold]
    fn reduce_activation(
        &self,
        source: ObjId,
        r: &crate::card::ActivationReduction,
        req: &mut ManaRequirement,
    ) {
        let Some(p) = self.objects.get(source).map(|o| o.controller) else {
            return;
        };
        let times = match (&r.each, &r.condition) {
            (Some(count), _) => {
                let ctx = EffectCtx::new(source, p);
                self.eval_count(count, &ctx)
            }
            (None, Some(c)) => u32::from(self.condition_now(c, p, source)),
            (None, None) => 0,
        };
        // Past the ability's whole cost, more reductions change nothing.
        for _ in 0..times.min(32) {
            req.reduce_by(&r.by);
        }
    }

    /// Emerge's reduction of a cost `req` by the permanent `c` sacrificed
    /// for it: its mana value, generic mana only (CR 702.119a).
    pub(in crate::engine) fn reduce_for_emerge(&self, req: &mut ManaRequirement, c: ObjId) {
        let mv = self.mana_value(&self.objects[c]);
        adjust_generic(req, -i32::try_from(mv).unwrap_or(i32::MAX));
    }

    /// Offering's: its mana cost, colored mana included, any excess off
    /// generic (CR 702.48c, 118.7).
    pub(in crate::engine) fn reduce_for_offering(&self, req: &mut ManaRequirement, c: ObjId) {
        req.reduce_by(&self.pool.get(self.objects[c].def).mana_cost);
    }

    /// Whether `t` matches a target-cost filter (a permanent's current
    /// characteristics and state).
    pub(in crate::engine) fn target_fits(
        &self,
        f: &crate::card::ObjFilter,
        t: Target,
        p: PlayerId,
        source: ObjId,
    ) -> bool {
        let Target::Object(id) = t else {
            return false;
        };
        let Some(o) = self.objects.get(id) else {
            return false;
        };
        // "if it targets a spell or ability that targets a creature you
        // control with power 7 or greater" (Not of This World): a spell
        // or ability on the stack, judged by its targets alone.
        if let Some(t) = &f.targeting
            && o.zone == crate::state::Zone::Stack
        {
            return self.spell_targets(o, t, p, Some(source));
        }
        self.characteristics(id)
            .is_some_and(|c| f.matches(id, o.controller, &c, Some(source), Some(p)))
            && self.status_ok(f, id)
    }

    /// The sources `p` may tap to foretell a card (CR 702.143a): restricted
    /// mana that allows it first.
    /// The foretell special action's cost for `p` (CR 702.143a): {2}, {1}
    /// less for each "Foretelling cards from your hand costs {1} less"
    /// (Cosmos Charger).
    pub(in crate::engine) fn foretell_cost(&self, p: PlayerId) -> crate::mana::ManaCost {
        let less = if self.player_static_sources > 0 {
            self.player_statics()
                .filter(|(who, k)| {
                    *who == p && *k == crate::card::PlayerStaticKind::ForetellCheaperAnyTurn
                })
                .count()
        } else {
            0
        };
        crate::mana::ManaCost::parse(match less {
            0 => "{2}",
            1 => "{1}",
            _ => "{0}",
        })
        .expect("a mana cost")
    }

    /// The total mana cost `spell` pays as its casting finishes (CR
    /// 601.2f): `spell_requirements`, emerge's reduction by the creature
    /// sacrificed.
    pub(in crate::engine) fn cast_requirements(
        &self,
        spell: ObjId,
        sacrifice: Option<ObjId>,
    ) -> ManaRequirement {
        let obj = &self.objects[spell];
        // CR 702.119a: emerge's cost is reduced by the sacrificed
        // creature's mana value (generic mana only, CR 601.2f).
        // CR 702.48c: offering's by its mana cost.
        let given = sacrifice.filter(|c| {
            (self.offered.contains(&spell)
                || self.pool.get(obj.def).emerge && obj.alt == AltCast::AltCost
                || obj.alt == AltCast::Granted && self.granted_emerge(spell))
                && self.characteristics(*c).is_some()
        });
        let basis = CostBasis {
            given,
            ..self.spell_basis(
                spell,
                self.x_of(spell),
                obj.cast.other_cost(),
                obj.cast.mode(),
            )
        };
        self.cost_of(&basis, &self.cost_changers())
    }
}
