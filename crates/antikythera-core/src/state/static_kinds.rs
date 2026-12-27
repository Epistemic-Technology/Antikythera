//! Which kinds of player-level static ability any permanent or emblem in
//! play could have in force: one word per `GameState::cversion`, so that a
//! question asked for every permanent and every ability ("can its abilities
//! be activated?") doesn't walk the battlefield for the one static there,
//! nearly always of another kind.

use super::GameState;
use crate::card::{AbilityDef, PlayerStaticKind};

/// A set of groups of `AbilityDef`s that act on players, spells and costs.
#[derive(Copy, Clone, Default, Eq, PartialEq, Debug)]
pub(crate) struct StaticKinds(u32);

impl StaticKinds {
    /// Of every group: a static that grants player-level ones is in play.
    const ALL: Self = Self(u32::MAX);
    /// Every kind without a group of its own.
    const OTHER: Self = Self(1);
    pub(crate) const CHOSEN_NAME: Self = Self(1 << 1);
    /// `ActivationCost` that doesn't look at targets.
    pub(crate) const ACTIVATION_COST: Self = Self(1 << 2);
    /// `ActivationCost` that does.
    pub(crate) const TARGET_COST: Self = Self(1 << 3);
    /// What `GameState::activation_silenced` and `cant_cast_spells` read.
    pub(crate) const SILENCE: Self = Self(1 << 4);
    /// "Players can't pay life or sacrifice ... for costs."
    pub(crate) const COST_BAN: Self = Self(1 << 5);
    pub(crate) const ACTIVATE_RULE: Self = Self(1 << 6);
    pub(crate) const AS_HASTE: Self = Self(1 << 7);
    pub(crate) const RULE: Self = Self(1 << 8);
    /// What `GameState::lands_banned` reads.
    pub(crate) const LANDS_BANNED: Self = Self(1 << 9);
    pub(crate) const LIFE_FLOOR: Self = Self(1 << 10);
    /// What `GameState::cast_forbidden` reads besides `SILENCE`.
    pub(crate) const CAST_LIMIT: Self = Self(1 << 11);
    pub(crate) const SKIP_STEP: Self = Self(1 << 12);
    pub(crate) const NO_LEGEND_RULE: Self = Self(1 << 13);
    pub(crate) const LANDS_UNTARGETABLE: Self = Self(1 << 16);
    pub(crate) const EXILED_NAME: Self = Self(1 << 17);
    pub(crate) const CARD_GRANT: Self = Self(1 << 14);
    pub(crate) const CAST_FREE: Self = Self(1 << 15);

    const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    const fn meets(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    /// The group of `kind`.
    pub(crate) const fn of(kind: PlayerStaticKind) -> Self {
        use PlayerStaticKind as K;
        match kind {
            K::ChosenName(_) => Self::CHOSEN_NAME,
            K::ActivationCost { target: None, .. } => Self::ACTIVATION_COST,
            K::ActivationCost { .. } => Self::TARGET_COST,
            K::OnlyManaLoyalty(_)
            | K::NoLoyaltyAbilities
            | K::CantCastFrom { .. }
            | K::Silence { .. } => Self::SILENCE,
            K::CantPayLifeForCosts | K::CantPayLifeOrSacrifice { .. } => Self::COST_BAN,
            K::ActivateRule { .. } => Self::ACTIVATE_RULE,
            K::ActivateAsHaste => Self::AS_HASTE,
            K::Rule(_) => Self::RULE,
            K::CantPlayLands(_) | K::NoMoreThanYou => Self::LANDS_BANNED,
            K::LifeFloor { .. } | K::LoyaltyFloor => Self::LIFE_FLOOR,
            K::CastLimit(_) | K::OwnTurnTwoSpells | K::AttackersCantCast => Self::CAST_LIMIT,
            K::SkipStep { .. } => Self::SKIP_STEP,
            K::NoLegendRule { .. } | K::NoLegendRuleFor { .. } => Self::NO_LEGEND_RULE,
            K::LandsUntargetableByOpponents => Self::LANDS_UNTARGETABLE,
            K::ExiledName { .. } => Self::EXILED_NAME,
            _ => Self::OTHER,
        }
    }

    const fn of_ability(a: &AbilityDef) -> Self {
        match a {
            AbilityDef::PlayerStatic { kind, .. } => Self::of(*kind),
            AbilityDef::CardGrant(_) => Self::CARD_GRANT,
            AbilityDef::CastFree { .. } => Self::CAST_FREE,
            _ => Self(0),
        }
    }
}

impl GameState {
    /// Whether some static ability of `kinds` could be in force: one printed
    /// on a permanent or emblem (or given by a copy's exception) or granted.
    /// It may have been lost, or its condition may not hold: a `true` only
    /// says to look.
    #[inline]
    pub(crate) fn static_in_play(&self, kinds: StaticKinds) -> bool {
        self.player_static_sources > 0
            && (self.granted_player_statics > 0 || self.static_kinds().meets(kinds))
    }

    fn static_kinds(&self) -> StaticKinds {
        let key = self.cversion + 1;
        let (at, kinds) = self.cache.9.get();
        if at == key {
            #[cfg(debug_assertions)]
            if self.debug_cache_sample() {
                assert_eq!(
                    kinds,
                    self.static_kinds_fresh(),
                    "stale kinds of player statics: a battlefield change did not cbump"
                );
            }
            return kinds;
        }
        let kinds = self.static_kinds_fresh();
        self.cache.9.set((key, kinds));
        kinds
    }

    /// `static_kinds`, scanned now. Lost abilities count, so a layer pass
    /// can ask.
    #[cold]
    #[inline(never)]
    pub(super) fn static_kinds_fresh(&self) -> StaticKinds {
        let mut kinds = StaticKinds::default();
        for &id in self.battlefield.iter().chain(&self.emblems) {
            let o = &self.objects[id];
            if !self.flags_of(o).has_player_static() {
                continue;
            }
            if self.pool.static_player_grants && self.may_grant_player_static(id) {
                return StaticKinds::ALL;
            }
            let except = self
                .excepts(o.except)
                .flat_map(|x| &self.pool.get(x).except_ability_ids);
            for a in self.own_abilities(id).iter().chain(except) {
                kinds = kinds.union(StaticKinds::of_ability(self.pool.ability(*a)));
            }
        }
        kinds
    }
}
