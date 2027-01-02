//! Target legality (CR 115, 601.2c, 608.2b): the legal targets for a spec
//! of a spell or ability, whether a spell or ability has the targets it
//! needs to be cast or put on the stack, and which chosen targets are
//! still legal as it resolves. The test of one object or player against
//! one spec is `GameState::is_legal_target_for` (state.rs).

use super::ways::CostBasis;
use super::{MAX_X_TRIED, Sources};
use crate::card::TargetSpec;
use crate::decision::Choice;
use crate::ids::{ObjId, PlayerId};
use crate::state::{AltCast, GameState, Target, Zone};
use smallvec::SmallVec;

/// CR 608.2b: a spell or ability with targets, all of them now illegal,
/// doesn't resolve. Declined optional targets (`Target::none`) are not
/// targets; with none chosen it resolves.
pub(in crate::engine) fn all_illegal(legal: &[bool], targets: &[Target]) -> bool {
    let mut any = false;
    for (l, t) in legal.iter().zip(targets) {
        if t.is_none() {
            continue;
        }
        if *l {
            return false;
        }
        any = true;
    }
    any
}

/// Where each part of a combined mode after the first begins among its
/// targets (`Mode::split`, `split2`, `more`).
pub(in crate::engine) fn mode_target_starts(m: &crate::card::Mode) -> SmallVec<[usize; 4]> {
    m.split
        .into_iter()
        .chain(m.split2)
        .chain(m.more.iter().copied())
        .map(|(_, t)| usize::from(t))
        .collect()
}

impl GameState {
    /// A modal spell needs some mode to have its targets (CR 601.2b); any
    /// other, its targets (`spell_targets_available`).
    #[inline]
    pub(super) fn way_targets_available(&self, b: &CostBasis) -> bool {
        self.as_spell(Some(b.id), || match b.def.modes() {
            Some(modes) => modes.iter().any(|m| {
                self.targets_available(b.p, &m.targets, Some(b.id))
                    && self.zero_x_fits(b, &m.targets)
            }),
            None => {
                self.spell_targets_available(b)
                    && (b.def.kicked_drops.is_some()
                        || self.zero_x_fits(b, b.def.unkicked_cast_targets()))
            }
        })
    }

    /// X is 0 when the mana cost with it isn't paid (CR 107.3b): whether
    /// each of `specs` held to X (`asks_x`) then has a target for the spell
    /// of `b`. For a cost that asks for X, true.
    pub(super) fn zero_x_fits(&self, b: &CostBasis, specs: &[TargetSpec]) -> bool {
        !b.def.mana_cost.has_x()
            || !b.alt.x_is_zero()
            || b.alt == AltCast::Granted
            || specs
                .iter()
                .all(|s| !self.asks_x(*s) || self.x_fits_from(b.p, *s, b.id, b.id, 0))
    }

    /// Whether `spec` is a target that must be chosen and is held to X
    /// ("target creature with mana value X", "with power X or less").
    pub(in crate::engine) fn asks_x(&self, spec: TargetSpec) -> bool {
        if matches!(spec, TargetSpec::UpTo(_) | TargetSpec::Many(_)) {
            return false;
        }
        match self.pool.base_spec(spec) {
            TargetSpec::Filtered(f)
            | TargetSpec::SpellFiltered(f)
            | TargetSpec::GraveyardCard { filter: f, .. }
            | TargetSpec::ExileCard { filter: f, .. } => {
                let f = self.pool.filter(f);
                f.status.mana_value_x || f.status.bound.is_some_and(|b| b.n == crate::card::Num::X)
            }
            _ => false,
        }
    }

    /// Whether some X the spell of `b`, cast for its mana cost, can be paid
    /// for with has a target for each of its "target" words held to X
    /// (`asks_x`; CR 601.2b-c): with one Plains, March of Otherworldly
    /// Light can't be cast while only a permanent with mana value 4 is
    /// there. `b` itself can be paid for. A cost that depends on the target
    /// or on the mana value is left to the announcement.
    pub(super) fn x_targets_payable(
        &self,
        b: &CostBasis,
        sources: &Sources,
        changers: &[ObjId],
    ) -> bool {
        let def = b.def;
        if !def.mana_cost.has_x() || b.alt != AltCast::None || b.flashback {
            return true;
        }
        let payable = |specs: &[TargetSpec]| {
            let asks: SmallVec<[TargetSpec; 2]> =
                specs.iter().copied().filter(|s| self.asks_x(*s)).collect();
            if asks.is_empty() {
                return true;
            }
            let least = b.x.max(u32::from(def.x_nonzero));
            (least..=MAX_X_TRIED)
                .find(|x| {
                    asks.iter()
                        .all(|s| self.x_fits_from(b.p, *s, b.id, b.id, *x))
                })
                .is_some_and(|x| {
                    x == least
                        || def.target_cost.is_some()
                        || self.pool.target_cost_changes && self.cost_change_sources > 0
                        || self.mana_value_lowers_cost(b.id)
                        || self.basis_payable(&CostBasis { x, ..*b }, sources, changers)
                })
        };
        self.as_spell(Some(b.id), || match def.modes() {
            Some(modes) => modes.iter().any(|m| {
                payable(&m.targets) && self.targets_available(b.p, &m.targets, Some(b.id))
            }),
            None => def.kicked_drops.is_some() || payable(def.unkicked_cast_targets()),
        })
    }

    /// Whether `p` can choose some X for the ability `ab` of the permanent
    /// `id` that it can pay for and that leaves a target for each of its
    /// "target" words held to X (CR 602.2b, 601.2b-c). An X another part of
    /// the cost sets is judged with that part.
    pub(super) fn ability_x_available(
        &self,
        p: PlayerId,
        id: ObjId,
        ab: &crate::card::ActivatedAbility,
    ) -> bool {
        if !ab.targets.iter().any(|s| self.asks_x(*s))
            || ab.cost.sacrifice_sets_x()
            || ab.cost.discard_sets_x()
            || self.target_taxed(ab)
            || ab.is_equip()
            || ab
                .reduction
                .as_ref()
                .is_some_and(|r| r.target.is_some() || r.per_target.is_some())
        {
            return true;
        }
        !self
            .x_options_for(id, p, Some((id, ab)), &ab.targets, (None, None))
            .is_empty()
    }

    /// Whether some object is a legal target for `spec` of `spell` with X
    /// as `x`.
    pub(super) fn x_fits(&self, caster: PlayerId, spec: TargetSpec, spell: ObjId, x: u32) -> bool {
        // An ability's source is the permanent (protection judges it).
        let source = self.objects[spell].ability.map_or(spell, |a| a.source);
        self.x_fits_from(caster, spec, spell, source, x)
    }

    /// `x_fits` for an object `spell` (not itself a target) with source
    /// `source`; before an ability is on the stack, both are its source.
    pub(super) fn x_fits_from(
        &self,
        caster: PlayerId,
        spec: TargetSpec,
        spell: ObjId,
        source: ObjId,
        x: u32,
    ) -> bool {
        let fits = |id: &ObjId| {
            // (A permanent may be a target of its own ability.)
            (*id != spell || self.is_in(*id, Zone::Battlefield))
                && self.is_legal_target_x(caster, spec, Target::Object(*id), Some(source), Some(x))
        };
        if matches!(
            self.pool.base_spec(spec),
            TargetSpec::GraveyardOrExile { .. }
        ) {
            self.players_in_game().any(|p| {
                self.player(p).graveyard.iter().any(fits) || self.player(p).exile.iter().any(fits)
            })
        } else if self.pool.base_spec(spec).is_graveyard() {
            self.players_in_game()
                .any(|p| self.player(p).graveyard.iter().any(fits))
        } else if self.pool.base_spec(spec).is_exile() {
            self.players_in_game()
                .any(|p| self.player(p).exile.iter().any(fits))
        } else if matches!(
            self.pool.base_spec(spec),
            TargetSpec::PermanentOrSuspended(_)
        ) {
            self.battlefield.iter().any(fits)
                || self
                    .players_in_game()
                    .any(|p| self.player(p).exile.iter().any(fits))
        } else if self.pool.base_spec(spec).is_spell() {
            // "counter target spell with mana value X".
            self.stack.iter().any(fits)
        } else {
            self.battlefield.iter().any(fits)
        }
    }

    /// How many targets `spell` may choose for its variable group `i`
    /// (CR 601.2c): X is the spell's; of a divided amount, each target
    /// gets at least one (CR 601.2d). None is a legal choice where the
    /// group allows it (CR 115.6; Vivien, Arkbow Ranger's ruling).
    pub(in crate::engine) fn many_bounds(&self, spell: ObjId, i: u16) -> (usize, usize) {
        self.many_bounds_of(spell, i, self.effects_of(spell), self.x_of(spell))
    }

    /// `many_bounds` with `effects` as `spell`'s and X as `x`.
    pub(super) fn many_bounds_of(
        &self,
        spell: ObjId,
        i: u16,
        effects: &[crate::card::Effect],
        x: u32,
    ) -> (usize, usize) {
        let m = self.pool.many(i);
        // "up to that many target creatures": a triggered ability's event
        // amount (the life gained).
        // "up to X target creatures ..., where X is ...": the card's count,
        // judged as the targets are chosen.
        let eval = |n: crate::card::Num| match n {
            crate::card::Num::ThatMuch => self
                .objects
                .get(spell)
                .and_then(|o| o.ability)
                .map_or(0, |a| a.trigger_amount),
            crate::card::Num::Count(_) => self.objects.get(spell).map_or(0, |o| {
                let source = o.ability.map_or(spell, |a| a.source);
                self.eval_num_of(n, source, o.controller)
            }),
            n => n.eval(x),
        };
        let min = eval(m.min) as usize;
        let mut max = m.max.map_or(usize::MAX, |n| eval(n) as usize);
        if let Some(total) = self.divided_total_of(spell, effects, x) {
            max = max.min(total as usize);
        }
        (min.min(max), max)
    }

    /// Whether a nonmodal spell can be cast `b`'s way for its targets:
    /// those it has
    /// unkicked, or, for a gift whose promise replaces its targets ("If
    /// the gift was promised, instead ... target ...", CR 702.174m), those
    /// it has with the gift promised (an opponent can always be promised
    /// it).
    pub(in crate::engine) fn spell_targets_available(&self, b: &CostBasis) -> bool {
        let (p, def, id) = (b.p, b.def, b.id);
        // A fused split spell: each half's "target" words are its own
        // (CR 115.3).
        if let Some((_, t)) = def.fused {
            let specs = def.cast_targets();
            return self.as_spell(Some(id), || {
                self.plain_targets_in_parts(p, specs, &[usize::from(t)], Some(id))
                    && self.related_targets_available(
                        p,
                        specs,
                        (&[usize::from(t)], 0),
                        Some(id),
                        None,
                    )
            });
        }
        // Separate "target" words that may name one object (CR 115.3):
        // each needs one legal target, the others as usual.
        if def.free_targets != 0 {
            return self.as_spell(Some(id), || {
                self.free_targets_available(p, def.cast_targets(), def.free_targets, Some(id), None)
            });
        }
        self.targets_available(p, def.unkicked_cast_targets(), Some(id))
            || (def.gift.is_some()
                && def.kicked_drops.is_some()
                && self.players_in_game().any(|q| q != p)
                && self.targets_available(p, def.kicked_cast_targets(), Some(id)))
            || (def.teamwork > 0
                && def.kicked_drops.is_some()
                && self.teamwork_tappers(p, def.teamwork).is_some()
                && self.targets_available(p, def.kicked_cast_targets(), Some(id)))
            // "If this spell was kicked, instead counter target spell"
            // (Highly Illogical): kicking is chosen before targets (CR
            // 601.2b-c), so the kicked targets alone make it castable, if
            // the kicker can be paid on top of what this way costs (CR
            // 118.9d: of a free spell, the kicker alone).
            || (def.kicker.is_some()
                && def.kicked_drops.is_some()
                && self.targets_available(p, def.kicked_cast_targets(), Some(id))
                && self.kicker_payable_as(b))
    }

    /// Whether every one of `specs` has a legal target for `p`, for the
    /// spell `source`, on the stack or a card that might be cast. An
    /// ability's are judged by `targets_available_for`.
    pub(in crate::engine) fn targets_available(
        &self,
        p: PlayerId,
        specs: &[TargetSpec],
        source: Option<ObjId>,
    ) -> bool {
        self.as_spell(source, || {
            self.targets_available_for(p, specs, source, None)
        })
    }

    /// The targets of the spell or ability `obj` on the stack that are
    /// "target" words of their own, written alike (`CardDef::free_targets`,
    /// CR 115.3). None for a modal ability, whose modes have the targets.
    pub(in crate::engine) fn free_targets_of(&self, obj: ObjId) -> u16 {
        let o = &self.objects[obj];
        let Some(a) = o.ability else {
            return self.pool.get(o.def).free_targets;
        };
        let ab = self.pool.ability(a.ability);
        if matches!(ab.effects(), [crate::card::Effect::Modes(_)]) {
            0
        } else {
            ab.free_targets()
        }
    }

    /// `targets_available_for` when `free`'s targets are "target" words of
    /// their own (`CardDef::free_targets`; CR 115.3): each of those needs
    /// one legal target, the others as usual.
    pub(in crate::engine) fn free_targets_available(
        &self,
        p: PlayerId,
        specs: &[TargetSpec],
        free: u16,
        source: Option<ObjId>,
        trigger_player: Option<PlayerId>,
    ) -> bool {
        if free == 0 {
            return self.targets_available_for(p, specs, source, trigger_player);
        }
        let free_bits = free;
        let free = |i: usize| i < 16 && free_bits & (1 << i) != 0;
        let rest: SmallVec<[TargetSpec; 4]> = specs
            .iter()
            .enumerate()
            .filter(|(i, _)| !free(*i))
            .map(|(_, s)| *s)
            .collect();
        specs.iter().enumerate().all(|(i, s)| {
            if free(i) {
                self.plain_target_available(p, &[*s], *s, source)
            } else {
                self.plain_target_available(p, &rest, *s, source)
            }
        }) && self.related_targets_available(p, specs, (&[], free_bits), source, trigger_player)
    }

    /// `targets_available_for` for a mode of a modal spell or ability. A
    /// combined mode ("choose two") is several modes' "target" words, and
    /// one object may be chosen for each of them (CR 115.3): only targets
    /// within one part must differ.
    pub(in crate::engine) fn mode_targets_available(
        &self,
        p: PlayerId,
        m: &crate::card::Mode,
        source: Option<ObjId>,
    ) -> bool {
        if m.split.is_none() || m.different_players {
            return self.targets_available_for(p, &m.targets, source, None);
        }
        let starts = mode_target_starts(m);
        self.plain_targets_in_parts(p, &m.targets, &starts, source)
            && self.related_targets_available(p, &m.targets, (&starts, 0), source, None)
    }

    /// `targets_available` for a triggered ability whose triggering player
    /// is `trigger_player` ("target creature that player controls").
    pub(in crate::engine) fn targets_available_for(
        &self,
        p: PlayerId,
        specs: &[TargetSpec],
        source: Option<ObjId>,
        trigger_player: Option<PlayerId>,
    ) -> bool {
        self.plain_targets_in_parts(p, specs, &[], source)
            && self.related_targets_available(p, specs, (&[], 0), source, trigger_player)
    }

    /// The part of `targets_available_for` about how targets relate to one
    /// another: "that player", and "controlled by the same player" and its
    /// like (`relates_to_targets`). `starts` and `free`: which targets may
    /// be one object (`plain_targets_in_parts`, `CardDef::free_targets`).
    fn related_targets_available(
        &self,
        p: PlayerId,
        specs: &[TargetSpec],
        (starts, free): (&[usize], u16),
        source: Option<ObjId>,
        trigger_player: Option<PlayerId>,
    ) -> bool {
        let seg = |j| {
            starts
                .iter()
                .copied()
                .filter(|&b| b <= j)
                .max()
                .unwrap_or(0)
        };
        // "that player": some choice of the targets it relates to leaves
        // one for it.
        specs
            .iter()
            .enumerate()
            .all(|(i, s)| match self.that_player_of(*s) {
                // These restrict groups and counts, not targets.
                None
                | Some(
                    crate::card::ThatPlayer::Acting
                    | crate::card::ThatPlayer::Targets
                    | crate::card::ThatPlayer::Chosen,
                ) => true,
                Some(
                    crate::card::ThatPlayer::Triggering
                    | crate::card::ThatPlayer::TriggeringOrProtects,
                ) => {
                    matches!(s, TargetSpec::UpTo(_))
                        || self
                            .legal_targets(p, *s, source)
                            .into_iter()
                            .any(|t| self.that_player_ok(*s, t, trigger_player, &[]))
                }
                // "target creature that player or that planeswalker's
                // controller controls" (Searing Blaze): the player has to
                // be one that can be targeted, too.
                Some(
                    crate::card::ThatPlayer::ControllerOf(n)
                    | crate::card::ThatPlayer::Target(n)
                    | crate::card::ThatPlayer::TargetOrController { n, .. },
                ) => {
                    if self.may_be_none(*s) {
                        return true;
                    }
                    let Some(first) = specs.get(seg(i) + usize::from(n)) else {
                        return true;
                    };
                    if self.may_be_none(*first) {
                        return true;
                    }
                    self.legal_targets(p, *first, source)
                        .into_iter()
                        .any(|t0| self.related_target_exists(p, specs, i, t0, n, source))
                }
            })
            && (!specs.iter().any(|s| self.relates_to_targets(*s)) || {
                let options: Vec<_> = specs
                    .iter()
                    .map(|s| self.legal_targets(p, *s, source))
                    .collect();
                self.rest_choosable(
                    specs,
                    &options,
                    (&seg, free),
                    trigger_player,
                    &mut SmallVec::new(),
                )
            })
    }

    /// "up to one target ...", "up to five target ...", "X target ...": none
    /// need be chosen.
    fn may_be_none(&self, spec: TargetSpec) -> bool {
        match spec {
            TargetSpec::UpTo(_) => true,
            TargetSpec::Many(i) => !matches!(self.pool.many(i).min, crate::card::Num::N(1..)),
            _ => false,
        }
    }

    /// Whether `spec` is held to the other targets by its filter: "two
    /// target creatures controlled by the same player", "that share a card
    /// type", "attached to that creature" (`GameState::that_player_ok`).
    fn relates_to_targets(&self, spec: TargetSpec) -> bool {
        use crate::card::{AttachedTo, Same, SameOf, SameWhat};
        let (TargetSpec::Filtered(f) | TargetSpec::GraveyardCard { filter: f, .. }) =
            self.pool.base_spec(spec)
        else {
            return false;
        };
        let f = self.pool.filter(f);
        matches!(
            f.same,
            Some(Same {
                of: SameOf::Target(_),
                what: SameWhat::SharesType
                    | SameWhat::SharesPermanentType
                    | SameWhat::SharesCreatureType
                    | SameWhat::SharesNoCreatureType
                    | SameWhat::DifferentController
                    | SameWhat::SameController
                    | SameWhat::PowerAtMost
                    | SameWhat::ManaValueAtMost,
            })
        ) || matches!(f.attached_to, Some(AttachedTo::Target(_)))
    }

    /// Whether `spec` is "another target ...": unlike every target chosen
    /// before it.
    pub(in crate::engine) fn names_another(&self, spec: TargetSpec) -> bool {
        match self.pool.base_spec(spec) {
            TargetSpec::OtherCreature
            | TargetSpec::OtherPermanent
            | TargetSpec::AnyOther
            | TargetSpec::AnyOtherTarget
            | TargetSpec::AnyOtherHost
            | TargetSpec::OtherPermanentOrOpponent
            | TargetSpec::OtherPlayer => true,
            TargetSpec::Filtered(f) => matches!(
                self.pool.filter(f).relation,
                crate::card::Relation::Other | crate::card::Relation::OtherTarget
            ),
            _ => false,
        }
    }

    /// Whether, after the targets `chosen`, one can be chosen for each of
    /// the remaining `specs` out of its `options` so that all relate as
    /// they must (`that_player_ok`; CR 601.2c). `seg` gives where the part
    /// of a target begins within which targets must differ, `free` the
    /// `CardDef::free_targets`. A variable group comes last and holds
    /// nothing up.
    fn rest_choosable(
        &self,
        specs: &[TargetSpec],
        options: &[Vec<Target>],
        (seg, free): (&dyn Fn(usize) -> usize, u16),
        trigger_player: Option<PlayerId>,
        chosen: &mut SmallVec<[Target; 4]>,
    ) -> bool {
        let n = chosen.len();
        let Some(&spec) = specs.get(n) else {
            return true;
        };
        if matches!(spec, TargetSpec::Many(_)) {
            return true;
        }
        let free_target = |i: usize| i < 16 && free & (1 << i) != 0;
        let another = self.names_another(spec);
        let declined = matches!(spec, TargetSpec::UpTo(_)).then(Target::none);
        declined
            .into_iter()
            .chain(options[n].iter().copied())
            .any(|t| {
                let fits = t.is_none()
                    || (!(seg(n)..n).any(|i| {
                        chosen[i] == t
                            && (another
                                || (specs[i] == spec && !(free_target(i) && free_target(n))))
                    }) && self.that_player_ok(spec, t, trigger_player, &chosen[seg(n)..]));
                if !fits {
                    return false;
                }
                chosen.push(t);
                let ok = self.rest_choosable(specs, options, (seg, free), trigger_player, chosen);
                chosen.pop();
                ok
            })
    }

    /// Whether spec `i`, relating to target `n` (of its own part, as its
    /// filter counts them) chosen as `t0`, has a legal target controlled by `t0`'s controller other than `t0` (CR 115.3).
    pub(in crate::engine) fn related_target_exists(
        &self,
        p: PlayerId,
        specs: &[TargetSpec],
        i: usize,
        t0: Target,
        n: u8,
        source: Option<ObjId>,
    ) -> bool {
        let mut chosen = vec![Target::Player(p); usize::from(n) + 1];
        chosen[usize::from(n)] = t0;
        self.legal_targets(p, specs[i], source)
            .into_iter()
            .any(|t| t != t0 && self.that_player_ok(specs[i], t, None, &chosen))
    }

    /// The player who chooses the target `spec` of `spell`, `caster`'s:
    /// `caster`, or another for "target creature of an opponent's choice
    /// they control" (Evangelize; CR 601.7).
    pub(in crate::engine) fn target_chooser(
        &self,
        spell: ObjId,
        spec: TargetSpec,
        caster: PlayerId,
    ) -> PlayerId {
        use crate::card::TargetChooser;
        let trigger = self.objects[spell].ability;
        let base = self.pool.base_spec(spec);
        let by = match base {
            // "any target of an opponent's choice" (Karplusan Minotaur).
            TargetSpec::AnyOpponentChooses => return self.next_player_in_game(caster),
            // "any target of their choice" (Pandemonium).
            TargetSpec::AnyTheirChoice => {
                return trigger
                    .and_then(|a| a.trigger_obj)
                    .and_then(|t| {
                        self.objects
                            .get(t)
                            .filter(|o| o.zone == Zone::Battlefield)
                            .or_else(|| self.lki.get(&t).map(|l| &l.object))
                            .map(|o| o.controller)
                    })
                    .unwrap_or(caster);
            }
            TargetSpec::Filtered(f) | TargetSpec::GraveyardCard { filter: f, .. } => {
                self.pool.filter(f).chooser
            }
            _ => None,
        };
        match by {
            None | Some(TargetChooser::You) => caster,
            Some(TargetChooser::Opponent) => self.next_player_in_game(caster),
            Some(TargetChooser::ThatPlayer) => {
                trigger.and_then(|a| a.trigger_player).unwrap_or(caster)
            }
            Some(TargetChooser::DefendingPlayer) => {
                self.defending_player(None, trigger.map(|a| a.source))
            }
            Some(TargetChooser::TriggeringController | TargetChooser::TriggeringControllersFoe) => {
                trigger
                    .and_then(|a| a.trigger_obj)
                    .and_then(|t| {
                        self.objects
                            .get(t)
                            .or_else(|| self.lki.get(&t).map(|l| &l.object))
                            .map(|o| o.controller)
                    })
                    .unwrap_or(caster)
            }
        }
    }

    /// The Flagbearer rule (`PlayerStaticKind::Flagbearer`): while no
    /// target chosen so far is a Flagbearer, the last target that could be
    /// one must be one if a Flagbearer is among `options` (an earlier one
    /// is left free, since a later one can still satisfy the rule; a
    /// variable group counts as one target). Returns whether `options` was
    /// narrowed, so declining is no longer offered.
    pub(in crate::engine) fn force_flagbearer(
        &self,
        spell: ObjId,
        specs: &[TargetSpec],
        next: usize,
        caster: PlayerId,
        source: Option<ObjId>,
        options: &mut Vec<Choice>,
    ) -> bool {
        let Some(fb) = self.pool.subtype_lookup("Flagbearer") else {
            return false;
        };
        let is_fb = |id: ObjId| {
            self.objects
                .get(id)
                .is_some_and(|o| o.zone == Zone::Battlefield)
                && self.characteristics(id).is_some_and(|c| c.has_subtype(fb))
        };
        let offered = |c: &Choice| matches!(c, Choice::Target(Target::Object(id)) if is_fb(*id));
        if !options.iter().any(offered)
            || self.objects[spell]
                .targets
                .iter()
                .any(|t| matches!(t, Target::Object(id) if is_fb(*id)))
        {
            return false;
        }
        // A later target counts only if the same player chooses it.
        let chooser = self.target_chooser(spell, specs[next], caster);
        let later = specs.iter().skip(next + 1).any(|spec| {
            self.target_chooser(spell, *spec, caster) == chooser
                && self.battlefield.iter().any(|id| {
                    is_fb(*id)
                        && self.is_legal_target_for(caster, *spec, Target::Object(*id), source)
                })
        });
        if later {
            return false;
        }
        options.retain(offered);
        true
    }

    /// Target options for `spec` of stack object `spell` held to "that
    /// player" (`ObjFilter::that_player`): a target controlled by the
    /// triggering player or an earlier target's controller, and a target a
    /// later one relates to only if it leaves that one a choice ("Target
    /// creature an opponent controls deals damage ... to another target
    /// creature that player controls", CR 601.2c).
    pub(in crate::engine) fn retain_that_player(
        &self,
        spell: ObjId,
        specs: &[TargetSpec],
        spec: TargetSpec,
        seg: &dyn Fn(usize) -> usize,
        options: &mut Vec<Choice>,
    ) {
        let o = &self.objects[spell];
        let index = o.targets.len();
        // A filter counts the targets of its own mode or spliced card.
        let own = &o.targets[seg(index).min(index)..];
        let trigger_player = o.ability.and_then(|a| a.trigger_player);
        if self.relates_to_targets(spec) || self.that_player_of(spec).is_some() {
            options.retain(|c| match c {
                Choice::Target(t) => self.that_player_ok(spec, *t, trigger_player, own),
                _ => true,
            });
        }
        // "with lesser mana value", "other than that creature": against
        // the triggering object.
        // A bound read from the triggering event's amount is judged
        // here too (`count_reads_trigger`).
        if let Some(a) = o.ability {
            options.retain(|c| match c {
                Choice::Target(t) => {
                    self.trigger_rel_ok(spec, *t, a.trigger_obj, Some(a.source), a.trigger_amount)
                }
                _ => true,
            });
        }
        let source = Some(o.ability.map_or(spell, |a| a.source));
        // "two target creatures controlled by the same player": the first
        // is one that leaves a legal second.
        if !matches!(spec, TargetSpec::Many(_))
            && specs
                .iter()
                .skip(index + 1)
                .any(|s| self.relates_to_targets(*s))
        {
            let rest: Vec<_> = specs
                .iter()
                .enumerate()
                .map(|(i, s)| {
                    if i > index {
                        self.legal_targets(o.controller, *s, source)
                    } else {
                        Vec::new()
                    }
                })
                .collect();
            let free = self.free_targets_of(spell);
            let mut chosen: SmallVec<[Target; 4]> = o.targets.iter().copied().collect();
            options.retain(|c| match c {
                Choice::Target(t) => {
                    chosen.push(*t);
                    let ok =
                        self.rest_choosable(specs, &rest, (seg, free), trigger_player, &mut chosen);
                    chosen.pop();
                    ok
                }
                _ => true,
            });
        }
        let related: SmallVec<[(usize, u8); 2]> = (index + 1..specs.len())
            .filter_map(|i| match self.that_player_of(specs[i]) {
                // "... and deals 1 damage to target creature that player or
                // that planeswalker's controller controls" (Searing Blaze):
                // a player who controls none isn't a choice either.
                Some(
                    crate::card::ThatPlayer::ControllerOf(n)
                    | crate::card::ThatPlayer::Target(n)
                    | crate::card::ThatPlayer::TargetOrController { n, .. },
                ) if seg(i) + usize::from(n) == index => Some((i, n)),
                _ => None,
            })
            .collect();
        if related.is_empty() {
            return;
        }
        options.retain(|c| match c {
            Choice::Target(t) => related.iter().all(|(i, n)| {
                self.may_be_none(specs[*i])
                    || self.related_target_exists(o.controller, specs, *i, *t, *n, source)
            }),
            _ => true,
        });
    }

    /// The "that player" relation of a target spec's filter, if any.
    pub(in crate::engine) fn that_player_of(
        &self,
        spec: TargetSpec,
    ) -> Option<crate::card::ThatPlayer> {
        match self.pool.base_spec(spec) {
            TargetSpec::Filtered(f) | TargetSpec::GraveyardCard { filter: f, .. } => {
                self.pool.filter(f).that_player
            }
            _ => None,
        }
    }

    /// `starts`: where each part of a combined mode after the first begins
    /// (targets of different parts may be the same object).
    fn plain_targets_in_parts(
        &self,
        p: PlayerId,
        all: &[TargetSpec],
        starts: &[usize],
        source: Option<ObjId>,
    ) -> bool {
        all.iter().enumerate().all(|(i, s)| {
            let lo = starts
                .iter()
                .copied()
                .filter(|&b| b <= i)
                .max()
                .unwrap_or(0);
            let hi = starts
                .iter()
                .copied()
                .filter(|&b| b > i)
                .min()
                .unwrap_or(all.len());
            self.plain_target_available(p, &all[lo..hi.max(lo)], *s, source)
        })
    }

    /// Whether `s`, one of `specs`, has enough legal targets: CR 115.3,
    /// "two target lands" needs two different lands.
    fn plain_target_available(
        &self,
        p: PlayerId,
        specs: &[TargetSpec],
        s: TargetSpec,
        source: Option<ObjId>,
    ) -> bool {
        match s {
            TargetSpec::UpTo(_) => true,
            // "One or two target creatures" needs one; X can be 0.
            TargetSpec::Many(i) => match self.pool.many(i).min {
                crate::card::Num::N(n) => self.has_legal_targets(p, s, source, n as usize),
                _ => true,
            },
            // "Move all counters from target creature onto another target
            // creature": the other target is a different creature too.
            TargetSpec::OtherCreature
            | TargetSpec::OtherPermanent
            | TargetSpec::AnyOther
            | TargetSpec::AnyOtherHost => {
                let base = match s {
                    TargetSpec::OtherCreature => TargetSpec::Creature,
                    TargetSpec::AnyOther | TargetSpec::AnyOtherHost => TargetSpec::Any,
                    _ => TargetSpec::Permanent,
                };
                let need = specs.iter().filter(|x| **x == s || **x == base).count();
                self.has_legal_targets(p, s, source, need)
            }
            _ => {
                let need = specs.iter().filter(|x| **x == s).count();
                self.has_legal_targets(p, s, source, need)
                    && (specs.len() < 2
                        || !self.names_another(s)
                        || self.distinct_targets_available(p, specs, source))
            }
        }
    }

    /// Whether `s` is "another target ..." after a first target, which the
    /// source may be.
    pub(super) fn other_than_targets(&self, s: TargetSpec) -> bool {
        match s {
            TargetSpec::AnyOtherTarget => true,
            TargetSpec::Filtered(f) => {
                self.pool.filter(f).relation == crate::card::Relation::OtherTarget
            }
            _ => false,
        }
    }

    /// Whether the mandatory targets of `specs`, among them an "another
    /// target ..." (`names_another`), can all be chosen: that one is
    /// unlike every other target, and equal specs differ (CR 115.3, 601.2c).
    fn distinct_targets_available(
        &self,
        p: PlayerId,
        specs: &[TargetSpec],
        source: Option<ObjId>,
    ) -> bool {
        fn choose(
            wanted: &[(TargetSpec, bool, Vec<Target>)],
            chosen: &mut SmallVec<[Target; 4]>,
        ) -> bool {
            let n = chosen.len();
            let Some((spec, other, options)) = wanted.get(n) else {
                return true;
            };
            options.iter().any(|t| {
                if (0..n).any(|i| chosen[i] == *t && (*other || wanted[i].0 == *spec)) {
                    return false;
                }
                chosen.push(*t);
                let ok = choose(wanted, chosen);
                chosen.pop();
                ok
            })
        }
        let mandatory = |s: &&TargetSpec| !matches!(s, TargetSpec::UpTo(_) | TargetSpec::Many(_));
        // As many options as there are targets always leave one free.
        let enough = specs.iter().filter(mandatory).count();
        let wanted: Vec<(TargetSpec, bool, Vec<Target>)> = specs
            .iter()
            .filter(mandatory)
            .map(|s| {
                let mut options = Vec::new();
                self.visit_legal_targets(p, *s, source, |t| {
                    options.push(t);
                    options.len() < enough
                });
                (*s, self.names_another(*s), options)
            })
            .collect();
        choose(&wanted, &mut SmallVec::new())
    }

    /// Legal targets for `spec` chosen by `caster`, for a spell or an
    /// ability of `source`.
    pub(in crate::engine) fn legal_targets(
        &self,
        caster: PlayerId,
        spec: TargetSpec,
        source: Option<ObjId>,
    ) -> Vec<Target> {
        let mut out = Vec::new();
        self.visit_legal_targets(caster, spec, source, |t| {
            out.push(t);
            true
        });
        out
    }

    /// Whether `spec` has at least `n` legal targets (`legal_targets`
    /// without collecting them, stopping at the `n`th): asked for every
    /// castable card at every priority.
    fn has_legal_targets(
        &self,
        caster: PlayerId,
        spec: TargetSpec,
        source: Option<ObjId>,
        n: usize,
    ) -> bool {
        let mut found = 0;
        n == 0
            || !self.visit_legal_targets(caster, spec, source, |_| {
                found += 1;
                found < n
            })
    }

    /// Call `f` with each legal target of `legal_targets`, in its order,
    /// while `f` returns true; false if `f` stopped the walk.
    fn visit_legal_targets(
        &self,
        caster: PlayerId,
        spec: TargetSpec,
        source: Option<ObjId>,
        mut f: impl FnMut(Target) -> bool,
    ) -> bool {
        let spec = self.pool.base_spec(spec);
        // A spell cast from a graveyard is on the stack by the time it
        // targets (CR 601.2a, 601.2c); the source of an ability is still
        // there, and may be its target (Genesis; CR 115.1).
        let casting = source.filter(|s| {
            matches!(self.casting_face.get(), Some((card, _)) if card == *s)
                || self.objects.get(*s).is_some_and(|o| {
                    let d = self.pool.get(o.def);
                    d.is_instant() || d.is_sorcery()
                })
        });
        if spec.is_graveyard() {
            for p in self.players_in_game() {
                for id in &self.player(p).graveyard {
                    let t = Target::Object(*id);
                    if Some(*id) != casting
                        && self.is_legal_target_for(caster, spec, t, source)
                        && !f(t)
                    {
                        return false;
                    }
                }
            }
            return true;
        }
        // "target creature on the battlefield or creature card in a
        // graveyard": the graveyards, then the permanents; "target ...
        // card from your graveyard or exiled card ...": the graveyards,
        // then exile.
        if matches!(
            spec,
            TargetSpec::PermanentOrGraveyard(_)
                | TargetSpec::GraveyardOrExile { .. }
                | TargetSpec::SpellNonlandOrGraveyard
        ) {
            for p in self.players_in_game() {
                for id in &self.player(p).graveyard {
                    let t = Target::Object(*id);
                    if Some(*id) != casting
                        && self.is_legal_target_for(caster, spec, t, source)
                        && !f(t)
                    {
                        return false;
                    }
                }
            }
        }
        if spec.is_exile()
            || matches!(
                spec,
                TargetSpec::PermanentOrSuspended(_) | TargetSpec::GraveyardOrExile { .. }
            )
        {
            for p in self.players_in_game() {
                for id in &self.player(p).exile {
                    let t = Target::Object(*id);
                    if self.is_legal_target_for(caster, spec, t, source) && !f(t) {
                        return false;
                    }
                }
            }
            // "target permanent or suspended card": the permanents too.
            if spec.is_exile() || matches!(spec, TargetSpec::GraveyardOrExile { .. }) {
                return true;
            }
        }
        if spec.is_spell()
            || matches!(
                spec,
                TargetSpec::SpellOr(_) | TargetSpec::SpellNonlandOrGraveyard
            )
        {
            for id in &self.stack {
                let t = Target::Object(*id);
                if Some(*id) != source && self.is_legal_target_for(caster, spec, t, source) && !f(t)
                {
                    return false;
                }
            }
            if spec.is_spell() {
                return true;
            }
        }
        for id in &self.battlefield {
            let t = Target::Object(*id);
            if self.is_legal_target_for(caster, spec, t, source) && !f(t) {
                return false;
            }
        }
        for p in self.players_in_game() {
            let t = Target::Player(p);
            if self.is_legal_target_for(caster, spec, t, source) && !f(t) {
                return false;
            }
        }
        true
    }

    /// "Two target creatures that share a creature type": the relation is
    /// between the targets, so the first (`i`) becomes illegal with the
    /// second once it no longer holds ("... doesn't resolve for having no
    /// legal targets", Rivals' Duel's ruling; CR 608.2b). The second's own
    /// check is `that_player_ok`'s.
    fn still_shares(&self, i: usize, specs: &[TargetSpec], targets: &[Target]) -> bool {
        use crate::card::{SameOf, SameWhat};
        targets.iter().enumerate().skip(i + 1).all(|(j, t)| {
            let Some(spec) = crate::card::spec_for(specs, j) else {
                return true;
            };
            let related = match self.pool.base_spec(spec) {
                TargetSpec::Filtered(f) | TargetSpec::GraveyardCard { filter: f, .. } => {
                    let f = self.pool.filter(f);
                    f.same.is_some_and(|s| {
                        matches!(s.of, SameOf::Target(n) if usize::from(n) == i)
                            && matches!(
                                s.what,
                                SameWhat::SharesCreatureType
                                    | SameWhat::SharesNoCreatureType
                                    | SameWhat::SharesType
                                    | SameWhat::SharesPermanentType
                            )
                    })
                }
                _ => false,
            };
            !related || t.is_none() || self.that_player_ok(spec, *t, None, targets)
        })
    }

    /// Per chosen target, whether it is still legal for its spec (CR
    /// 608.2b); a variable group's spec covers the rest of the list.
    /// `part` gives where the part of a target begins (`target_part`): a
    /// filter that relates to other targets counts those of its own part.
    #[allow(clippy::too_many_arguments)] // the triggering event's parts
    pub(in crate::engine) fn targets_legal(
        &self,
        controller: PlayerId,
        specs: &[TargetSpec],
        targets: &[Target],
        source: Option<ObjId>,
        trigger_player: Option<PlayerId>,
        trigger_obj: Option<ObjId>,
        trigger_amount: u32,
        part: &dyn Fn(usize) -> usize,
    ) -> Vec<bool> {
        let mut legal: Vec<bool> = targets
            .iter()
            .enumerate()
            .map_while(|(i, t)| {
                crate::card::spec_for(specs, i).map(|spec| {
                    let lo = part(i).min(i);
                    let hi = (i..targets.len())
                        .find(|j| part(*j) > i)
                        .unwrap_or(targets.len());
                    let own = &targets[lo..hi];
                    !t.is_none()
                        && self.is_legal_target_for(controller, spec, *t, source)
                        && self.that_player_ok(spec, *t, trigger_player, own)
                        && self.still_shares(i - lo, &specs[lo.min(specs.len())..], own)
                        && self.trigger_rel_ok(spec, *t, trigger_obj, source, trigger_amount)
                })
            })
            .collect();
        // "with total power 10 or less" once it no longer holds: every one
        // of the group is illegal (Nethroi's ruling).
        if let Some(TargetSpec::Many(m)) = specs.last()
            && let Some(total) = self.pool.many(*m).total_power
        {
            let lo = specs.len() - 1;
            let sum: i64 = targets.iter().skip(lo).map(|t| self.target_power(*t)).sum();
            if sum > i64::from(total.eval(0)) {
                for l in legal.iter_mut().skip(lo) {
                    *l = false;
                }
            }
        }
        legal
    }

    /// The power of a target as it is where it is; 0 for a player or an
    /// object gone.
    pub(in crate::engine) fn target_power(&self, t: Target) -> i64 {
        match t {
            Target::Object(id) => self
                .objects
                .get(id)
                .map_or(0, |o| i64::from(self.zone_characteristics(id, o).power)),
            Target::Player(_) => 0,
        }
    }
}
