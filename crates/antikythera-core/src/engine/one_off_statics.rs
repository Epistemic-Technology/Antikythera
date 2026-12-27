//! What the static abilities of `card/one_off.rs` do
//! (`PlayerStaticKind::OneOff`). Each is asked for only with one of them in
//! the game (`PoolCaps::one_off_statics`).

use crate::card::{
    AbilityDef, Affects, CounterKind, Num, ObjFilter, OneOffStatic, PlayerStaticKind, Replacement,
    ReplacementAbility, Replaces, TypeSet, Who,
};
use crate::ids::{ObjId, PlayerId, Timestamp};
use crate::state::{DamageAssignment, Duration, GameState, ReplacementEffect, Target};

impl GameState {
    /// The permanents with the static ability `s` in force, each with its
    /// controller.
    fn one_offs_in_force(&self, s: OneOffStatic) -> Vec<(PlayerId, ObjId)> {
        if self.player_static_sources == 0 {
            return Vec::new();
        }
        self.player_statics_of()
            .filter(|(_, kind, _)| *kind == PlayerStaticKind::OneOff(s))
            .map(|(p, _, source)| (p, source))
            .collect()
    }

    /// "If a spell or ability you control would counter a spell, instead
    /// exile that spell ..." (Guile): the permanent, if `p` has one. Several
    /// do no more than one: once exiled, the spell isn't being countered.
    #[cold]
    pub(super) fn countering_exiles(&self, p: PlayerId) -> Option<ObjId> {
        self.one_offs_in_force(OneOffStatic::CounteringExiles)
            .into_iter()
            .find(|(who, _)| *who == p)
            .map(|(_, source)| source)
    }

    /// "The chosen player reveals each card they draw." (Booby Trap).
    #[cold]
    pub(super) fn reveals_every_draw(&self, p: PlayerId) -> bool {
        self.one_offs_in_force(OneOffStatic::ChosenRevealsDraws)
            .into_iter()
            .any(|(_, source)| self.objects[source].chosen.player() == Some(p))
    }

    /// The card whose cycling ability is resolving, as the object it was in
    /// the hand, and its card types (CR 702.29a). Whoever controls the
    /// ability: with its draw replaced by another player's (Plagiarize), it
    /// causes that player to draw (CR 614.6).
    #[cold]
    pub(super) fn resolving_cycled_card(&self) -> Option<(ObjId, TypeSet)> {
        self.this_way.as_ref()?;
        let o = self.objects.get(*self.stack.last()?)?;
        let a = o.ability?;
        let cycling = matches!(self.pool.ability(a.ability), AbilityDef::Activated(x) if x.cycling);
        if !cycling {
            return None;
        }
        let types = match self.lki.get(&a.source) {
            Some(l) => l.characteristics.types,
            None => self.pool.get(self.objects.get(a.source)?.def).types,
        };
        Some((a.source, types))
    }

    /// "If a creature would deal combat damage to you and/or one or more
    /// creatures you control, prevent X of that damage" (Cover of Winter):
    /// for the combat damage about to be dealt at once, a shield for each
    /// creature dealing some of it, over all it deals them. Which of it is
    /// prevented is the player's choice (its ruling; `shield_takes`). The
    /// shields' timestamps: they go once the damage is dealt.
    #[cold]
    #[inline(never)]
    pub(super) fn raise_combat_shields(&mut self, assigned: &[DamageAssignment]) -> Vec<Timestamp> {
        let mut raised = Vec::new();
        for (p, cover) in self.one_offs_in_force(OneOffStatic::CombatShieldPerAge) {
            let x = self.objects[cover].counters(CounterKind::Age);
            if x == 0 {
                continue;
            }
            let mut creatures: Vec<ObjId> = Vec::new();
            for d in assigned {
                let hits = match d.target {
                    Target::Player(q) => q == p,
                    Target::Object(id) => {
                        self.objects.get(id).is_some_and(|o| o.controller == p)
                            && self.characteristics(id).is_some_and(|c| c.is_creature())
                    }
                };
                if hits && !creatures.contains(&d.source) {
                    creatures.push(d.source);
                }
            }
            for creature in creatures {
                let timestamp = self.tick();
                raised.push(timestamp);
                let mine = ObjFilter {
                    who: Some(Who::You),
                    ..ObjFilter::creatures()
                };
                self.replacements.push(ReplacementEffect {
                    next_batch: false,
                    used_in: None,
                    source: Some(cover),
                    def: self.objects[cover].def,
                    controller: p,
                    timestamp,
                    duration: Duration::UntilEndOfTurn,
                    ability: ReplacementAbility {
                        replaces: Replaces::Damage {
                            from: Some(Affects::Chosen(ObjFilter::creatures())),
                            to: Affects::YouAnd(mine),
                            combat: Some(true),
                        },
                        replacement: Replacement::PreventNext(Num::N(x)),
                        then: Vec::new(),
                        condition: None,
                        joined: false,
                        may: false,
                    },
                    target: None,
                    remaining: x,
                    chosen: Some(creature),
                    redirect: None,
                    then_targets: Vec::new(),
                });
            }
        }
        raised
    }

    /// For `may_need_mid_decision`: whether one of these may ask as
    /// `action` is applied: what Guile exiles as a spell or ability
    /// resolves may be played, and Cover of Winter's prevention is divided
    /// as combat damage is dealt.
    #[cold]
    #[inline(never)]
    pub(crate) fn one_off_static_may_ask(&self, action: Option<&crate::decision::Choice>) -> bool {
        let resolves = !self.stack.is_empty() && !self.stack_stays(action);
        (resolves || self.combat.is_some())
            && self.player_static_in_play(|k| match k {
                PlayerStaticKind::OneOff(OneOffStatic::CounteringExiles) => resolves,
                PlayerStaticKind::OneOff(OneOffStatic::CombatShieldPerAge) => self.combat.is_some(),
                _ => false,
            })
    }
}
