//! Combat (CR 506–511): attacker and blocker legality, declarations, and damage assignment.

use smallvec::SmallVec;

use super::MAX_DIVISION_OPTIONS;
use crate::card::{AbilityDef, BlockRule, Keyword, TaxScope};
use crate::decision::Choice;
use crate::event::Event;
use crate::ids::{ObjId, PlayerId};
use crate::state::{Attacker, Characteristics, DamageAssignment, Flow, GameState, Target, Zone};

impl GameState {
    // ----- combat -----------------------------------------------------------------------

    /// CR 508.1a: untapped creatures controlled since the turn began or with
    /// haste, without defender unless they can attack as though they didn't
    /// have it (CR 702.3b).
    pub(super) fn eligible_attackers(&self, p: PlayerId) -> impl Iterator<Item = ObjId> + '_ {
        self.creatures_of(p).filter(move |id| {
            let o = &self.objects[*id];
            let c = self.characteristics(*id).expect("creature exists");
            !o.tapped
                // "they can't also be battles".
                && !c.is_battle()
                && (o.controlled_since_turn_start || c.has(Keyword::Haste))
                && (!c.has(Keyword::Defender) || c.has(Keyword::AttackDespiteDefender))
                && !c.has(Keyword::CantAttack)
                && self.unless_rules_allow(*id, &c, false)
                // "they can't attack this turn" (`attack_bans`, Peace in
                // Our Time) too.
                && ((self.player_static_sources == 0
                    && self.attack_bans.is_empty()
                    && self.attack_bans_until.is_empty()
                    && self.attack_you_bans.is_empty())
                    || self.may_attack_something(*id, p))
                // "Only land creatures can attack during that combat
                // phase." (Bumi, Unleashed).
                && self
                    .combat_attackers
                    .as_ref()
                    .is_none_or(|f| f.matches(*id, o.controller, &c, None, Some(p)))
        })
    }

    /// Whether `id` may attack something `p`'s opponent offers despite
    /// "Creatures with flying can't attack you [or planeswalkers you
    /// control]" (CR 508.1c): the player, a planeswalker, or a battle.
    fn may_attack_something(&self, id: ObjId, p: PlayerId) -> bool {
        let defender = self.opponent(p);
        !self.attack_banned(id, Target::Player(defender))
            || self
                .planeswalkers_of(defender)
                .any(|pw| !self.attack_banned(id, Target::Object(pw)))
            || self
                .attackable_battles(defender)
                .any(|b| !self.attack_banned(id, Target::Object(b)))
    }

    /// "Can't attack unless ..." / "can't block unless ..." (CR 508.1c,
    /// 509.1c): whether `id`'s conditions let it attack (or block).
    fn unless_rules_allow(
        &self,
        id: ObjId,
        c: &crate::state::Characteristics,
        block: bool,
    ) -> bool {
        // Printed or granted (`attack_rule_sources` counts both kinds of
        // source).
        if self.attack_rule_sources == 0 {
            return true;
        }
        let o = &self.objects[id];
        c.abilities.iter().all(|a| match self.pool.ability(*a) {
            AbilityDef::AttackUnless {
                condition,
                attack: at,
                block: bl,
                negated,
            } => {
                let applies = if block { *bl } else { *at };
                let cond = self.pool.condition(*condition);
                // Judged on the whole declaration (`set_rules_allow`).
                if *negated && matches!(cond, crate::card::StaticCondition::OthersInCombat { .. }) {
                    return true;
                }
                !applies || self.condition_now(cond, o.controller, id) != *negated
            }
            _ => true,
        })
    }

    /// "Can't attack unless at least two other creatures attack" (CR
    /// 508.1c, 509.1c): whether `id`'s declaration-wide conditions hold
    /// with the other creatures of `set` attacking (or blocking).
    fn set_rules_allow(&self, id: ObjId, set: &[ObjId], block: bool) -> bool {
        let Some(o) = self.objects.get(id) else {
            return true;
        };
        if self.attack_rule_sources == 0 {
            return true;
        }
        let Some(c) = self.characteristics(id) else {
            return true;
        };
        c.abilities.iter().all(|a| match self.pool.ability(*a) {
            AbilityDef::AttackUnless {
                condition,
                attack: at,
                block: bl,
                negated,
            } if (if block { *bl } else { *at }) => match self.pool.condition(*condition) {
                crate::card::StaticCondition::OthersInCombat {
                    filter, at_least, ..
                } => {
                    // "a creature with greater power also attacks" (Okk):
                    // greater than this creature's.
                    let filter = &*if filter.same.is_some() {
                        self.source_filter(filter, Some(id), None)
                    } else {
                        std::borrow::Cow::Borrowed(filter)
                    };
                    let n = set
                        .iter()
                        .filter(|x| **x != id)
                        .filter(|x| {
                            let Some(xo) = self.objects.get(**x) else {
                                return false;
                            };
                            self.characteristics(**x).is_some_and(|xc| {
                                filter.matches(
                                    **x,
                                    xo.controller,
                                    &xc,
                                    Some(id),
                                    Some(o.controller),
                                )
                            }) && self.status_ok(filter, **x)
                        })
                        .count();
                    // "can only attack alone": no other creature may.
                    (n >= *at_least as usize) != *negated
                }
                _ => true,
            },
            _ => true,
        })
    }

    /// The generic mana attack taxes ask for declaring `set` (each
    /// attacker with what it attacks; CR 508.1d, 508.1g): "Creatures can't
    /// attack you unless their controller pays {2} for each creature they
    /// control that's attacking you", "Enchanted creature can't attack
    /// unless its controller pays {3}".
    pub(super) fn attack_tax(&self, set: &[(ObjId, Target)]) -> u32 {
        if self.attack_rule_sources == 0 || set.is_empty() {
            return 0;
        }
        let attacking = |controller: PlayerId, planeswalkers: bool| {
            set.iter()
                .filter(|(_, at)| match at {
                    Target::Player(p) => *p == controller,
                    Target::Object(pw) => {
                        planeswalkers
                            && self
                                .objects
                                .get(*pw)
                                .is_some_and(|x| x.controller == controller)
                            && self
                                .characteristics(*pw)
                                .is_some_and(|c| c.is_planeswalker())
                    }
                })
                .count()
        };
        // "Until your next turn, creatures can't attack you or
        // planeswalkers you control unless ..." (Forbidding Spirit).
        let lasting: u32 = self
            .attack_you_taxes
            .iter()
            .map(|(p, g)| {
                u32::try_from(attacking(*p, true))
                    .unwrap_or(u32::MAX)
                    .saturating_mul(*g)
            })
            .fold(0, u32::saturating_add);
        let lasting = lasting.saturating_add(self.turn_tax(false, set.len()));
        lasting.saturating_add(self.combat_tax(|scope, controller, attached| {
            match scope {
                TaxScope::AttackingYou { planeswalkers, .. } => {
                    attacking(controller, planeswalkers)
                }
                TaxScope::AttackingPlaneswalkers => {
                    attacking(controller, true) - attacking(controller, false)
                }
                TaxScope::AttackingYouNot(color) => set
                    .iter()
                    .filter(|(id, at)| {
                        *at == Target::Player(controller)
                            && self
                                .characteristics(*id)
                                .is_some_and(|c| !c.colors.contains(color))
                    })
                    .count(),
                TaxScope::Enchanted { attack: true, .. } | TaxScope::This { attack: true, .. } => {
                    set.iter().filter(|(id, _)| Some(*id) == attached).count()
                }
                _ => 0,
            }
        }))
    }

    /// The generic mana block taxes ask of the defending player for
    /// `blocks` (CR 509.1d, 509.1f): "Enchanted creature can't block
    /// unless its controller pays {3}" (once for the creature, however
    /// many it blocks), "Enchanted creature can't be blocked unless
    /// defending player pays {3} for each creature they control that's
    /// blocking it".
    pub(super) fn block_tax(&self, blocks: &[(ObjId, ObjId)]) -> u32 {
        if self.attack_rule_sources == 0 || blocks.is_empty() {
            return 0;
        }
        let lasting = if self.turn_combat_taxes.is_empty() {
            0
        } else {
            let mut blockers: SmallVec<[ObjId; 4]> = SmallVec::new();
            for (b, _) in blocks {
                if !blockers.contains(b) {
                    blockers.push(*b);
                }
            }
            self.turn_tax(true, blockers.len())
        };
        lasting.saturating_add(self.combat_tax(|scope, _, attached| match scope {
            TaxScope::Enchanted { block: true, .. } | TaxScope::This { block: true, .. } => {
                usize::from(blocks.iter().any(|(b, _)| Some(*b) == attached))
            }
            TaxScope::EnchantedBlocked => {
                let mut blockers: SmallVec<[ObjId; 4]> = SmallVec::new();
                for (b, a) in blocks {
                    if Some(*a) == attached && !blockers.contains(b) {
                        blockers.push(*b);
                    }
                }
                blockers.len()
            }
            // Once for the creature, if it blocks such a creature.
            TaxScope::ThisBlockingPower(n) => usize::from(blocks.iter().any(|(b, a)| {
                Some(*b) == attached
                    && self
                        .characteristics(*a)
                        .is_some_and(|c| c.power >= i16::from(n))
            })),
            // CR 509.1d: each creature declared as a blocker, once however
            // many it blocks.
            TaxScope::Blocking => {
                let mut blockers: SmallVec<[ObjId; 4]> = SmallVec::new();
                for (b, _) in blocks {
                    if !blockers.contains(b) {
                        blockers.push(*b);
                    }
                }
                blockers.len()
            }
            _ => 0,
        }))
    }

    /// What the turn's combat taxes (`GameState::turn_combat_taxes`; `block`:
    /// those on blocking) ask for `n` creatures.
    fn turn_tax(&self, block: bool, n: usize) -> u32 {
        let n = u32::try_from(n).unwrap_or(u32::MAX);
        self.turn_combat_taxes
            .iter()
            .filter(|(b, _)| *b == block)
            .fold(0, |sum, (_, g)| sum.saturating_add(n.saturating_mul(*g)))
    }

    /// The taxes of every `AbilityDef::CombatTax` on the battlefield whose
    /// condition holds: `creatures(scope, its controller, about)`
    /// creatures each, at its rate, `about` being what its source is
    /// attached to, or the source itself for `TaxScope::This`.
    fn combat_tax(&self, creatures: impl Fn(TaxScope, PlayerId, Option<ObjId>) -> usize) -> u32 {
        let mut total = 0u32;
        for src in self.battlefield.iter().copied() {
            let Some(c) = self.characteristics(src) else {
                continue;
            };
            for a in &c.abilities {
                let AbilityDef::CombatTax(t) = self.pool.ability(*a) else {
                    continue;
                };
                let o = &self.objects[src];
                if let Some(cond) = t.condition
                    && !self.condition_now(self.pool.condition(cond), o.controller, src)
                {
                    continue;
                }
                // The creature the tax is about: the enchanted one, or
                // the source itself.
                let about = if matches!(
                    t.scope,
                    TaxScope::This { .. } | TaxScope::ThisBlockingPower(_)
                ) {
                    Some(src)
                } else {
                    o.attached_to
                };
                let n = creatures(t.scope, o.controller, about);
                if n == 0 {
                    continue;
                }
                let per = t.per.map_or(1, |k| self.eval_num_of(k, src, o.controller));
                let n = u32::try_from(n).unwrap_or(u32::MAX);
                total = total.saturating_add(n.saturating_mul(t.generic).saturating_mul(per));
            }
        }
        total
    }

    /// What declaring `set` costs besides mana taxes (CR 508.1d, 508.1g):
    /// how many times {W/P} (Norn's Annex) and how many lands to sacrifice
    /// (Flooded Woodlands).
    pub(super) fn attack_dues(&self, set: &[(ObjId, Target)]) -> (u32, u32) {
        let (mut phyrexian, mut lands) = (0u32, 0u32);
        if self.attack_rule_sources == 0 || set.is_empty() {
            return (0, 0);
        }
        for src in self.battlefield.iter().copied() {
            let Some(c) = self.characteristics(src) else {
                continue;
            };
            for a in &c.abilities {
                let AbilityDef::CombatTax(t) = self.pool.ability(*a) else {
                    continue;
                };
                let me = self.objects[src].controller;
                match t.scope {
                    TaxScope::AttackingYouPhyrexian => {
                        for (_, at) in set {
                            phyrexian += u32::from(match at {
                                Target::Player(p) => *p == me,
                                Target::Object(pw) => {
                                    self.objects.get(*pw).is_some_and(|x| x.controller == me)
                                        && self
                                            .characteristics(*pw)
                                            .is_some_and(|c| c.is_planeswalker())
                                }
                            });
                        }
                    }
                    TaxScope::LandForEach(color) => {
                        for (id, _) in set {
                            lands += u32::from(
                                self.characteristics(*id)
                                    .is_some_and(|c| c.colors.contains(color)),
                            );
                        }
                    }
                    _ => {}
                }
            }
        }
        (phyrexian, lands)
    }

    /// Whether the active player can pay `tax` generic mana and `dues`
    /// (`attack_dues`) together: each {W/P} with {W} or 2 life.
    pub(super) fn attack_dues_payable(&self, tax: u32, (phyrexian, lands): (u32, u32)) -> bool {
        let p = self.active_player;
        if phyrexian == 0 && lands == 0 {
            return self.can_pay_generic(p, tax);
        }
        if lands > 0 && self.sacrificable_lands(p).len() < lands as usize {
            return false;
        }
        self.can_pay_to_attack(p, &Self::annex_requirement(tax, phyrexian, None))
    }

    /// `id` attacked or blocked (`fought_since_upkeep`).
    pub(super) fn note_fought(&mut self, id: ObjId) {
        if !self.pool.history(crate::card::CardPool::HISTORY_FOUGHT) {
            return;
        }
        for p in self.players_in_game().collect::<Vec<_>>() {
            if !self.fought_since_upkeep.contains(&(p, id)) {
                self.fought_since_upkeep.push((p, id));
            }
        }
    }

    /// `tax` generic mana and `n` times {W/P}, `life` of them with 2 life.
    fn annex_requirement(tax: u32, n: u32, life: Option<u32>) -> crate::mana::ManaRequirement {
        let small = |n: u32| u8::try_from(n).unwrap_or(u8::MAX);
        crate::mana::ManaRequirement {
            generic: tax,
            phyrexian: [small(n), 0, 0, 0, 0],
            life_symbols: life.map(small),
            ..Default::default()
        }
    }

    fn sacrificable_lands(&self, p: PlayerId) -> Vec<ObjId> {
        self.permanents_of(p)
            .filter(|id| {
                self.characteristics(*id).is_some_and(|c| c.is_land())
                    && self.can_be_sacrificed(*id)
            })
            .collect()
    }

    /// Pay the attack taxes: the mana, with each {W/P} in {W} or life as
    /// the player chooses, then the lands (CR 508.1h-i).
    fn pay_attack_dues(&mut self, p: PlayerId, tax: u32, dues: (u32, u32)) {
        use crate::decision::{Choice, DecisionKind};
        let (phyrexian, lands) = dues;
        if phyrexian > 0 {
            // The player says how many are paid with life, mana first.
            let ways: Vec<u32> = (0..=phyrexian)
                .filter(|n| {
                    self.can_pay_to_attack(p, &Self::annex_requirement(tax, phyrexian, Some(*n)))
                })
                .collect();
            let k = if ways.len() > 1 {
                self.choose_mid(
                    p,
                    DecisionKind::ChooseCard,
                    ways.iter().copied().map(Choice::X).collect(),
                )
            } else {
                0
            };
            let life = ways.get(k).copied();
            let req = Self::annex_requirement(tax, phyrexian, life);
            self.pay(p, &req);
        } else {
            self.pay_tax_chosen(p, tax);
        }
        for _ in 0..lands {
            let options = self.sacrificable_lands(p);
            if options.is_empty() {
                break;
            }
            let k = self.choose_mid(
                p,
                DecisionKind::ChooseCard,
                options.iter().copied().map(Choice::Sacrifice).collect(),
            );
            self.sacrifice(options[k]);
        }
    }

    /// Whether the active player can pay the attack taxes of `set`, each
    /// attacker attacking what costs least (the defending player, one of
    /// their planeswalkers, or a battle they protect): the taxes are per
    /// creature, so the cheapest declaration is the sum of those.
    pub(super) fn attack_set_affordable(&self, set: &[ObjId]) -> bool {
        if self.attack_rule_sources == 0 || set.is_empty() {
            return true;
        }
        let d = self.opponent(self.active_player);
        let mut targets: SmallVec<[Target; 4]> = SmallVec::new();
        targets.push(Target::Player(d));
        targets.extend(self.planeswalkers_of(d).map(Target::Object));
        targets.extend(self.attackable_battles(d).map(Target::Object));
        let (mut total, mut dues) = (0u32, (0u32, 0u32));
        for id in set {
            // Not what it can't attack ("creatures can't attack you").
            let mut may = targets.clone();
            may.retain(|t| !self.attack_banned(*id, *t));
            total = total.saturating_add(self.least_attack_tax(*id, &may));
            let least = self.least_attack_dues(&[*id], &may);
            dues = (dues.0 + least.0, dues.1 + least.1);
        }
        if !self.attack_dues_payable(total, dues) {
            return false;
        }
        // "can't attack unless you sacrifice two Islands" (CR 508.1h).
        if self.attack_cost_cards > 0 && !self.attack_costs_payable_together(set) {
            return false;
        }
        // CR 508.1f comes before 508.1i: the attackers are tapped before
        // the cost is paid, so an attacker without vigilance can't tap for
        // mana to pay it (Paradise Druid under Ghostly Prison). Judged on a
        // copy with them tapped, only when the tax is real and an attacker
        // could be a mana source.
        let p = self.active_player;
        let taps: SmallVec<[ObjId; 8]> = set
            .iter()
            .copied()
            .filter(|id| {
                !self.objects[*id].tapped
                    && !self
                        .characteristics(*id)
                        .is_some_and(|c| c.has(Keyword::Vigilance))
            })
            .collect();
        if (total == 0 && dues.0 == 0)
            || !taps.iter().any(|id| {
                self.flags_of(&self.objects[*id]).has_mana_ability()
                    || self.mana_sources(p).iter().any(|(s, _)| s == id)
                    || self.grant_sources > 0
            })
        {
            return true;
        }
        let mut after = self.clone();
        for id in taps {
            after.tap(id);
        }
        after.attack_dues_payable(total, dues)
    }

    /// The least `attack_dues` of `set`, wherever each attacks.
    fn least_attack_dues(&self, set: &[ObjId], targets: &[Target]) -> (u32, u32) {
        set.iter().fold((0, 0), |(w, l), id| {
            let least = targets
                .iter()
                .map(|t| self.attack_dues(&[(*id, *t)]))
                .min()
                .unwrap_or((0, 0));
            (w + least.0, l + least.1)
        })
    }

    /// The non-mana costs to attack with `id` (`AbilityDef::AttackCost`,
    /// CR 508.1d): each one's effects and its ability.
    pub(super) fn attack_costs_of(&self, id: ObjId) -> SmallVec<[crate::card::AbilityId; 1]> {
        if self.attack_cost_cards == 0 {
            return SmallVec::new();
        }
        self.characteristics(id).map_or_else(SmallVec::new, |c| {
            c.abilities
                .iter()
                .copied()
                .filter(|a| matches!(self.pool.ability(*a), AbilityDef::AttackCost(_)))
                .collect()
        })
    }

    /// The context `id`'s attack cost `a` is paid in: its controller
    /// doing it, `id` the source.
    fn attack_cost_ctx(&self, id: ObjId, a: crate::card::AbilityId) -> super::casting::EffectCtx {
        super::casting::EffectCtx {
            counts: self.pool.counts_owner(a),
            ..super::casting::EffectCtx::new(id, self.objects[id].controller)
        }
    }

    /// Whether every non-mana cost to attack with `id` can be paid now
    /// (CR 508.1d: one that can't be paid isn't required, and the
    /// creature can't attack).
    pub(super) fn attack_costs_payable(&self, id: ObjId) -> bool {
        self.attack_costs_of(id).into_iter().all(|a| {
            let AbilityDef::AttackCost(act) = self.pool.ability(a) else {
                return true;
            };
            let ctx = self.attack_cost_ctx(id, a);
            act.iter().all(|e| self.can_do(&ctx, e))
        })
    }

    /// Whether the non-mana costs to attack with every creature of `set`
    /// can be paid together (CR 508.1d): two Leviathans with three
    /// Islands can each pay alone, not both. With two or more such
    /// costs, they are paid in order on a copy of the game, each choice
    /// its first option.
    fn attack_costs_payable_together(&self, set: &[ObjId]) -> bool {
        let costed: SmallVec<[ObjId; 4]> = set
            .iter()
            .copied()
            .filter(|id| !self.attack_costs_of(*id).is_empty())
            .collect();
        if !costed.iter().all(|id| self.attack_costs_payable(*id)) {
            return false;
        }
        if costed.len() < 2 {
            return true;
        }
        let mut after = self.clone();
        after.mid = crate::state::MidDecision {
            armed: true,
            ..Default::default()
        };
        for id in costed {
            if !after.attack_costs_payable(id) {
                return false;
            }
            after.pay_attack_costs(id);
        }
        true
    }

    /// Pay the non-mana costs to attack with `id` (CR 508.1h), the
    /// player choosing what pays each.
    fn pay_attack_costs(&mut self, id: ObjId) {
        let pool = std::sync::Arc::clone(&self.pool);
        for a in self.attack_costs_of(id) {
            let AbilityDef::AttackCost(act) = pool.ability(a) else {
                continue;
            };
            let mut ctx = self.attack_cost_ctx(id, a);
            for e in act {
                self.apply_effect(&mut ctx, e);
            }
        }
    }

    /// The optional costs to attack with each of `attackers` (CR 508.1g:
    /// exert, enlist): its controller chooses for each as the attackers
    /// are declared, once all of them are tapped.
    #[cold]
    #[inline(never)]
    fn offer_attack_options(&mut self, attackers: &[(ObjId, Target)]) {
        let pool = std::sync::Arc::clone(&self.pool);
        for (id, _) in attackers {
            let options: SmallVec<[crate::card::AbilityId; 1]> =
                self.characteristics(*id).map_or_else(SmallVec::new, |c| {
                    c.abilities
                        .iter()
                        .copied()
                        .filter(|a| matches!(pool.ability(*a), AbilityDef::AttackOption(_)))
                        .collect()
                });
            for a in options {
                let AbilityDef::AttackOption(act) = pool.ability(a) else {
                    continue;
                };
                // One may have cost the attacker itself.
                if !self.objects.contains_key(*id) {
                    break;
                }
                let mut ctx = self.attack_cost_ctx(*id, a);
                for e in act {
                    self.apply_effect(&mut ctx, e);
                }
            }
        }
    }

    /// The least attack tax `id` attacking one of `targets` asks for.
    pub(super) fn least_attack_tax(&self, id: ObjId, targets: &[Target]) -> u32 {
        targets
            .iter()
            .map(|t| self.attack_tax(&[(id, *t)]))
            .min()
            .unwrap_or(0)
    }

    /// Whether attacking with `id` costs nothing, attacking `aim` if a
    /// requirement names it: CR 508.1d requires no creature to attack that
    /// can't unless a cost is paid, payable or not.
    pub(super) fn attacks_free(&self, id: ObjId, aim: Option<Target>) -> bool {
        if self.attack_cost_cards > 0 && !self.attack_costs_of(id).is_empty() {
            return false;
        }
        if self.attack_rule_sources == 0 {
            return true;
        }
        if let Some(aim) = aim {
            return self.attack_tax(&[(id, aim)]) == 0 && self.attack_dues(&[(id, aim)]) == (0, 0);
        }
        let d = self.opponent(self.active_player);
        let mut targets: SmallVec<[Target; 4]> = SmallVec::new();
        targets.push(Target::Player(d));
        targets.extend(self.planeswalkers_of(d).map(Target::Object));
        targets.extend(self.attackable_battles(d).map(Target::Object));
        targets.retain(|t| !self.attack_banned(id, *t));
        !targets.is_empty()
            && self.least_attack_tax(id, &targets) == 0
            && self.least_attack_dues(&[id], &targets) == (0, 0)
    }

    /// Of `options` (`Choice::AttackTarget`s for `attacker`), those whose
    /// taxes, with the attackers in `chosen` and each of `rest` attacking
    /// what costs least, the active player can still pay (CR 508.1d,
    /// 508.1h: a declaration whose costs can't be paid isn't legal); all
    /// of them if none is.
    pub(super) fn affordable_attack_targets(
        &self,
        attacker: ObjId,
        chosen: &[(ObjId, Target)],
        rest: &[ObjId],
        options: &mut Vec<crate::decision::Choice>,
    ) {
        use crate::decision::Choice;
        let targets: SmallVec<[Target; 4]> = options
            .iter()
            .filter_map(|c| match c {
                Choice::AttackTarget(t) => Some(*t),
                _ => None,
            })
            .collect();
        let later: u32 = rest
            .iter()
            .map(|id| self.least_attack_tax(*id, &targets))
            .fold(0, u32::saturating_add);
        let later_dues = self.least_attack_dues(rest, &targets);
        let mut set: Vec<(ObjId, Target)> = chosen.to_vec();
        set.push((attacker, Target::Player(self.active_player)));
        let mut ok = |t: Target| {
            if let Some(last) = set.last_mut() {
                *last = (attacker, t);
            }
            let tax = self.attack_tax(&set).saturating_add(later);
            let dues = self.attack_dues(&set);
            self.attack_dues_payable(tax, (dues.0 + later_dues.0, dues.1 + later_dues.1))
        };
        let keep: SmallVec<[bool; 4]> = targets.iter().map(|t| ok(*t)).collect();
        if keep.iter().any(|k| *k) && !keep.iter().all(|k| *k) {
            let mut i = 0;
            options.retain(|c| match c {
                Choice::AttackTarget(_) => {
                    i += 1;
                    keep[i - 1]
                }
                _ => true,
            });
        }
    }

    /// Whether `p` can pay `generic` mana (a combat tax).
    pub(super) fn can_pay_generic(&self, p: PlayerId, generic: u32) -> bool {
        generic == 0
            || self.can_pay(
                p,
                &crate::mana::ManaRequirement {
                    generic,
                    ..Default::default()
                },
            )
    }

    /// Whether every creature of an attack (or block) declaration's set
    /// may take part with the others (`set_rules_allow`).
    pub(super) fn set_legal(&self, set: &[ObjId], block: bool) -> bool {
        (self.attack_rule_sources == 0 || set.iter().all(|id| self.set_rules_allow(*id, set, block)))
            // "No more than one creature can attack each combat." (Silent
            // Arbiter).
            && set.len() <= if block { self.combatant_limit(true) } else { self.attacker_cap() }
    }

    /// The largest part of a declaration's set whose creatures' conditions
    /// on the others hold: those that break one stay out, until none does.
    pub(super) fn legal_part(&self, set: &[ObjId], block: bool) -> Vec<ObjId> {
        let mut out = set.to_vec();
        out.truncate(if block {
            self.combatant_limit(true)
        } else {
            self.attacker_cap()
        });
        while let Some(i) = out
            .iter()
            .position(|id| !self.set_rules_allow(*id, &out, block))
        {
            out.remove(i);
        }
        out
    }

    /// CR 509.1a: untapped creatures of the defending player.
    pub(super) fn eligible_blockers(&self, p: PlayerId) -> impl Iterator<Item = ObjId> + '_ {
        // "Tapped creatures you control can block as though they were
        // untapped." (Masako the Humorless).
        let tapped_ok = self.player_static_sources > 0
            && self.has_player_static(p, crate::card::PlayerStaticKind::TappedCanBlock);
        self.creatures_of(p).filter(move |id| {
            (tapped_ok || !self.objects[*id].tapped)
                && self.characteristics(*id).is_some_and(|c| {
                    // CR 702.147a: decayed creatures can't block.
                    !c.has(Keyword::CantBlock)
                        && !c.has(Keyword::Decayed)
                        // "they can't also be battles".
                        && !c.is_battle()
                        && self.unless_rules_allow(*id, &c, true)
                })
        })
    }

    /// "Target creature can't block this creature this turn", and
    /// "Creatures without defender can't block this creature this turn"
    /// (judged now, CR 611.2c).
    fn banned_from_blocking(&self, blocker: ObjId, attacker: ObjId) -> bool {
        self.block_bans.contains(&(blocker, attacker))
            || self
                .block_group_bans
                .iter()
                .any(|(f, src, who, a)| *a == attacker && self.fits_now(f, *src, *who, blocker))
    }

    /// CR 702.28b: shadow blocks and is blocked only by shadow, unless the
    /// blocker `b` may block `a` as though it had shadow. One that blocks it
    /// as though it didn't have shadow can't if it has shadow itself
    /// (Aetherflame Wall's ruling).
    fn shadow_allows(&self, a: &Characteristics, b: &Characteristics) -> bool {
        match (a.has(Keyword::Shadow), b.has(Keyword::Shadow)) {
            (false, shadow) => !shadow,
            (true, false) => {
                self.has_block_rule(b, |r| matches!(r, BlockRule::BlocksShadow { .. }))
            }
            (true, true) => {
                !self.has_block_rule(b, |r| matches!(r, BlockRule::BlocksShadow { had: false }))
            }
        }
    }

    /// Evasion: flying (CR 702.9b).
    pub(super) fn can_block(&self, blocker: ObjId, attacker: ObjId) -> bool {
        let (Some(b), Some(a)) = (
            self.characteristics(blocker),
            self.characteristics(attacker),
        ) else {
            return false;
        };
        if a.has(Keyword::Unblockable) {
            return false;
        }
        // "Target creature can't block this creature this turn".
        if self.banned_from_blocking(blocker, attacker) {
            return false;
        }
        // "can't be blocked by creatures that player controls this turn".
        if !self.player_block_bans.is_empty()
            && self
                .player_block_bans
                .contains(&(attacker, self.objects[blocker].controller))
        {
            return false;
        }
        // "Creatures with flying can't ... block creatures you control."
        if self.block_banned(blocker, attacker) {
            return false;
        }
        // CR 702.16e: can't be blocked by creatures with the quality.
        if a.protected_from(
            &b,
            self.protection_opposes(&a, attacker, self.objects[blocker].controller),
            &self.pool,
            false,
            || self.mana_value(&self.objects[blocker]),
        ) || self.cast_this_turn_protected(&a, blocker)
        {
            return false;
        }
        // CR 509.1b: blocking restrictions of the attacker and the blocker.
        if !self.block_rules_allow(blocker, &b, attacker, &a) {
            return false;
        }
        // CR 701.54c: "Your Ring-bearer ... can't be blocked by creatures
        // with greater power."
        if b.power > a.power && self.is_ring_bearer(attacker) {
            return false;
        }
        if a.keywords.intersects(crate::card::KeywordSet::EVASION) || b.has(Keyword::Shadow) {
            let artifact = b.types.contains(crate::card::CardType::Artifact);
            if !self.shadow_allows(&a, &b) {
                return false;
            }
            // CR 702.36b
            if a.has(Keyword::Fear) && !(artifact || b.colors.contains(crate::mana::Color::Black)) {
                return false;
            }
            // CR 702.13b
            if a.has(Keyword::Intimidate) && !(artifact || b.colors.intersects(a.colors)) {
                return false;
            }
            // CR 702.31b
            if a.has(Keyword::Horsemanship) && !b.has(Keyword::Horsemanship) {
                return false;
            }
            // CR 702.118b
            if a.has(Keyword::Skulk) && b.power > a.power {
                return false;
            }
        }
        // CR 702.14b: landwalk makes the attacker unblockable while the
        // defending player controls a land of that basic type.
        if a.keywords.intersects(crate::card::KeywordSet::LANDWALK)
            && !self.has_block_rule(&b, |r| *r == BlockRule::BlocksLandwalk)
        {
            let defender = self.objects[blocker].controller;
            for c in crate::mana::Color::ALL {
                if a.has(Keyword::landwalk_for(c)) && self.controls_basic_type(defender, c) {
                    return false;
                }
            }
        }
        // CR 702.14a: "snow forestwalk", "nonbasic landwalk": a land the
        // filter matches.
        if a.has(Keyword::LandwalkFilter)
            && !self.has_block_rule(&b, |r| *r == BlockRule::BlocksLandwalk)
        {
            let defender = self.objects[blocker].controller;
            for id in &a.abilities {
                if let crate::card::AbilityDef::Landwalk(f) = self.pool.ability(*id)
                    && self.permanents_of(defender).any(|l| {
                        self.characteristics(l).is_some_and(|ch| {
                            ch.is_land() && f.matches(l, defender, &ch, None, None)
                        })
                    })
                {
                    return false;
                }
            }
        }
        // CR 702.9b: flying is blocked only by flying or reach.
        !a.has(Keyword::Flying)
            || b.has(Keyword::Flying)
            || b.has(Keyword::Reach)
            || self.has_block_rule(&b, |r| {
                matches!(r, BlockRule::BlocksAsReach(f)
                    if f.matches(
                        attacker,
                        self.objects[attacker].controller,
                        &a,
                        Some(blocker),
                        Some(self.objects[blocker].controller),
                    ) && self.status_ok(f, attacker))
            })
    }

    /// The attacker's and the blocker's `BlockRule`s (other than "more than
    /// one", which `blockers_ok` checks).
    fn block_rules_allow(
        &self,
        blocker: ObjId,
        b: &Characteristics,
        attacker: ObjId,
        a: &Characteristics,
    ) -> bool {
        let bc = self.objects[blocker].controller;
        let ac = self.objects[attacker].controller;
        for id in &a.abilities {
            if let AbilityDef::BlockRule(r) = self.pool.ability(*id) {
                let ok = match r {
                    // "Creatures with power less than the number of
                    // Islands you control can't block this creature"
                    // (Kraken of the Straits): a count in the filter is
                    // the attacker's controller's.
                    BlockRule::NotBy(f) => {
                        let f = self.source_filter(f, Some(attacker), None);
                        !(f.matches(blocker, bc, b, Some(attacker), Some(ac))
                            && self.status_ok(&f, blocker))
                    }
                    BlockRule::OnlyBy(f) => {
                        let f = self.source_filter(f, Some(attacker), None);
                        f.matches(blocker, bc, b, Some(attacker), Some(ac))
                            && self.status_ok(&f, blocker)
                    }
                    BlockRule::NotByLesserPower => b.power >= a.power,
                    BlockRule::NotByGreaterPower => b.power <= a.power,
                    _ => true,
                };
                if !ok {
                    return false;
                }
            }
        }
        for id in &b.abilities {
            if let AbilityDef::BlockRule(r) = self.pool.ability(*id) {
                let ok = match r {
                    BlockRule::BlocksOnly(f) => {
                        f.matches(attacker, ac, a, Some(blocker), Some(bc))
                            && self.status_ok(f, attacker)
                    }
                    BlockRule::CantBlock(f) => {
                        !(f.matches(attacker, ac, a, Some(blocker), Some(bc))
                            && self.status_ok(f, attacker))
                    }
                    _ => true,
                };
                if !ok {
                    return false;
                }
            }
        }
        true
    }

    /// Whether `c` has a `BlockRule` ability matching `f`.
    fn has_block_rule(&self, c: &Characteristics, f: impl Fn(&BlockRule) -> bool) -> bool {
        c.abilities.iter().any(|id| match self.pool.ability(*id) {
            AbilityDef::BlockRule(r) => f(r),
            _ => false,
        })
    }

    /// "can't be blocked by more than one creature".
    pub(super) fn at_most_one_blocker(&self, attacker: ObjId) -> bool {
        self.characteristics(attacker).is_some_and(|c| {
            c.abilities.iter().any(|id| {
                matches!(
                    self.pool.ability(*id),
                    AbilityDef::BlockRule(BlockRule::AtMostOne)
                )
            })
        })
    }

    /// How many attackers `blocker` may block (CR 509.1a): one, two with
    /// "can block an additional creature each combat", or any number.
    pub(super) fn block_capacity(&self, blocker: ObjId) -> usize {
        match self.characteristics(blocker) {
            Some(c) if c.has(Keyword::BlockAny) => usize::MAX,
            Some(c) => {
                let mut n = if c.has(Keyword::BlockAdditional) {
                    2
                } else {
                    1
                };
                for id in &c.abilities {
                    if let AbilityDef::BlockRule(BlockRule::BlocksAdditional(k)) =
                        self.pool.ability(*id)
                    {
                        n = n.max(1 + *k as usize);
                    }
                    if matches!(
                        self.pool.ability(*id),
                        AbilityDef::BlockRule(BlockRule::BlocksAdditionalPerEquipment)
                    ) {
                        n += self
                            .battlefield
                            .iter()
                            .filter(|a| {
                                self.objects[**a].attached_to == Some(blocker)
                                    && self.characteristics(**a).is_some_and(|e| {
                                        e.has_subtype(crate::card::Subtype::EQUIPMENT)
                                    })
                            })
                            .count();
                    }
                }
                n
            }
            None => 1,
        }
    }

    /// The blocking requirements (CR 509.1c) on this declaration: creatures
    /// that block if able, attackers that must be blocked if able, and
    /// attackers all creatures able to block must block.
    pub(super) fn block_requirements(
        &self,
        attackers: &[ObjId],
        blockers: &[ObjId],
    ) -> BlockRequirements {
        let mut reqs = BlockRequirements::default();
        // "Creatures your opponents control block this turn if able"
        // (Brutal Hordechief).
        let forced: SmallVec<[PlayerId; 2]> = self
            .combat_choosers
            .iter()
            .filter(|c| c.must_block)
            .map(|c| c.chooser)
            .collect();
        // Each effect that makes one is a requirement of its own.
        for b in blockers {
            let own = self
                .characteristics(*b)
                .map_or(0, |c| c.keywords.instances(Keyword::MustBlock));
            let by_others = forced
                .iter()
                .filter(|p| self.objects[*b].controller != **p)
                .count();
            reqs.must_block
                .extend(std::iter::repeat_n(*b, own + by_others));
        }
        for a in attackers {
            if let Some(c) = self.characteristics(*a) {
                let n = c.keywords.instances(Keyword::MustBeBlocked);
                reqs.must_be_blocked.extend(std::iter::repeat_n(*a, n));
                let n = c.keywords.instances(Keyword::Lure);
                reqs.lure.extend(std::iter::repeat_n(*a, n));
                // "must be blocked by an Eldrazi if able": met by a
                // matching blocker only.
                for id in &c.abilities {
                    if matches!(
                        self.pool.ability(*id),
                        AbilityDef::BlockRule(BlockRule::ExactlyOneBlocker)
                    ) {
                        reqs.exactly_one.push(*a);
                    }
                    if let AbilityDef::BlockRule(BlockRule::MustBeBlockedBy(f)) =
                        self.pool.ability(*id)
                    {
                        let f = self.source_filter(f, Some(*a), None);
                        let ac = self.objects[*a].controller;
                        let by: Vec<ObjId> = blockers
                            .iter()
                            .copied()
                            .filter(|b| {
                                self.characteristics(*b).is_some_and(|bc| {
                                    f.matches(
                                        *b,
                                        self.objects[*b].controller,
                                        &bc,
                                        Some(*a),
                                        Some(ac),
                                    )
                                }) && self.status_ok(&f, *b)
                            })
                            .collect();
                        reqs.must_be_blocked_by.push((*a, by));
                    }
                }
            }
        }
        // "Target creature blocks this creature this turn if able".
        for (b, a, _) in &self.block_demands {
            if blockers.contains(b) && attackers.contains(a) {
                reqs.pairs.push((*b, *a));
            }
        }
        reqs
    }

    /// CR 509.1c for blocks declared one at a time: leaves in `options`, and
    /// in `improving` (those that obey another requirement at once), only
    /// the blocks after which the declaration can still obey as many
    /// requirements as any that begins with `chosen`. Whether `chosen`
    /// itself obeys fewer.
    pub(super) fn keep_most_required(
        &self,
        reqs: &BlockRequirements,
        chosen: &[(ObjId, ObjId)],
        room: &BlockRoom<'_>,
        options: &mut Vec<Choice>,
        improving: &mut Vec<Choice>,
    ) -> bool {
        let now = reqs.obeyed(chosen);
        // Each requirement but "exactly one" is obeyed by a single block.
        let most = if improving.is_empty() && reqs.exactly_one.is_empty() {
            now
        } else {
            self.most_obeyed(reqs, chosen, room)
                .max(now + usize::from(!improving.is_empty()))
        };
        let legal = self.block_set_legal(chosen);
        // Creatures alike to the requirements (a crowd of tokens) are
        // judged once.
        let mut judged: Vec<((usize, Option<ObjId>), bool)> = Vec::new();
        let kinds = room.kinds(reqs, chosen);
        let mut keeps = |c: &Choice| {
            let Choice::AddBlock { blocker, attacker } = c else {
                return true;
            };
            let mut with = chosen.to_vec();
            with.push((*blocker, *attacker));
            let obeyed = reqs.obeyed(&with);
            if most <= now {
                return !legal || obeyed >= now;
            }
            if obeyed >= most {
                return true;
            }
            let Some(i) = room.blockers.iter().position(|b| b == blocker) else {
                return true;
            };
            let plain = !reqs.names(*attacker)
                && self.min_blockers(*attacker) == 1
                && !self.at_most_one_blocker(*attacker);
            let key = (kinds[i], (!plain).then_some(*attacker));
            // Costs and conditions tell even creatures alike apart.
            let known = judged.iter().find(|(k, _)| *k == key);
            if let Some((_, ok)) = known.filter(|_| self.attack_rule_sources == 0) {
                return *ok;
            }
            let ok = self.most_obeyed(reqs, &with, room) >= most;
            judged.push((key, ok));
            ok
        };
        let kept: Vec<Choice> = improving.iter().filter(|c| keeps(c)).cloned().collect();
        if !kept.is_empty() {
            *improving = kept;
        } else if improving.is_empty() {
            let kept: Vec<Choice> = options.iter().filter(|c| keeps(c)).cloned().collect();
            if most <= now {
                *options = kept;
            } else if kept.is_empty() {
                return false;
            } else {
                *options = kept;
                return true;
            }
        } else {
            // A block that only leads to one that obeys more (a second
            // blocker the first needs).
            let kept: Vec<Choice> = options.iter().filter(|c| keeps(c)).cloned().collect();
            if !kept.is_empty() {
                *improving = kept;
            }
        }
        most > now
    }

    /// The most requirements a declaration that begins with `begun` can
    /// obey, or 0 if none is found legal. Goes through the blockers one by
    /// one, keeping for each state of the attackers that matter the way to
    /// it that obeys the most; past `MOST_STATES` states only the best are
    /// kept, so that the answer may then be too low, never too high.
    #[allow(clippy::too_many_lines)] // what matters, then one pass over the blockers
    fn most_obeyed(
        &self,
        reqs: &BlockRequirements,
        begun: &[(ObjId, ObjId)],
        room: &BlockRoom<'_>,
    ) -> usize {
        const MOST_STATES: usize = 256;
        let tax = self.block_tax(begun);
        let idle = |b: ObjId| reqs.must_block.contains(&b) && !begun.iter().any(|(x, _)| *x == b);
        // The attackers whose number of blockers matters.
        let mut tracked: Vec<ObjId> = Vec::new();
        let mut plain: Vec<ObjId> = Vec::new();
        let any_idle = room.blockers.iter().any(|b| idle(*b));
        for a in room.attackers {
            let simple = self.min_blockers(*a) == 1 && !self.at_most_one_blocker(*a);
            if reqs.names(*a) || (!simple && (any_idle || begun.iter().any(|(_, x)| x == a))) {
                tracked.push(*a);
            } else if simple {
                plain.push(*a);
            }
        }
        let needs: Vec<(usize, bool)> = tracked
            .iter()
            .map(|a| (self.min_blockers(*a), self.at_most_one_blocker(*a)))
            .collect();
        let limit = self.combatant_limit(true);
        let mut blocking: Vec<ObjId> = begun.iter().map(|(b, _)| *b).collect();
        blocking.sort_unstable();
        blocking.dedup();
        // The blocks made, each with the one before it.
        let mut made: Vec<(usize, (ObjId, ObjId))> = Vec::new();
        let start = BlockState {
            counts: tracked
                .iter()
                .zip(&needs)
                .map(|(a, (min, _))| {
                    let n = begun.iter().filter(|(_, x)| x == a).count();
                    u16::try_from(n.min(*min.max(&2))).unwrap_or(u16::MAX)
                })
                .collect(),
            by_met: reqs
                .must_be_blocked_by
                .iter()
                .map(|(m, by)| begun.iter().any(|(b, a)| a == m && by.contains(b)))
                .collect(),
            blocking: if limit == usize::MAX {
                0
            } else {
                blocking.len()
            },
            used: 0,
        };
        let mut states: Vec<(BlockState, usize, usize)> =
            vec![(start, reqs.obeyed(begun), usize::MAX)];
        for (i, b) in room.blockers.iter().enumerate() {
            let begun_now = begun.iter().filter(|p| p.0 == *b).count();
            let left = self.block_capacity(*b).saturating_sub(begun_now);
            if left == 0 {
                continue;
            }
            let idle = idle(*b);
            let must = reqs.must_block.iter().filter(|m| *m == b).count();
            let may = &room.can_block[i];
            // One that only has to block something can take any attacker no
            // requirement or restriction is about.
            let any = plain.iter().find(|a| idle && may.contains(a));
            for a in tracked.iter().chain(any) {
                let pair = (*b, *a);
                if !may.contains(a) || begun.contains(&pair) {
                    continue;
                }
                if self.attack_rule_sources > 0 {
                    let mut with = begun.to_vec();
                    with.push(pair);
                    if self.block_tax(&with) > tax {
                        continue;
                    }
                }
                let at = tracked.iter().position(|x| x == a);
                let gain = reqs.lure.iter().filter(|x| *x == a).count()
                    + reqs.pairs.iter().filter(|x| **x == pair).count();
                let cover = reqs.must_be_blocked.iter().filter(|x| *x == a).count();
                let exactly = reqs.exactly_one.iter().filter(|x| *x == a).count();
                let before = states.len();
                for s in 0..before {
                    let (state, obeyed, last) = &states[s];
                    let first = state.used == 0 && begun_now == 0;
                    if usize::from(state.used) >= left || (first && state.blocking >= limit) {
                        continue;
                    }
                    let mut next = state.clone();
                    let mut n = obeyed + gain;
                    if state.used == 0 && idle {
                        n += must;
                    }
                    if first && limit != usize::MAX {
                        next.blocking += 1;
                    }
                    // Beyond "it blocks" the number only matters near the
                    // most it can block.
                    if state.used == 0 || left < may.len() {
                        next.used = next.used.saturating_add(1);
                    }
                    if let Some(at) = at {
                        let (min, one) = needs[at];
                        let had = usize::from(state.counts[at]);
                        if one && had > 0 {
                            continue;
                        }
                        if had == 0 {
                            n += cover + exactly;
                        } else if had == 1 {
                            n = n.saturating_sub(exactly);
                        }
                        if had < min.max(2) {
                            next.counts[at] += 1;
                        }
                        for (k, (m, by)) in reqs.must_be_blocked_by.iter().enumerate() {
                            if m == a && by.contains(b) && !next.by_met[k] {
                                next.by_met[k] = true;
                                n += 1;
                            }
                        }
                    }
                    made.push((*last, pair));
                    states.push((next, n, made.len() - 1));
                }
                keep_best(&mut states, MOST_STATES);
            }
            for s in &mut states {
                s.0.used = 0;
            }
            keep_best(&mut states, MOST_STATES);
        }
        // The best that is a legal declaration, or can be made one.
        states.sort_by_key(|(_, n, _)| std::cmp::Reverse(*n));
        states
            .iter()
            .filter(|(s, ..)| {
                let mut counts = s.counts.iter().zip(&needs);
                counts.all(|(n, (min, _))| *n == 0 || usize::from(*n) >= *min)
            })
            .take(32)
            .find(|(_, _, last)| {
                let mut blocks = begun.to_vec();
                let mut at = *last;
                while let Some((before, pair)) = made.get(at) {
                    blocks.push(*pair);
                    at = *before;
                }
                self.block_set_completable(&blocks, room.blockers, room.can_block)
            })
            .map_or(0, |(_, n, _)| *n)
    }

    /// A lone blocker that can't block alone (CR 506.5): the declaration
    /// breaks a restriction.
    pub(super) fn blocks_alone_illegally(&self, blocks: &[(ObjId, ObjId)]) -> bool {
        blocks.first().is_some_and(|(first, _)| {
            blocks.iter().all(|(b, _)| b == first)
                && self
                    .characteristics(*first)
                    .is_some_and(|c| c.has(Keyword::CantBlockAlone))
        })
    }

    /// A lone attacker that can't attack alone (CR 506.5): the declaration
    /// breaks a restriction, so it isn't offered.
    pub(super) fn attacks_alone_illegally(&self, set: &[ObjId]) -> bool {
        matches!(set, [only] if self
            .characteristics(*only)
            .is_some_and(|c| c.has(Keyword::CantAttackAlone)))
            // "This creature can only attack alone." (Master of Cruelties).
            || (set.len() > 1 && set.iter().any(|id| self.attacks_only_alone(*id)))
    }

    /// "Each opponent must attack you or a planeswalker you control with
    /// at least one creature each combat if able." (Trove of Temptation,
    /// CR 508.1d): the defending player has such a permanent.
    pub(super) fn at_least_one_attacker(&self) -> bool {
        use crate::card::AttackRequirement as R;
        let defender = self.opponent(self.active_player);
        // "... with at least one creature" (Seeker of Slaanesh).
        self.attack_rule_sources > 0
            && (self.attack_requirement_on(R::AtLeastOneYou, defender)
                || self.attack_requirement_on(R::AtLeastOne, defender))
    }

    /// "This creature can only attack alone." (CR 506.5).
    pub(super) fn attacks_only_alone(&self, id: ObjId) -> bool {
        self.characteristics(id)
            .is_some_and(|c| c.has(Keyword::AttacksOnlyAlone))
    }

    /// Whether `p` controls a land with the basic land type of `c`.
    fn controls_basic_type(&self, p: PlayerId, c: crate::mana::Color) -> bool {
        self.permanents_of(p).any(|id| {
            self.characteristics(id).is_some_and(|ch| {
                ch.is_land() && ch.subtypes.iter().any(|s| s.basic_color() == Some(c))
            })
        })
    }

    /// The fewest creatures that may block `attacker`, if any do: two
    /// with menace (CR 702.110b), N with "can't be blocked except by N or
    /// more creatures" (CR 509.1b), else one.
    pub(super) fn min_blockers(&self, attacker: ObjId) -> usize {
        let Some(c) = self.characteristics(attacker) else {
            return 1;
        };
        let mut n = if c.has(Keyword::Menace) { 2 } else { 1 };
        for id in &c.abilities {
            match self.pool.ability(*id) {
                AbilityDef::BlockRule(BlockRule::MinBlockers(k)) => n = n.max(*k as usize),
                // "can't be blocked unless all creatures defending player
                // controls block it": one of them tapped, it can't be.
                AbilityDef::BlockRule(BlockRule::UnlessAllBlock) => {
                    let d = self.opponent(self.objects[attacker].controller);
                    n = n.max(self.creatures_of(d).count());
                }
                _ => {}
            }
        }
        n
    }

    /// The most creatures a declaration of attackers may have (CR 508.1c):
    /// "No more than two creatures can attack each combat", and "... can
    /// attack you" when there is nothing but the player to attack.
    pub(super) fn attacker_cap(&self) -> usize {
        if self.player_static_sources == 0 {
            return usize::MAX;
        }
        let all = self.combatant_limit(false);
        let d = self.opponent(self.active_player);
        let you = self.attack_player_limit(d);
        if you == usize::MAX
            || self.planeswalkers_of(d).next().is_some()
            || self.attackable_battles(d).next().is_some()
        {
            all
        } else {
            all.min(you)
        }
    }

    /// More creatures block than "no more than one creature can block each
    /// combat" allows (CR 509.1b).
    fn too_many_blocking(&self, blocks: &[(ObjId, ObjId)]) -> bool {
        if blocks.len() < 2 || self.player_static_sources == 0 {
            return false;
        }
        let limit = self.combatant_limit(true);
        if limit == usize::MAX {
            return false;
        }
        let mut blockers: SmallVec<[ObjId; 8]> = blocks.iter().map(|(b, _)| *b).collect();
        blockers.sort_unstable();
        blockers.dedup();
        blockers.len() > limit
    }

    /// The creatures of `eligible` that attack if able because one of
    /// `set` attacks (CR 508.1d; "If this creature attacks, all creatures
    /// you control attack if able", Viashino Bey) and that `set` leaves
    /// out: none if they can't join it, or must pay to attack.
    pub(super) fn linked_attackers(&self, set: &[ObjId], eligible: &[ObjId]) -> Vec<ObjId> {
        let mut also = self.called_along(set, eligible);
        also.retain(|id| !set.contains(id) && self.attacks_free(*id, None));
        // A creature a restriction keeps out isn't able to attack with the
        // others.
        also.retain(|id| {
            let mut with = set.to_vec();
            with.push(*id);
            self.set_legal(&with, false) && !self.attacks_alone_illegally(&with)
        });
        also
    }

    /// Whether a creature that should attack along with `set` (CR 508.1d)
    /// is kept out only by one nothing requires to attack: with "no more
    /// than two creatures can attack each combat", Ekundu Cyclops has one of
    /// the two places. A declaration with the one in the other's place obeys
    /// a requirement more, so `set` isn't legal.
    pub(super) fn linked_attacker_displaced(&self, set: &[ObjId], eligible: &[ObjId]) -> bool {
        let also = self.called_along(set, eligible);
        if also.iter().all(|id| set.contains(id)) {
            return false;
        }
        let required = |id: ObjId| {
            also.contains(&id)
                || self.attack_demand(id).is_some()
                || self
                    .characteristics(id)
                    .is_some_and(|c| c.has(Keyword::MustAttack))
        };
        also.iter()
            .filter(|id| !set.contains(id) && self.attacks_free(**id, None))
            .any(|out| {
                (0..set.len()).filter(|i| !required(set[*i])).any(|i| {
                    let mut with = set.to_vec();
                    with[i] = *out;
                    let still = self.called_along(&with, eligible);
                    // The same requirements still bind, and are obeyed.
                    also.iter()
                        .filter(|id| *id == out || set.contains(id))
                        .all(|id| still.contains(id))
                        && self.set_legal(&with, false)
                        && !self.attacks_alone_illegally(&with)
                })
            })
    }

    /// The creatures of `eligible` a "... also attacks if able" or "all
    /// creatures you control attack if able" asks to attack because `set`
    /// does, those already in `set` too.
    fn called_along(&self, set: &[ObjId], eligible: &[ObjId]) -> Vec<ObjId> {
        use crate::card::AttackRequirement as R;
        if self.attack_rule_sources == 0 || set.is_empty() {
            return Vec::new();
        }
        let mut also: Vec<ObjId> = Vec::new();
        for src in self.battlefield.iter().copied() {
            let Some(c) = self.characteristics(src) else {
                continue;
            };
            let mine = self.objects[src].controller == self.active_player;
            for a in &c.abilities {
                let AbilityDef::AttackRequirement(r) = self.pool.ability(*a) else {
                    continue;
                };
                match r {
                    R::OpponentsAllAttack if !mine => also.extend(eligible),
                    R::YoursAttackWithThis if set.contains(&src) => also.extend(eligible),
                    R::ThisAlsoAttacks if mine && eligible.contains(&src) => also.push(src),
                    _ => {}
                }
            }
        }
        also.sort_unstable();
        also.dedup();
        also
    }

    /// Menace (CR 702.110b): an attacker is blocked by zero or at least two.
    pub(super) fn block_set_legal(&self, blocks: &[(ObjId, ObjId)]) -> bool {
        // CR 506.5: "can't block alone".
        if self.blocks_alone_illegally(blocks) {
            return false;
        }
        // "No more than one creature can block each combat." (Silent
        // Arbiter).
        if self.too_many_blocking(blocks) {
            return false;
        }
        if self.attack_rule_sources > 0 {
            let mut blockers: SmallVec<[ObjId; 4]> = SmallVec::new();
            for (b, _) in blocks {
                if !blockers.contains(b) {
                    blockers.push(*b);
                }
            }
            if !self.set_legal(&blockers, true) {
                return false;
            }
            let tax = self.block_tax(blocks);
            if tax > 0 && !self.can_pay_generic(self.opponent(self.active_player), tax) {
                return false;
            }
        }
        let Some(combat) = &self.combat else {
            return true;
        };
        combat.attackers.iter().all(|a| {
            let n = blocks.iter().filter(|(_, x)| *x == a.id).count();
            (n == 0 || n >= self.min_blockers(a.id)) && (n <= 1 || !self.at_most_one_blocker(a.id))
        })
    }

    /// An attacker that can't be blocked by more than one creature has
    /// more (no later block can fix it).
    fn too_many_blockers(&self, blocks: &[(ObjId, ObjId)]) -> bool {
        // Sorted, an attacker blocked twice is a run of equal ids: one
        // pass, and one ask per such attacker. (Counting each block's
        // attacker among all the blocks was quadratic, and the incremental
        // declaration asks this for every possible next block: hundreds
        // of tokens blocking took seconds.)
        let mut attackers: SmallVec<[ObjId; 8]> = blocks.iter().map(|(_, a)| *a).collect();
        attackers.sort_unstable();
        attackers.windows(2).enumerate().any(|(i, w)| {
            w[0] == w[1] && (i == 0 || attackers[i - 1] != w[0]) && self.at_most_one_blocker(w[0])
        })
    }

    /// Whether a partial incremental block declaration can still be
    /// completed legally with the remaining free blockers.
    pub(super) fn block_set_completable(
        &self,
        blocks: &[(ObjId, ObjId)],
        all_blockers: &[ObjId],
        can_block: &[Vec<ObjId>],
    ) -> bool {
        if self.too_many_blockers(blocks) {
            return false;
        }
        if self.too_many_blocking(blocks) {
            return false;
        }
        // A combat tax only grows as blocks are added.
        if self.attack_rule_sources > 0 {
            let tax = self.block_tax(blocks);
            if tax > 0 && !self.can_pay_generic(self.opponent(self.active_player), tax) {
                return false;
            }
        }
        if self.block_set_legal(blocks) {
            return true;
        }
        let free: Vec<usize> = (0..all_blockers.len())
            .filter(|i| !blocks.iter().any(|(b, _)| *b == all_blockers[*i]))
            .collect();
        let attackers: Vec<ObjId> = self
            .combat
            .as_ref()
            .map(|c| c.attackers.iter().map(|a| a.id).collect())
            .unwrap_or_default();
        // Each menace attacker with too few blockers needs others able to
        // block it, those blocking already that can block one more (CR
        // 509.1b) before the free ones, which count against a limit.
        let missing: SmallVec<[(ObjId, usize); 4]> = attackers
            .into_iter()
            .filter_map(|a| {
                let n = blocks.iter().filter(|(_, x)| *x == a).count();
                (n > 0).then(|| (a, self.min_blockers(a).saturating_sub(n)))
            })
            .filter(|(_, n)| *n > 0)
            .collect();
        let mut used: Vec<usize> = Vec::new();
        if !missing.is_empty() {
            let mut order: Vec<usize> = (0..all_blockers.len()).collect();
            order.sort_by_key(|i| free.contains(i));
            let rows: Vec<BlockerRow> = order
                .iter()
                .map(|i| {
                    let b = all_blockers[*i];
                    let blocked = blocks.iter().filter(|(x, _)| *x == b);
                    BlockerRow {
                        left: self.block_capacity(b).saturating_sub(blocked.count()),
                        may: missing
                            .iter()
                            .map(|(a, _)| can_block[*i].contains(a) && !blocks.contains(&(b, *a)))
                            .collect(),
                        joins: SmallVec::new(),
                    }
                })
                .collect();
            let Some(rows) = join_blocks(rows, &missing) else {
                return false;
            };
            let joining = order.iter().zip(&rows).filter(|(_, r)| !r.joins.is_empty());
            used.extend(joining.map(|(i, _)| *i).filter(|i| free.contains(i)));
            if used.is_empty() {
                return true;
            }
        }
        // CR 506.5: a blocker that can't block alone needs another to join
        // it, with as many more as that one's attacker asks for.
        let limit = self.combatant_limit(true);
        let blocking = all_blockers.len() - free.len();
        // CR 509.1b: "no more than two creatures can block each combat"
        // leaves no room for the blockers a menace attacker still needs.
        if !used.is_empty() && blocking + used.len() > limit {
            return false;
        }
        if used.is_empty() && self.blocks_alone_illegally(blocks) {
            return limit > blocking
                && self.combat.iter().flat_map(|c| &c.attackers).any(|a| {
                    let n = blocks.iter().filter(|(_, x)| *x == a.id).count();
                    let total = self.min_blockers(a.id).max(n + 1);
                    let able = free.iter().filter(|i| can_block[**i].contains(&a.id));
                    able.count() >= total - n
                        && blocking + (total - n) <= limit
                        && (total == 1 || !self.at_most_one_blocker(a.id))
                });
        }
        true
    }

    /// Attackers declared. If the defender controls a planeswalker, each
    /// attacker chooses what it attacks (CR 508.1a); otherwise they all
    /// attack the defending player.
    pub(super) fn finish_attackers(&mut self, mut set: Vec<ObjId>) {
        // CR 506.5: a creature that can't attack alone attacks only with
        // another; declared alone, it stays home.
        if let [only] = set.as_slice()
            && self
                .characteristics(*only)
                .is_some_and(|c| c.has(Keyword::CantAttackAlone))
        {
            set.clear();
        }
        // "This creature can only attack alone.": declared with others,
        // it stays home.
        if set.len() > 1 && set.iter().any(|id| self.attacks_only_alone(*id)) {
            set.retain(|id| !self.attacks_only_alone(*id));
        }
        // "Can't attack unless at least two other creatures attack": a
        // creature whose condition fails stays home.
        if !self.set_legal(&set, false) {
            set = self.legal_part(&set, false);
        }
        let defender = self.opponent(self.active_player);
        if !set.is_empty()
            && (self.planeswalkers_of(defender).next().is_some()
                || self.attackable_battles(defender).next().is_some())
        {
            self.flow = crate::state::Flow::AttackTargets {
                chosen: Vec::new(),
                remaining: set,
            };
            return;
        }
        let chosen = set
            .into_iter()
            .map(|id| (id, Target::Player(defender)))
            .collect();
        self.finish_attackers_with(chosen);
    }

    /// Battles the active player may attack (CR 310.9b): those `defender`
    /// protects, whoever controls them (a Siege its attacker controls).
    pub(super) fn attackable_battles(
        &self,
        defender: PlayerId,
    ) -> impl Iterator<Item = ObjId> + '_ {
        self.battlefield.iter().copied().filter(move |id| {
            self.characteristics(*id).is_some_and(|c| c.is_battle())
                && self.protector(*id) == Some(defender)
        })
    }

    /// Planeswalkers `p` controls that may be attacked (CR 508.1b: not
    /// one that "can't be attacked", The Aetherspark).
    pub(super) fn planeswalkers_of(&self, p: PlayerId) -> impl Iterator<Item = ObjId> + '_ {
        self.permanents_of(p).filter(move |id| {
            self.characteristics(*id)
                .is_some_and(|c| c.is_planeswalker() && !c.has(Keyword::CantBeAttacked))
        })
    }

    /// The planeswalker `a` attacks and its controller, for trample over
    /// planeswalkers (CR 702.19c).
    fn over_planeswalker(&self, a: &Attacker) -> Option<(ObjId, PlayerId)> {
        let Target::Object(pw) = a.attacking else {
            return None;
        };
        let o = self.objects.get(pw)?;
        (o.zone == Zone::Battlefield
            && self
                .characteristics(pw)
                .is_some_and(|c| c.is_planeswalker()))
        .then_some((pw, o.controller))
    }

    /// Whether an attacker of `t` attacks a planeswalker.
    pub(super) fn is_planeswalker_target(&self, t: Target) -> bool {
        matches!(t, Target::Object(id)
            if self.characteristics(id).is_some_and(|c| c.is_planeswalker()))
    }

    /// Whether an attacker has trample, or its variant over planeswalkers,
    /// which does all that trample does (CR 702.19c).
    fn tramples(c: &Characteristics) -> bool {
        c.has(Keyword::Trample) || c.has(Keyword::TrampleOverPlaneswalkers)
    }

    /// Where an attacker's combat damage goes: the player, or the
    /// planeswalker if it is still on the battlefield (CR 506.4c: an
    /// attacker whose planeswalker left deals no combat damage).
    fn attack_target_live(&self, a: &Attacker) -> Option<Target> {
        match a.attacking {
            Target::Player(_) => Some(a.attacking),
            Target::Object(id) => {
                let there = self.objects.get(id);
                if there.is_some_and(|o| o.zone == Zone::Battlefield) {
                    return Some(a.attacking);
                }
                // CR 702.19e: with trample over planeswalkers, the
                // defending player once the planeswalker is out of combat.
                let over = a.at_planeswalker
                    && self
                        .characteristics(a.id)
                        .is_some_and(|c| c.has(Keyword::TrampleOverPlaneswalkers));
                over.then(|| Target::Player(self.opponent(self.objects[a.id].controller)))
            }
        }
    }

    #[allow(clippy::too_many_lines)]
    pub(super) fn finish_attackers_with(&mut self, mut set: Vec<(ObjId, Target)>) {
        // CR 508.1d, 508.1h: a declaration whose taxes can't be paid isn't
        // legal; the last-declared attackers stay home until they can.
        // CR 508.1d: an attacker whose non-mana cost can't be paid stays
        // home.
        if self.attack_cost_cards > 0 {
            set.retain(|(id, _)| self.attack_costs_payable(*id));
        }
        let mut tax = self.attack_tax(&set);
        let mut dues = self.attack_dues(&set);
        while (tax > 0 || dues != (0, 0)) && !self.attack_dues_payable(tax, dues) {
            set.pop();
            tax = self.attack_tax(&set);
            dues = self.attack_dues(&set);
        }
        // CR 508.1d: no one has to pay for an attack another player chose
        // for them (Master Warcraft).
        let p = self.active_player;
        if self.combat_decider(p, true) != p {
            let costs = |s: &Self, set: &[(ObjId, Target)]| {
                s.attack_tax(set) > 0
                    || s.attack_dues(set) != (0, 0)
                    || s.attack_cost_cards > 0
                        && set.iter().any(|(id, _)| !s.attack_costs_of(*id).is_empty())
            };
            let ids: Vec<ObjId> = set.iter().map(|(id, _)| *id).collect();
            if costs(self, &set) {
                if self.combat.as_ref().is_some_and(|c| c.attack_refused(&ids)) {
                    while costs(self, &set) {
                        set.pop();
                    }
                    tax = 0;
                    dues = (0, 0);
                } else if !self.pays_for_proposal(p, ids[0]) {
                    if let Some(c) = self.combat.as_mut() {
                        c.refused_attacks.push(ids);
                    }
                    self.flow = crate::state::Flow::DeclareAttackers {
                        chosen: Vec::new(),
                        incremental: false,
                    };
                    return;
                }
            }
        }
        if !set.is_empty() {
            // "each creature you attacked with this turn": a creature that
            // attacks in a second combat counts once (Windbrisk Heights's
            // ruling).
            let n = set
                .iter()
                .filter(|(id, _)| !self.attackers_this_turn.contains(id))
                .count();
            if n > 0 {
                let n = u32::try_from(n).unwrap_or(u32::MAX);
                self.log_event(crate::card::TurnEvent::Attacked, self.active_player, n);
            }
        }
        let mut attackers = Vec::new();
        let costs: SmallVec<[ObjId; 2]> = if self.attack_cost_cards > 0 {
            set.iter()
                .map(|(id, _)| *id)
                .filter(|id| !self.attack_costs_of(*id).is_empty())
                .collect()
        } else {
            SmallVec::new()
        };
        // Pack tactics: the attackers' total power as they are declared.
        let power: i32 = set
            .iter()
            .filter_map(|(id, _)| self.characteristics(*id).map(|c| i32::from(c.power)))
            .sum();
        if let Some(c) = self.combat.as_mut() {
            c.attacked_power = power;
        }
        self.combat_attacks_from = self.player_attackers_this_turn.len();
        for (id, target) in set {
            // CR 508.1f: attacking taps the creature unless it has vigilance.
            if !self
                .characteristics(id)
                .is_some_and(|c| c.has(Keyword::Vigilance))
            {
                self.declaring_attackers = true;
                self.tap(id);
                self.declaring_attackers = false;
            }
            self.attackers_this_turn.push(id);
            self.note_fought(id);
            // "Each opponent who attacked you or a planeswalker you
            // control this turn" (Sandswirl Wanderglyph).
            let attacked = match target {
                Target::Player(q) => Some(q),
                Target::Object(pw) => self
                    .objects
                    .get(pw)
                    .filter(|_| {
                        self.characteristics(pw)
                            .is_some_and(|c| c.is_planeswalker())
                    })
                    .map(|o| o.controller),
            };
            if let Target::Player(q) = target {
                self.player_attackers_this_turn.push((id, q));
            }
            if let Some(q) = attacked {
                let pair = (self.objects[id].controller, q);
                if !self.attacked_this_turn.contains(&pair) {
                    self.attacked_this_turn.push(pair);
                }
            }
            if let Target::Object(b) = target
                && self.characteristics(b).is_some_and(|c| c.is_battle())
            {
                self.battle_attackers_this_turn.push(id);
                // "as long as it attacked a battle this turn" (War Historian).
                self.cbump();
            }
            attackers.push(Attacker {
                id,
                at_planeswalker: self.is_planeswalker_target(target),
                attacking: target,
                blockers: SmallVec::new(),
                blocked: false,
            });
        }
        let costs_paid = tax > 0 || dues != (0, 0) || !costs.is_empty();
        // CR 508.1g-h: the taxes are paid once the attackers are tapped.
        self.pay_attack_dues(self.active_player, tax, dues);
        // CR 508.1h: and the other costs ("sacrifice two Islands").
        for id in costs {
            self.pay_attack_costs(id);
        }
        // "As long as you attacked with three or more Merfolk this turn",
        // "for each creature that attacked this turn" in a static.
        self.history_bump();
        // The attackers are declared together: triggers see all of them
        // ("attacks alone", CR 506.5).
        // CR 508.1k: only those still controlled by the active player become
        // attacking creatures (Dryad Arbor may be sacrificed as a cost).
        if costs_paid {
            attackers.retain(|a: &Attacker| {
                self.objects
                    .get(a.id)
                    .is_some_and(|o| o.zone == Zone::Battlefield && o.controller == p)
            });
        }
        let events: SmallVec<[(ObjId, Target); 4]> =
            attackers.iter().map(|a| (a.id, a.attacking)).collect();
        if let Some(c) = self.combat.as_mut() {
            c.attackers = attackers;
        }
        // Attacking status feeds filters ("attacking creatures get +1/+0"),
        // and the "attacks" triggers read characteristics.
        self.combat_bump();
        // Asked with the attackers in combat: enlist taps one that isn't
        // (CR 702.154a).
        if self.attack_option_cards > 0 {
            self.offer_attack_options(&events);
        }
        // CR 702.22c: bands are formed as attackers are declared.
        if self.banding_sources > 0 && events.len() >= 2 && self.band_leader(&[]).is_some() {
            self.flow = crate::state::Flow::FormBands {
                band: Vec::new(),
                led: Vec::new(),
            };
            return;
        }
        self.announce_attackers();
    }

    /// The attackers are declared (CR 508.1): their "attacks" triggers,
    /// then priority.
    pub(super) fn announce_attackers(&mut self) {
        // What is attacked, and as what (`CombatState::attacked`).
        self.drop_noncreatures_from_combat();
        let events: SmallVec<[(ObjId, Target); 4]> = self
            .combat
            .as_ref()
            .map(|c| c.attackers.iter().map(|a| (a.id, a.attacking)).collect())
            .unwrap_or_default();
        for (attacker, target) in events {
            self.emit(Event::Attack { attacker, target });
        }
        // Attacking status feeds filters ("attacking creatures get +1/+0").
        self.combat_bump();
        self.give_priority(self.active_player);
    }

    /// CR 702.22c: the next attacker with banding to lead a band, one
    /// not in a band yet nor `led` one before.
    pub(super) fn band_leader(&self, led: &[ObjId]) -> Option<ObjId> {
        let c = self.combat.as_ref()?;
        c.attackers.iter().map(|a| a.id).find(|id| {
            !led.contains(id)
                && c.band_of(*id).is_empty()
                && self
                    .characteristics(*id)
                    .is_some_and(|ch| ch.has(Keyword::Banding))
        })
    }

    /// CR 702.22c-d: the attackers that may join `band` (its leader first):
    /// not in a band, attacking what the leader attacks, and at most one
    /// without banding in the band.
    pub(super) fn band_candidates(&self, band: &[ObjId]) -> Vec<ObjId> {
        let Some(c) = self.combat.as_ref() else {
            return Vec::new();
        };
        let Some(leader) = band.first().and_then(|l| c.attacker(*l)) else {
            return Vec::new();
        };
        let banding = |id: ObjId| {
            self.characteristics(id)
                .is_some_and(|ch| ch.has(Keyword::Banding))
        };
        let one_without = band.iter().any(|id| !banding(*id));
        c.attackers
            .iter()
            .filter(|a| {
                !band.contains(&a.id)
                    && c.band_of(a.id).is_empty()
                    && a.attacking == leader.attacking
                    && (!one_without || banding(a.id))
            })
            .map(|a| a.id)
            .collect()
    }

    /// Who divides `source`'s combat damage (CR 510.1c-d): its controller,
    /// but with banding (CR 702.22j-k) the other player when a creature
    /// with banding they control is blocking it or blocked by it.
    pub(super) fn damage_assigner(&self, source: ObjId) -> crate::ids::PlayerId {
        let own = self.objects[source].controller;
        if self.banding_sources == 0 {
            return own;
        }
        let Some(c) = self.combat.as_ref() else {
            return own;
        };
        let banding = |id: &ObjId| {
            self.objects.get(*id).is_some_and(|o| o.controller != own)
                && self
                    .characteristics(*id)
                    .is_some_and(|ch| ch.has(Keyword::Banding))
        };
        let other = match c.attacker(source) {
            // An attacker: its blockers.
            Some(a) => a.blockers.iter().any(banding),
            // A blocker: the attackers it blocks.
            None => c
                .attackers
                .iter()
                .filter(|a| a.blockers.contains(&source))
                .any(|a| banding(&a.id)),
        };
        if other { self.opponent(own) } else { own }
    }

    /// Whether a creature put onto the battlefield attacking `at` would be
    /// attacking it (CR 506.3c, 508.4a): a player the active player
    /// attacks, a planeswalker such a player controls, or a battle one
    /// protects, on the battlefield now.
    pub(super) fn entering_can_attack(&self, at: Target) -> bool {
        let foe = |p: PlayerId| p != self.active_player && self.players_in_game().any(|q| q == p);
        let id = match at {
            Target::Player(p) => return foe(p),
            Target::Object(id) => id,
        };
        let Some(o) = self.objects.get(id).filter(|o| o.zone == Zone::Battlefield) else {
            return false;
        };
        self.characteristics(id).is_some_and(|c| {
            c.is_planeswalker() && foe(o.controller)
                || c.is_battle() && self.protector(id).is_some_and(foe)
        })
    }

    /// What a creature entering attacking attacks unless its controller
    /// chooses otherwise (CR 508.4): `like` (what the source of the effect
    /// attacks) if it still can be, else the defending player.
    pub(super) fn entering_default(&self, like: Option<Target>) -> Target {
        like.filter(|t| self.entering_can_attack(*t))
            .unwrap_or_else(|| Target::Player(self.opponent(self.active_player)))
    }

    /// A creature put onto the battlefield attacking (CR 506.3a): it was
    /// never declared as an attacker, so "whenever ... attacks" doesn't
    /// see it (CR 508.4); after blockers are declared it is unblocked.
    /// It isn't attacking if it isn't a creature or is a battle too (CR
    /// 506.3a, 506.3f), if its controller isn't the attacking player (CR
    /// 506.3b), or if what it would attack can't be (CR 506.3c, 508.4a).
    pub(super) fn enter_attacking(&mut self, id: ObjId, target: Target) {
        let able = self.combat.is_some()
            && self.is_fighting_creature(id)
            && self.objects[id].controller == self.active_player
            && self.entering_can_attack(target);
        let Some(c) = self.combat.as_ref().filter(|_| able) else {
            return;
        };
        // Two effects may each say it enters attacking (Hanweir
        // Garrison's tokens under Kira Nerys, Firebrand).
        if c.attackers.iter().any(|a| a.id == id) {
            return;
        }
        let at_planeswalker = self.is_planeswalker_target(target);
        let Some(c) = self.combat.as_mut() else {
            return;
        };
        c.attackers.push(Attacker {
            id,
            attacking: target,
            at_planeswalker,
            blockers: SmallVec::new(),
            blocked: false,
        });
        self.combat_bump();
        let player = self.objects[id].controller;
        self.emit(Event::Acted {
            player,
            obj: Some(id),
            action: crate::card::KeywordAction::EntersAttacking,
            n: 1,
        });
    }

    /// Whether `p` pays what the attack or block another player declared
    /// with `p`'s creatures costs. "Its controller can choose to pay that
    /// cost or not. If that player decides to not pay that cost, you must
    /// propose a new set of blocking creatures." (Odric, Master
    /// Tactician's ruling).
    #[cold]
    fn pays_for_proposal(&mut self, p: PlayerId, creature: ObjId) -> bool {
        use crate::decision::{Choice, DecisionKind};
        let def = self.objects[creature].def;
        self.choose_mid(
            p,
            DecisionKind::PayOrCounter { def },
            vec![Choice::Accept, Choice::Decline],
        ) == 0
    }

    #[allow(clippy::too_many_lines)]
    pub(super) fn finish_blocks(&mut self, mut blocks: Vec<(ObjId, ObjId)>) {
        let defender = self.opponent(self.active_player);
        let proposed = (self.attack_rule_sources > 0
            && self.combat_decider(defender, false) != defender)
            .then(|| blocks.clone());
        // CR 506.5: "can't block alone".
        if self.blocks_alone_illegally(&blocks) {
            blocks.clear();
        }
        // "Can't block unless at least two other creatures block".
        let mut blockers: Vec<ObjId> = Vec::new();
        for (b, _) in &blocks {
            if !blockers.contains(b) {
                blockers.push(*b);
            }
        }
        if !self.set_legal(&blockers, true) {
            let ok = self.legal_part(&blockers, true);
            blocks.retain(|(b, _)| ok.contains(b));
        }
        // CR 702.22h: a creature blocking one creature in a band blocks
        // the whole band.
        if self.banding_sources > 0
            && let Some(c) = self.combat.as_ref()
            && !c.bands.is_empty()
        {
            let mut extra = Vec::new();
            for (b, a) in &blocks {
                for other in c.band_of(*a) {
                    if !blocks.contains(&(*b, *other)) && !extra.contains(&(*b, *other)) {
                        extra.push((*b, *other));
                    }
                }
            }
            blocks.extend(extra);
        }
        // CR 509.1d, 509.1f-g: block taxes; a declaration that can't pay
        // them drops its last blocks until it can.
        let mut tax = self.block_tax(&blocks);
        while tax > 0 && !self.can_pay_generic(defender, tax) {
            blocks.pop();
            tax = self.block_tax(&blocks);
        }
        if tax > 0
            && let Some(set) = proposed
        {
            if self.combat.as_ref().is_some_and(|c| c.blocks_refused(&set)) {
                while tax > 0 {
                    blocks.pop();
                    tax = self.block_tax(&blocks);
                }
            } else if !self.pays_for_proposal(defender, blocks[0].0) {
                if let Some(c) = self.combat.as_mut() {
                    c.refused_blocks.push(set);
                }
                self.flow = crate::state::Flow::DeclareBlockers {
                    chosen: Vec::new(),
                    incremental: false,
                };
                return;
            }
        }
        self.pay_tax_chosen(defender, tax);
        let mut newly_blocked: SmallVec<[ObjId; 4]> = SmallVec::new();
        for (blocker, attacker) in &blocks {
            if let Some(a) = self.combat.as_mut().and_then(|c| c.attacker_mut(*attacker)) {
                if !a.blocked {
                    newly_blocked.push(*attacker);
                }
                a.blockers.push(*blocker);
                a.blocked = true;
            }
        }
        for b in &blockers {
            if blocks.iter().any(|(x, _)| x == b) && !self.blockers_this_turn.contains(b) {
                self.blockers_this_turn.push(*b);
            }
        }
        for (b, _) in &blocks {
            self.note_fought(*b);
        }
        // Blocking status feeds statics ("as long as equipped creature is
        // blocking or blocked by a Goblin", Sting, the Glinting Dagger),
        // and the "blocks" triggers below read characteristics.
        self.combat_bump();
        // The record of the turn's blocks, with the creatures as they are
        // now blocking (read after the bump).
        for (blocker, attacker) in &blocks {
            if let (Some(blocker_c), Some(attacker_c)) = (
                self.characteristics(*blocker),
                self.characteristics(*attacker),
            ) {
                self.blocks_this_turn.push(crate::state::BlockRecord {
                    blocker: *blocker,
                    attacker: *attacker,
                    combat: self.combats_this_turn,
                    blocker_c,
                    attacker_c,
                });
            }
        }
        let mut first = true;
        for (blocker, attacker) in blocks {
            self.first_block_event = first;
            first = false;
            self.emit(Event::Block { blocker, attacker });
            self.first_block_event = false;
        }
        for attacker in newly_blocked {
            self.emit(Event::Blocked { attacker });
        }
        // CR 509.1h: the attackers no creature blocks ("attacks and isn't
        // blocked").
        let unblocked: SmallVec<[ObjId; 4]> = self
            .combat
            .as_ref()
            .map(|c| {
                c.attackers
                    .iter()
                    .filter(|a| !a.blocked)
                    .map(|a| a.id)
                    .collect()
            })
            .unwrap_or_default();
        for attacker in unblocked {
            self.emit(Event::Unblocked { attacker });
        }
        self.combat_bump();
        self.give_priority(self.active_player);
    }

    /// Whether creatures were declared as attackers or put onto the
    /// battlefield attacking this combat, those removed from it since too:
    /// without any the declare blockers and combat damage steps are
    /// skipped (CR 508.8).
    pub(super) fn creatures_attacked(&self) -> bool {
        self.combat
            .as_ref()
            .is_some_and(|c| !c.attackers.is_empty() || !c.left_attackers.is_empty())
    }

    pub(super) fn any_first_strike_in_combat(&self) -> bool {
        let Some(c) = &self.combat else {
            return false;
        };
        // A blocker of an attacker since gone counts (CR 510.4).
        c.creatures()
            .filter_map(|id| self.characteristics(id))
            .any(|ch| ch.has(Keyword::FirstStrike) || ch.has(Keyword::DoubleStrike))
    }

    /// Whether `id` assigns combat damage in the current damage step (CR 510.4).
    pub(super) fn deals_damage_this_step(&self, id: ObjId, first_strike_step: bool) -> bool {
        // "This creature assigns no combat damage this turn" (CR 510.1a).
        if !self.no_combat_damage.is_empty() && self.no_combat_damage.iter().any(|(o, _)| *o == id)
        {
            return false;
        }
        let Some(c) = self.characteristics(id) else {
            return false;
        };
        let fs = c.has(Keyword::FirstStrike);
        let ds = c.has(Keyword::DoubleStrike);
        let had_fs_step = self
            .combat
            .as_ref()
            .is_some_and(|c| c.had_first_strike_step);
        if first_strike_step {
            fs || ds
        } else if had_fs_step {
            // CR 510.4: those with double strike now, and those that had
            // neither as the first step began.
            ds || !self
                .combat
                .as_ref()
                .is_some_and(|c| c.struck_first.contains(&id))
        } else {
            true
        }
    }

    /// CR 510.1: compute all automatic assignments, queue the ones needing a
    /// player's division, then deal damage.
    pub(super) fn start_damage_assignment(&mut self, first_strike_step: bool) {
        let combat = self.combat.clone().unwrap_or_default();
        let mut assigned = Vec::new();
        let mut queue = Vec::new();
        for a in &combat.attackers {
            if !self.objects.contains_key(a.id) || !self.is_creature_on_battlefield(a.id) {
                continue;
            }
            if !self.deals_damage_this_step(a.id, first_strike_step) {
                continue;
            }
            let c = self.characteristics(a.id).expect("attacker exists");
            let power = combat_damage_of(&c);
            if power == 0 {
                continue;
            }
            let live_blockers: Vec<ObjId> = a
                .blockers
                .iter()
                .copied()
                .filter(|b| self.is_creature_on_battlefield(*b))
                .collect();
            // "creatures you control assign their combat damage this turn
            // as though they weren't blocked" (Predatory Focus).
            let blocked = a.blocked && !self.as_unblocked(a.id);
            // "You may have this creature assign its combat damage as
            // though it weren't blocked" (CR 510.1c-d): its controller
            // chooses, blocked or not by live creatures.
            if blocked && c.has(Keyword::AssignsAsUnblocked) && self.attack_target_live(a).is_some()
            {
                queue.push(a.id);
                continue;
            }
            // CR 702.19c: trample over planeswalkers, attacking a
            // planeswalker with more power than it needs: its controller
            // divides, blocked or not.
            if c.has(Keyword::TrampleOverPlaneswalkers) && self.over_planeswalker(a).is_some() {
                queue.push(a.id);
                continue;
            }
            if !blocked {
                if let Some(target) = self.attack_target_live(a) {
                    assigned.push(DamageAssignment {
                        source: a.id,
                        target,
                        amount: power,
                    });
                }
            } else if live_blockers.is_empty() {
                // CR 510.1c: no damage; trample assigns it all to the player (CR 702.19d).
                if Self::tramples(&c)
                    && let Some(target) = self.attack_target_live(a)
                {
                    assigned.push(DamageAssignment {
                        source: a.id,
                        target,
                        amount: power,
                    });
                }
            } else if live_blockers.len() == 1 && !Self::tramples(&c) {
                assigned.push(DamageAssignment {
                    source: a.id,
                    target: Target::Object(live_blockers[0]),
                    amount: power,
                });
            } else {
                queue.push(a.id);
            }
        }
        // Tramplers divide after the others, whose damage to a blocker they
        // share counts toward lethal damage (CR 702.19b).
        // Those with trample over planeswalkers come last: what a trampler
        // assigns to the planeswalker counts for them (CR 702.19c).
        queue.sort_by_cached_key(|id| {
            self.characteristics(*id).map_or(0u8, |c| {
                if c.has(Keyword::TrampleOverPlaneswalkers) {
                    2
                } else {
                    u8::from(c.has(Keyword::Trample))
                }
            })
        });
        // Blockers (CR 510.1d): all to the one creature it blocks; a
        // blocker blocking several divides its damage among them.
        let mut seen: SmallVec<[ObjId; 8]> = SmallVec::new();
        for b in combat.attackers.iter().flat_map(|a| a.blockers.iter()) {
            if seen.contains(b) {
                continue;
            }
            seen.push(*b);
            if !self.is_creature_on_battlefield(*b)
                || !self.deals_damage_this_step(*b, first_strike_step)
            {
                continue;
            }
            let power = self.characteristics(*b).map_or(0, |c| combat_damage_of(&c));
            if power == 0 {
                continue;
            }
            let blocked = self.live_blocked_by(&combat, *b);
            match blocked.as_slice() {
                [] => {}
                [a] => assigned.push(DamageAssignment {
                    source: *b,
                    target: Target::Object(*a),
                    amount: power,
                }),
                _ => queue.push(*b),
            }
        }
        self.flow = Flow::AssignDamage {
            queue,
            assigned,
            given: Vec::new(),
        };
    }

    /// Lethal damage for a blocker from this source (CR 702.19b, 702.2c).
    pub fn lethal_for(&self, source: ObjId, blocker: ObjId) -> u32 {
        let left = self.lethal_unmarked(blocker);
        if left > 0
            && self
                .characteristics(source)
                .is_some_and(|c| c.has(Keyword::Deathtouch))
        {
            return 1;
        }
        left
    }

    /// `lethal_for` beside what other creatures assign in the same step (CR
    /// 702.19b), any of it from deathtouch being lethal (CR 702.2c).
    fn lethal_beside(&self, source: ObjId, blocker: ObjId, assigned: &[DamageAssignment]) -> u32 {
        let mut others = 0;
        for d in assigned {
            if d.target != Target::Object(blocker) || d.amount == 0 {
                continue;
            }
            if self
                .characteristics(d.source)
                .is_some_and(|c| c.has(Keyword::Deathtouch))
            {
                return 0;
            }
            others += d.amount;
        }
        self.lethal_for(source, blocker)
            .min(self.lethal_unmarked(blocker).saturating_sub(others))
    }

    /// The damage that would be lethal to a creature (CR 702.19b): damage
    /// already marked counts; one with lethal damage on it needs none.
    fn lethal_unmarked(&self, blocker: ObjId) -> u32 {
        let t = self
            .characteristics(blocker)
            .map_or(0, |c| self.lethal_damage(blocker, &c));
        t.saturating_sub(self.objects[blocker].damage)
    }

    /// The attackers still on the battlefield that `blocker` blocks.
    fn live_blocked_by(&self, combat: &crate::state::CombatState, blocker: ObjId) -> Vec<ObjId> {
        combat
            .attackers
            .iter()
            .filter(|a| a.blockers.contains(&blocker) && self.is_creature_on_battlefield(a.id))
            .map(|a| a.id)
            .collect()
    }

    /// All divisions of a blocker's combat damage among the creatures it
    /// blocks (CR 510.1d): any split, as its controller chooses.
    fn blocker_divisions(
        &self,
        blocker: ObjId,
        given: &[(Target, u32)],
    ) -> Vec<Vec<(Target, u32)>> {
        let combat = self.combat.as_ref().expect("in combat");
        let attackers = self.live_blocked_by(combat, blocker);
        let power = self
            .characteristics(blocker)
            .map_or(0, |c| combat_damage_of(&c));
        let lethal: Vec<u32> = attackers
            .iter()
            .map(|a| self.lethal_for(blocker, *a))
            .collect();
        let recipients: Vec<Target> = attackers.into_iter().map(Target::Object).collect();
        divide_among(&recipients, &lethal, power, given, &|_| true)
    }

    /// Whether `div`, chosen for the combat damage of `source`, is only
    /// what its first recipients get (`divide_among`).
    pub(super) fn division_goes_on(&self, source: ObjId, div: &[(Target, u32)]) -> bool {
        !div.is_empty()
            && self
                .characteristics(source)
                .is_some_and(|c| div.iter().map(|(_, n)| *n).sum::<u32>() < combat_damage_of(&c))
    }

    /// Whether the attacker `id` assigns its combat damage as though it
    /// weren't blocked by an effect on its controller
    /// (`PlayerRuleKind::CombatAsUnblocked`).
    fn as_unblocked(&self, id: ObjId) -> bool {
        !self.player_rules.is_empty()
            && self.player_rule(
                self.objects[id].controller,
                crate::card::PlayerRuleKind::CombatAsUnblocked,
            )
    }

    /// The attacker `id` as it deals combat damage: unblocked if
    /// `as_unblocked`.
    fn dealing_attacker(&self, id: ObjId) -> Option<crate::state::Attacker> {
        let mut a = self.combat.as_ref()?.attacker(id)?.clone();
        if a.blocked && self.as_unblocked(id) {
            a.blocked = false;
            a.blockers.clear();
        }
        Some(a)
    }

    /// All legal divisions of an attacker's damage (CR 510.1c, 702.19b),
    /// or of a blocker's that blocks several attackers (CR 510.1d).
    /// `assigned` is what others assign in the same step, `later` those
    /// still to assign theirs. Too many to list are asked a recipient at a
    /// time (`divide_among`), `given` what the first ones get.
    #[allow(clippy::too_many_lines)] // the recipients, then the divisions among them
    pub(super) fn damage_divisions(
        &self,
        attacker: ObjId,
        assigned: &[DamageAssignment],
        given: &[(Target, u32)],
        later: &[ObjId],
    ) -> Vec<Vec<(Target, u32)>> {
        let Some(a) = self.dealing_attacker(attacker) else {
            return self.blocker_divisions(attacker, given);
        };
        let c = self.characteristics(attacker).expect("attacker exists");
        let power = combat_damage_of(&c);
        let blockers = self.live_blockers(&a);
        // CR 702.22j: the defending player divides it "among any creatures
        // blocking it", none beyond them.
        let among_blockers = !blockers.is_empty()
            && self.damage_assigner(attacker) != self.objects[attacker].controller;
        // CR 702.19c: the planeswalker it attacks, and that planeswalker's
        // controller after it.
        let over = if c.has(Keyword::TrampleOverPlaneswalkers) && !among_blockers {
            self.over_planeswalker(&a)
        } else {
            None
        };
        let mut recipients: Vec<Target> = blockers.iter().map(|b| Target::Object(*b)).collect();
        let mut lethal: Vec<u32> = blockers
            .iter()
            .map(|b| self.lethal_beside(attacker, *b, assigned))
            .collect();
        // The planeswalker needs damage equal to its loyalty before any
        // goes on to its controller, what others assign to it in the same
        // step counted (CR 702.19c).
        let mut planeswalker = None;
        if let Some((pw, _)) = over {
            let others = assigned
                .iter()
                .filter(|d| d.target == Target::Object(pw))
                .fold(0u32, |n, d| n.saturating_add(d.amount));
            let loyalty = self.objects[pw]
                .counters(crate::card::CounterKind::Loyalty)
                .saturating_sub(others);
            // One that blocks the creature attacking it needs the greater of
            // that and lethal damage (Thrasta, Tempest's Roar's ruling).
            if let Some(i) = blockers.iter().position(|b| *b == pw) {
                lethal[i] = lethal[i].max(loyalty);
                planeswalker = Some((i, loyalty));
            } else {
                planeswalker = Some((lethal.len(), loyalty));
                recipients.push(Target::Object(pw));
                lethal.push(loyalty);
            }
        }
        let through = match over {
            Some((_, p)) => Some(Target::Player(p)),
            None if among_blockers || !Self::tramples(&c) => None,
            None => self.attack_target_live(&a),
        };
        let shared = self.shared_lethal(attacker, &blockers, assigned, later);
        if let Some(t) = through {
            recipients.push(t);
        }
        let n = recipients.len();
        // Trample's lethal rule: the player slot may be nonzero only if
        // every blocker has at least lethal. Of blockers it shares with
        // other tramplers the total counts (CR 510.1e, `SharedLethal`).
        let legal = |parts: &[u32]| {
            let beyond = through.is_some() && parts[n - 1] > 0;
            match &shared {
                Some(s) => {
                    (!beyond || planeswalker.is_none_or(|(i, loyalty)| parts[i] >= loyalty))
                        && self.covers_shared(s, attacker, &parts[..blockers.len()], beyond)
                }
                None => !beyond || parts[..n - 1].iter().zip(&lethal).all(|(p, l)| p >= l),
            }
        };
        let mut out = divide_among(&recipients, &lethal, power, given, &legal);
        // "as though it weren't blocked": all of it to what it attacks,
        // offered last (the usual division stays the default).
        if given.is_empty()
            && a.blocked
            && c.has(Keyword::AssignsAsUnblocked)
            && let Some(t) = self.attack_target_live(&a)
        {
            if out.is_empty() {
                // No live blockers and no trample: the usual is none.
                out.push(Vec::new());
            }
            let all = vec![(t, power)];
            let unshared = shared
                .as_ref()
                .is_none_or(|s| self.covers_shared(s, attacker, &[], false));
            if unshared && !out.contains(&all) {
                out.push(all);
            }
        }
        out
    }

    /// The creatures blocking `a` that are still there.
    fn live_blockers(&self, a: &Attacker) -> Vec<ObjId> {
        a.blockers
            .iter()
            .copied()
            .filter(|b| self.is_creature_on_battlefield(*b))
            .collect()
    }

    /// What the damage of `attacker`, blocked by `blockers`, has to do with
    /// that of other tramplers with the same player dividing it: `None`
    /// unless one of its blockers blocks a trampler that has already
    /// assigned damage beyond its blockers, or an attacker still to assign.
    fn shared_lethal(
        &self,
        attacker: ObjId,
        blockers: &[ObjId],
        assigned: &[DamageAssignment],
        later: &[ObjId],
    ) -> Option<SharedLethal> {
        let combat = self.combat.as_ref()?;
        // Only a creature that blocks several attackers is shared.
        if !blockers.iter().any(|b| {
            let blocked = combat.attackers.iter().filter(|a| a.blockers.contains(b));
            blocked.count() > 1
        }) {
            return None;
        }
        let dealer = self.damage_assigner(attacker);
        let mut owed: Vec<ObjId> = Vec::new();
        for a in &combat.attackers {
            let blocked_by = match self.dealing_attacker(a.id) {
                Some(a) => self.live_blockers(&a),
                None => continue,
            };
            let to = |on_blocker: bool| {
                assigned.iter().any(|d| {
                    d.source == a.id
                        && d.amount > 0
                        && on_blocker
                            == matches!(d.target, Target::Object(b) if blocked_by.contains(&b))
                })
            };
            // One that assigns its damage as though it weren't blocked
            // needn't give its blockers any.
            let as_unblocked = !to(true)
                && self
                    .characteristics(a.id)
                    .is_some_and(|c| c.has(Keyword::AssignsAsUnblocked));
            if to(false) && !as_unblocked {
                owed.extend(blocked_by);
            }
        }
        let later: Vec<Supplier> = later
            .iter()
            .filter(|id| combat.attacker(**id).is_some() && self.damage_assigner(**id) == dealer)
            .filter_map(|id| {
                let c = self.characteristics(*id)?;
                Some(Supplier {
                    power: combat_damage_of(&c),
                    deathtouch: c.has(Keyword::Deathtouch),
                    blockers: self.live_blockers(&self.dealing_attacker(*id)?),
                })
            })
            .collect();
        let meets = |b: &ObjId| owed.contains(b) || later.iter().any(|s| s.blockers.contains(b));
        blockers.iter().any(meets).then(|| SharedLethal {
            blockers: blockers.to_vec(),
            assigned: assigned.to_vec(),
            owed,
            later,
        })
    }

    /// Whether, `attacker` giving `parts` to its blockers and some damage
    /// `beyond` them or not, every blocker of a trampler that assigns
    /// damage beyond its blockers can still be assigned lethal damage in
    /// all (CR 510.1e, 702.19b).
    fn covers_shared(
        &self,
        s: &SharedLethal,
        attacker: ObjId,
        parts: &[u32],
        beyond: bool,
    ) -> bool {
        let mut assigned = s.assigned.clone();
        for (blocker, amount) in s.blockers.iter().zip(parts) {
            assigned.push(DamageAssignment {
                source: attacker,
                target: Target::Object(*blocker),
                amount: *amount,
            });
        }
        let mut lacking: Vec<(ObjId, u32)> = Vec::new();
        let own = if beyond { s.blockers.as_slice() } else { &[] };
        for b in s.owed.iter().chain(own) {
            if lacking.iter().any(|(x, _)| x == b) {
                continue;
            }
            let n = self.lethal_beside(attacker, *b, &assigned);
            if n > 0 {
                // What this creature could have given it is settled: the
                // full damage, not the 1 its own deathtouch would need.
                let given = assigned
                    .iter()
                    .filter(|d| d.target == Target::Object(*b))
                    .fold(0u32, |n, d| n.saturating_add(d.amount));
                lacking.push((*b, self.lethal_unmarked(*b).saturating_sub(given)));
            }
        }
        let mut later = s.later.clone();
        can_supply(&lacking, &mut Vec::new(), &mut later)
    }

    /// CR 510.2: all combat damage is dealt simultaneously.
    pub(super) fn deal_combat_damage(&mut self, assigned: Vec<DamageAssignment>) {
        self.shield_batch.clear();
        self.shield_counter_batch.clear();
        self.next_time_batch.clear();
        // One event for what joins by event (CR 603.2c).
        self.batch_from = self.next_timestamp;
        self.batch_kind = 0;
        self.new_damage();
        // One life gain a lifelink source (CR 120.3f, 510.2).
        let damage = self.begin_simultaneous_damage();
        let shields = if self.pool.one_off_statics {
            self.raise_combat_shields(&assigned)
        } else {
            Vec::new()
        };
        if self.limited_shield_up() {
            self.damage_ahead.clone_from(&assigned);
        }
        for DamageAssignment {
            source,
            target,
            amount,
        } in assigned
        {
            self.deal_damage(source, target, amount, true);
        }
        self.damage_ahead.clear();
        if !shields.is_empty() {
            self.replacements
                .retain(|e| !shields.contains(&e.timestamp));
        }
        self.combat_redirects.clear();
        self.end_simultaneous_damage(damage);
        self.give_priority(self.active_player);
    }
}

/// How an attacker's damage bears on blockers it shares with other
/// tramplers (`GameState::shared_lethal`).
struct SharedLethal {
    /// Its own blockers.
    blockers: Vec<ObjId>,
    /// What has been assigned so far.
    assigned: Vec<DamageAssignment>,
    /// The blockers of tramplers that have assigned damage beyond them.
    owed: Vec<ObjId>,
    /// The attackers still to assign their damage.
    later: Vec<Supplier>,
}

/// An attacker still to assign its combat damage.
#[derive(Clone)]
struct Supplier {
    power: u32,
    deathtouch: bool,
    blockers: Vec<ObjId>,
}

/// Whether `later` can assign each of `lacking` the damage it lacks: 1 from
/// a creature with deathtouch, or the whole of it. `whole` are those
/// already settled to get the whole.
fn can_supply(
    lacking: &[(ObjId, u32)],
    whole: &mut Vec<(ObjId, u32)>,
    later: &mut [Supplier],
) -> bool {
    if let Some(((b, n), rest)) = lacking.split_first() {
        for i in 0..later.len() {
            let s = &mut later[i];
            if s.deathtouch && s.power > 0 && s.blockers.contains(b) {
                s.power -= 1;
                let ok = can_supply(rest, whole, later);
                later[i].power += 1;
                if ok {
                    return true;
                }
            }
        }
        whole.push((*b, *n));
        let ok = can_supply(rest, whole, later);
        whole.pop();
        return ok;
    }
    // Hall's condition: no group of them lacks more than those that can
    // assign damage to one of the group have. (More than a dozen: no.)
    whole.len() <= 12
        && (1usize..1 << whole.len()).all(|mask| {
            let group = || {
                let picked = |(i, _): &(usize, _)| mask & (1 << i) != 0;
                whole.iter().enumerate().filter(picked).map(|(_, x)| x)
            };
            let need = group().fold(0u32, |n, (_, k)| n.saturating_add(*k));
            let have = later
                .iter()
                .filter(|s| group().any(|(b, _)| s.blockers.contains(b)))
                .fold(0u32, |n, s| n.saturating_add(s.power));
            need <= have
        })
}

/// All subsets of `items`, smallest first, each in the items' order.
pub(super) fn subsets(items: &[ObjId]) -> Vec<Vec<ObjId>> {
    let n = items.len();
    let mut out: Vec<Vec<ObjId>> = (0..(1usize << n))
        .map(|mask| {
            (0..n)
                .filter(|i| mask & (1 << i) != 0)
                .map(|i| items[i])
                .collect()
        })
        .collect();
    out.sort_by_key(Vec::len);
    out
}

/// All block assignments: each blocker picks none, one, or (with a
/// capacity above one, CR 509.1a) up to `caps[i]` of its allowed attackers.
pub(super) fn block_assignments(
    blockers: &[ObjId],
    can_block: &[Vec<ObjId>],
    caps: &[usize],
) -> Vec<Vec<(ObjId, ObjId)>> {
    let mut out: Vec<Vec<(ObjId, ObjId)>> = vec![Vec::new()];
    for ((b, allowed), cap) in blockers.iter().zip(can_block).zip(caps) {
        // Each partial declaration is followed by itself with each choice
        // added; every new list is allocated once, at its final length (a
        // clone then an extend reallocated each one).
        if *cap <= 1 {
            // None, or one of the allowed attackers.
            let mut next = Vec::with_capacity(out.len() * (allowed.len() + 1));
            for partial in out {
                // `partial` itself first, moved in once the others are made.
                let at = next.len();
                next.push(Vec::new());
                for a in allowed {
                    let mut p = Vec::with_capacity(partial.len() + 1);
                    p.extend_from_slice(&partial);
                    p.push((*b, *a));
                    next.push(p);
                }
                next[at] = partial;
            }
            out = next;
        } else {
            let choices: Vec<Vec<ObjId>> = subsets(allowed)
                .into_iter()
                .filter(|s| s.len() <= *cap)
                .collect();
            let mut next = Vec::with_capacity(out.len() * choices.len());
            for partial in &out {
                for choice in &choices {
                    let mut p = Vec::with_capacity(partial.len() + choice.len());
                    p.extend_from_slice(partial);
                    p.extend(choice.iter().map(|a| (*b, *a)));
                    next.push(p);
                }
            }
            out = next;
        }
    }
    out
}

/// A creature that may still block more attackers, for `join_blocks`.
struct BlockerRow {
    /// How many more.
    left: usize,
    /// Whether it can block each of the attackers short of blockers.
    may: SmallVec<[bool; 4]>,
    /// Those it is to block (positions among them).
    joins: SmallVec<[usize; 2]>,
}

/// Finds each attacker in `missing` as many more blockers as it is short of,
/// preferring the first in `rows`.
fn join_blocks(mut rows: Vec<BlockerRow>, missing: &[(ObjId, usize)]) -> Option<Vec<BlockerRow>> {
    /// Gives attacker `a` one more blocker, another taking over what that
    /// one was to block if need be.
    fn join(rows: &mut [BlockerRow], a: usize, seen: &mut [bool]) -> bool {
        for i in 0..rows.len() {
            if seen[i] || !rows[i].may[a] || rows[i].joins.contains(&a) {
                continue;
            }
            seen[i] = true;
            if rows[i].joins.len() < rows[i].left {
                rows[i].joins.push(a);
                return true;
            }
            for at in 0..rows[i].joins.len() {
                let other = rows[i].joins[at];
                if join(rows, other, seen) {
                    rows[i].joins[at] = a;
                    return true;
                }
            }
        }
        false
    }
    for (a, (_, n)) in missing.iter().enumerate() {
        for _ in 0..*n {
            let mut seen = vec![false; rows.len()];
            if !join(&mut rows, a, &mut seen) {
                return None;
            }
        }
    }
    Some(rows)
}

/// How many choices `block_assignments` gives a blocker with `n` allowed
/// attackers and capacity `cap`: the subsets of at most `cap` of them.
pub(super) fn block_choices(n: usize, cap: usize) -> usize {
    let mut total = 0usize;
    let mut binom = 1usize; // C(n, k)
    for k in 0..=n.min(cap) {
        total = total.saturating_add(binom);
        binom = binom.saturating_mul(n - k) / (k + 1);
    }
    total
}

/// The blocking requirements of one declaration (CR 509.1c).
#[derive(Default)]
pub(super) struct BlockRequirements {
    /// Creatures that block if able: here and in the lists below, one
    /// under several such effects is listed once for each.
    must_block: Vec<ObjId>,
    /// Attackers that must be blocked if able.
    must_be_blocked: Vec<ObjId>,
    /// Attackers every creature able to block must block.
    lure: Vec<ObjId>,
    /// Attackers that must be blocked by one of these if able ("must be
    /// blocked by an Eldrazi if able").
    must_be_blocked_by: Vec<(ObjId, Vec<ObjId>)>,
    /// Attackers that must be blocked by exactly one creature if able.
    exactly_one: Vec<ObjId>,
    /// (blocker, attacker): this creature blocks that one if able.
    pairs: Vec<(ObjId, ObjId)>,
}

/// What a declaration of blockers can still add.
pub(super) struct BlockRoom<'a> {
    pub(super) attackers: &'a [ObjId],
    /// The creatures that can block one more, the attackers each may still
    /// block, and how many of them.
    pub(super) blockers: &'a [ObjId],
    pub(super) can_block: &'a [Vec<ObjId>],
    pub(super) caps: &'a [usize],
}

impl BlockRoom<'_> {
    /// For each blocker the position of the first that is no different from
    /// it as far as the requirements go.
    fn kinds(&self, reqs: &BlockRequirements, chosen: &[(ObjId, ObjId)]) -> Vec<usize> {
        let same = |i: usize, j: usize| {
            let (x, y) = (self.blockers[i], self.blockers[j]);
            let must = |b: ObjId| reqs.must_block.iter().filter(|m| **m == b).count();
            let blocks = |b: ObjId| chosen.iter().any(|(c, _)| *c == b);
            let pairs = |b: ObjId| {
                let own = reqs.pairs.iter().filter(move |p| p.0 == b);
                own.map(|p| p.1).collect::<SmallVec<[ObjId; 2]>>()
            };
            self.caps[i] == self.caps[j]
                && self.can_block[i] == self.can_block[j]
                && must(x) == must(y)
                && blocks(x) == blocks(y)
                && pairs(x) == pairs(y)
                && reqs
                    .must_be_blocked_by
                    .iter()
                    .all(|(_, by)| by.contains(&x) == by.contains(&y))
        };
        let mut firsts: Vec<usize> = Vec::new();
        (0..self.blockers.len())
            .map(|i| {
                let known = firsts.iter().copied().find(|j| same(*j, i));
                known.unwrap_or_else(|| {
                    firsts.push(i);
                    i
                })
            })
            .collect()
    }
}

/// A point `GameState::most_obeyed` has come to.
#[derive(Clone, PartialEq, Eq, Hash)]
struct BlockState {
    /// The blockers of each attacker that matters, as far as they matter.
    counts: SmallVec<[u16; 8]>,
    /// Which of the "must be blocked by" requirements are obeyed.
    by_met: SmallVec<[bool; 2]>,
    /// The creatures blocking, if their number is limited.
    blocking: usize,
    /// How many attackers the creature being gone through blocks.
    used: u16,
}

/// Leaves of each state the way that obeys the most, and at most `most`
/// states, the best.
fn keep_best(states: &mut Vec<(BlockState, usize, usize)>, most: usize) {
    let mut best: std::collections::HashMap<BlockState, usize> =
        std::collections::HashMap::with_capacity(states.len());
    let mut out: Vec<(BlockState, usize, usize)> = Vec::with_capacity(states.len());
    for s in states.drain(..) {
        match best.entry(s.0.clone()) {
            std::collections::hash_map::Entry::Occupied(at) => {
                let at = *at.get();
                if s.1 > out[at].1 {
                    out[at] = s;
                }
            }
            std::collections::hash_map::Entry::Vacant(v) => {
                v.insert(out.len());
                out.push(s);
            }
        }
    }
    if out.len() > most {
        out.sort_by_key(|(_, n, _)| std::cmp::Reverse(*n));
        out.truncate(most);
    }
    *states = out;
}

impl BlockRequirements {
    /// Whether one of them is about the attacker `a`.
    fn names(&self, a: ObjId) -> bool {
        self.lure.contains(&a)
            || self.must_be_blocked.contains(&a)
            || self.exactly_one.contains(&a)
            || self.pairs.iter().any(|p| p.1 == a)
            || self.must_be_blocked_by.iter().any(|m| m.0 == a)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.must_block.is_empty()
            && self.must_be_blocked.is_empty()
            && self.lure.is_empty()
            && self.pairs.is_empty()
            && self.must_be_blocked_by.is_empty()
            && self.exactly_one.is_empty()
    }

    /// How many requirements `blocks` obeys. Each blocker that blocks if
    /// able, each attacker that must be blocked, and each (blocker, lure
    /// attacker) pair is one requirement; a blocker unable to block can't
    /// obey its requirement, so counting only the obeyed ones is enough to
    /// compare declarations.
    pub(super) fn obeyed(&self, blocks: &[(ObjId, ObjId)]) -> usize {
        self.must_block
            .iter()
            .filter(|m| blocks.iter().any(|(b, _)| b == *m))
            .count()
            + self
                .must_be_blocked
                .iter()
                .filter(|m| blocks.iter().any(|(_, a)| a == *m))
                .count()
            + blocks
                .iter()
                .map(|(_, a)| self.lure.iter().filter(|l| *l == a).count())
                .sum::<usize>()
            + self.pairs.iter().filter(|p| blocks.contains(p)).count()
            + self
                .must_be_blocked_by
                .iter()
                .filter(|(m, by)| blocks.iter().any(|(b, a)| a == m && by.contains(b)))
                .count()
            + self
                .exactly_one
                .iter()
                .filter(|m| blocks.iter().filter(|(_, a)| a == *m).count() == 1)
                .count()
    }
}

/// The divisions of `power` damage among `recipients` that are `legal`
/// (judged by the amounts in their order), without the recipients that get
/// none. With `MAX_DIVISION_OPTIONS` or more, the amounts for the next
/// recipient instead, each with what those before it were `given` (a 0
/// too): only those some legal division goes on from. Of these, and once
/// something is given, the first is the usual one: `lethal` damage to each
/// recipient in turn, the rest to the last.
fn divide_among(
    recipients: &[Target],
    lethal: &[u32],
    power: u32,
    given: &[(Target, u32)],
    legal: &dyn Fn(&[u32]) -> bool,
) -> Vec<Vec<(Target, u32)>> {
    let (n, next) = (recipients.len(), given.len());
    let mut parts = vec![0u32; n];
    for (part, (_, amount)) in parts.iter_mut().zip(given) {
        *part = *amount;
    }
    let left = power.saturating_sub(parts.iter().sum());
    let mut out: Vec<Vec<u32>> = Vec::new();
    compose(left, next, &mut parts.clone(), &mut |all| {
        if legal(all) {
            out.push(all.to_vec());
        }
        out.len() < MAX_DIVISION_OPTIONS
    });
    let many = out.len() >= MAX_DIVISION_OPTIONS;
    if many || next > 0 {
        let mut usual = parts.clone();
        let mut rest = left;
        for (part, need) in usual.iter_mut().zip(lethal).skip(next) {
            *part = rest.min(*need);
            rest -= *part;
        }
        if let Some(last) = usual.last_mut() {
            *last += rest;
        }
        if !legal(&usual)
            && let Some(first) = out.first()
        {
            usual.clone_from(first);
        }
        if many {
            let mut amounts = vec![usual[next]];
            for amount in (0..=left).filter(|k| *k != usual[next]) {
                let (mut found, mut tries) = (false, 0);
                parts[next] = amount;
                compose(left - amount, next + 1, &mut parts, &mut |all| {
                    found = legal(all);
                    tries += 1;
                    !found && tries < MAX_COMPLETIONS
                });
                if found {
                    amounts.push(amount);
                }
            }
            return amounts
                .into_iter()
                .map(|k| {
                    let mut div = given.to_vec();
                    div.push((recipients[next], k));
                    div
                })
                .collect();
        }
        if let Some(i) = out.iter().position(|p| *p == usual) {
            out[..=i].rotate_right(1);
        }
    }
    out.into_iter()
        .map(|all| {
            let each = recipients.iter().copied().zip(all);
            each.filter(|(_, k)| *k > 0).collect()
        })
        .collect()
}

/// How many divisions `divide_among` looks through for a legal one that
/// gives a recipient some amount.
const MAX_COMPLETIONS: u32 = 4096;

/// Visit every way of writing `total` as an ordered sum of `parts.len()`
/// non-negative parts. The visitor returns `false` to stop.
pub(super) fn compose(
    total: u32,
    index: usize,
    parts: &mut Vec<u32>,
    visit: &mut dyn FnMut(&[u32]) -> bool,
) -> bool {
    if parts.is_empty() {
        return true;
    }
    if index == parts.len() - 1 {
        parts[index] = total;
        return visit(parts);
    }
    for v in (0..=total).rev() {
        parts[index] = v;
        if !compose(total - v, index + 1, parts, visit) {
            return false;
        }
    }
    true
}

/// The combat damage a creature assigns (CR 510.1a): its power, or its
/// toughness for "assigns combat damage equal to its toughness rather than
/// its power".
fn combat_damage_of(c: &crate::state::Characteristics) -> u32 {
    let n = if c.has(Keyword::AssignsToughness) {
        c.toughness
    } else if c.power < 0 && c.has(Keyword::AssignsNegativePower) {
        -c.power
    } else {
        c.power
    };
    u32::try_from(n).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use slotmap::SlotMap;

    #[test]
    fn compositions_and_subsets() {
        let mut seen = Vec::new();
        let mut parts = vec![0; 3];
        compose(2, 0, &mut parts, &mut |p| {
            seen.push(p.to_vec());
            true
        });
        assert_eq!(seen.len(), 6); // C(2+3-1, 3-1)
        assert!(seen.contains(&vec![2, 0, 0]));
        assert!(seen.contains(&vec![0, 1, 1]));

        let mut sm: SlotMap<ObjId, ()> = SlotMap::with_key();
        let ids: Vec<ObjId> = (0..3).map(|_| sm.insert(())).collect();
        let subs = subsets(&ids);
        assert_eq!(subs.len(), 8);
        assert_eq!(subs[0].len(), 0);
        assert_eq!(subs[7].len(), 3);
        let blocks = block_assignments(&ids[..2], &[vec![ids[2]], vec![ids[2]]], &[1, 1]);
        assert_eq!(blocks.len(), 4);
        // A blocker that can block both of two attackers: none, either, both.
        let blocks = block_assignments(&ids[..1], &[ids[1..].to_vec()], &[2]);
        assert_eq!(blocks.len(), 4);
        assert_eq!(block_choices(2, 2), 4);
        assert_eq!(block_choices(2, 1), 3);
        assert_eq!(block_choices(3, usize::MAX), 8);
    }
}
