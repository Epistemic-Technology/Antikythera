//! Changing the targets of a spell or ability on the stack, and choosing
//! new ones for it or for a copy of it (CR 115.7, 707.10c). The new targets
//! are chosen one after another but judged as a whole: only the final set
//! has to be legal (CR 115.7e).

use crate::card::TargetSpec;
use crate::decision::{Choice, DecisionKind};
use crate::ids::{ObjId, PlayerId};
use crate::state::{GameState, ObjKind, StackAbility, Target, Zone};

/// How many partial sets of targets are looked at to see whether a new
/// target leaves the others a legal choice. Real spells need a handful; the
/// bound keeps one with many related targets from being searched whole.
const SEARCH_LIMIT: u32 = 20_000;

/// A spell or ability on the stack whose targets are being changed.
pub(super) struct Retarget {
    obj: ObjId,
    controller: PlayerId,
    /// What its targets are judged from: the spell, or an ability's source.
    source: ObjId,
    /// The ability it is, for what its targets have to do with the event
    /// that triggered it.
    ability: Option<StackAbility>,
    specs: Vec<TargetSpec>,
    /// Its targets before any was changed, and which of them were legal.
    before: Vec<Target>,
    was_legal: Vec<bool>,
    /// What each target could be, judged on its own.
    could_be: Vec<Vec<Target>>,
    /// "Change the targets" (CR 115.7a): every one of them, or none.
    all: bool,
}

impl Retarget {
    /// Whether `t` is a legal target in place `i`, judged on its own.
    pub(super) fn allows(&self, i: usize, t: Target) -> bool {
        self.could_be[i].contains(&t)
    }
}

impl GameState {
    /// `obj` on the stack as its targets are about to be changed; `None` if
    /// it has left.
    pub(super) fn retarget(&self, obj: ObjId, all: bool) -> Option<Retarget> {
        let o = self.objects.get(obj).filter(|o| o.zone == Zone::Stack)?;
        let ability = o.ability.filter(|_| o.kind == ObjKind::Ability);
        let source = ability.map_or(obj, |a| a.source);
        // CR 702.47a: a spliced card's targets follow the spell's own.
        let specs = self.splices.iter().find(|sp| sp.spell == obj).map_or_else(
            || crate::state::targets_in(&self.pool, o).to_vec(),
            |sp| sp.targets.clone(),
        );
        // An activated ability's X ("target creature with power X or less").
        let x = ability.and_then(|_| self.x_chosen(obj));
        let could_be = (0..o.targets.len())
            .map(|i| {
                let Some(spec) = crate::card::spec_for(&specs, i) else {
                    return Vec::new();
                };
                let mut legal = self.legal_targets(o.controller, spec, Some(source));
                // CR 115.5: a spell or ability can't target itself.
                legal.retain(|t| {
                    *t != Target::Object(obj)
                        && (x.is_none()
                            || self.is_legal_target_x(o.controller, spec, *t, Some(source), x))
                });
                legal
            })
            .collect();
        let mut change = Retarget {
            obj,
            controller: o.controller,
            source,
            ability,
            specs,
            before: o.targets.to_vec(),
            was_legal: Vec::new(),
            could_be,
            all,
        };
        change.was_legal = self.legal_of(&change, &change.before);
        Some(change)
    }

    /// Which of `targets` are legal beside each other.
    fn legal_of(&self, r: &Retarget, targets: &[Target]) -> Vec<bool> {
        self.targets_legal(
            r.controller,
            &r.specs,
            targets,
            Some(r.source),
            r.ability.and_then(|a| a.trigger_player),
            r.ability.and_then(|a| a.trigger_obj),
            r.ability.map_or(0, |a| a.trigger_amount),
            &|i| self.target_part(r.obj, i),
        )
    }

    /// Whether `targets` may be the final targets of `r`: each new one is
    /// legal, and none left as it was has become illegal (CR 115.7d-e).
    pub(super) fn new_targets_ok(&self, r: &Retarget, targets: &[Target]) -> bool {
        self.legal_of(r, targets)
            .into_iter()
            .enumerate()
            .all(|(i, legal)| {
                legal || targets[i].is_none() || (targets[i] == r.before[i] && !r.was_legal[i])
            })
            && (0..targets.len()).all(|i| self.differs_from_earlier(r, targets, i))
            && self.new_group_ok(r, targets)
    }

    /// CR 115.3: whether target `i` is unlike those before it that belong
    /// to the same "target" word, or that it has to be "another" than. Two
    /// left as they were aren't judged.
    fn differs_from_earlier(&self, r: &Retarget, targets: &[Target], i: usize) -> bool {
        let target = targets[i];
        let Some(spec) = crate::card::spec_for(&r.specs, i).filter(|_| !target.is_none()) else {
            return true;
        };
        let free_targets = self.free_targets_of(r.obj);
        let free = |i: usize| i < 16 && free_targets & (1 << i) != 0;
        let another = self.names_another(spec);
        (self.target_part(r.obj, i)..i).all(|j| {
            targets[j] != target
                || (target == r.before[i] && target == r.before[j])
                || crate::card::spec_for(&r.specs, j).is_none_or(|earlier| {
                    let other_before = matches!(spec, TargetSpec::Many(_))
                        && matches!(earlier, TargetSpec::UpTo(_))
                        && self.names_another(earlier);
                    !another && !other_before && (earlier != spec || (free(i) && free(j)))
                })
        })
    }

    /// What the targets of one "target" word have to be together, if one of
    /// them is new: "from a single graveyard", "with different names",
    /// "with total mana value 3 or less" (CR 601.2c).
    fn new_group_ok(&self, r: &Retarget, targets: &[Target]) -> bool {
        let Some(first) = (0..targets.len()).find(|i| targets[*i] != r.before[*i]) else {
            return true;
        };
        let cards = |spec: TargetSpec, from: usize| -> Vec<&crate::state::GameObject> {
            targets
                .iter()
                .enumerate()
                .skip(from)
                .filter(|(i, t)| !t.is_none() && crate::card::spec_for(&r.specs, *i) == Some(spec))
                .filter_map(|(_, t)| match t {
                    Target::Object(id) => self.objects.get(*id),
                    Target::Player(_) => None,
                })
                .collect()
        };
        (first..targets.len()).all(|i| {
            if targets[i] == r.before[i] || targets[i].is_none() {
                return true;
            }
            let Some(spec) = crate::card::spec_for(&r.specs, i) else {
                return true;
            };
            let free_targets = self.free_targets_of(r.obj);
            if let TargetSpec::GraveyardCard {
                who: crate::card::Who::Any,
                graveyards: false,
                ..
            } = self.pool.base_spec(spec)
                && !(i < 16 && free_targets & (1 << i) != 0)
            {
                let group = cards(spec, self.target_part(r.obj, i));
                if group.windows(2).any(|pair| pair[0].owner != pair[1].owner) {
                    return false;
                }
            }
            let TargetSpec::Many(index) = spec else {
                return true;
            };
            let many = self.pool.many(index);
            let group = cards(spec, 0);
            let different_mana_values = matches!(
                self.pool.base_spec(many.spec),
                TargetSpec::GraveyardCard { filter, .. }
                    if self.pool.filter(filter).status.different_mana_values
            );
            let pairs_ok = !(many.different_names || different_mana_values)
                || group.iter().enumerate().all(|(at, card)| {
                    group[..at].iter().all(|other| {
                        !(many.different_names && self.pool.defs_share_name(card.def, other.def)
                            || different_mana_values
                                && self.mana_value(card) == self.mana_value(other))
                    })
                });
            pairs_ok
                && many.total_mv.is_none_or(|total| {
                    group.iter().map(|card| self.mana_value(card)).sum::<u32>()
                        <= total.eval(self.x_of(r.obj))
                })
                && (!many.each_card_type
                    || crate::card::types_distinct(
                        &group
                            .iter()
                            .map(|card| self.card_types(card))
                            .collect::<Vec<_>>(),
                    ))
                && (!many.each_color
                    || crate::card::colors_distinct(
                        &group
                            .iter()
                            .map(|card| self.pool.get(card.def).colors())
                            .collect::<Vec<_>>(),
                    ))
        })
    }

    /// Whether the targets from `i` on can be left or changed so that,
    /// with those of `targets` before `i`, the final set is legal.
    fn rest_can_follow(
        &self,
        r: &Retarget,
        targets: &mut [Target],
        i: usize,
        budget: &mut u32,
    ) -> bool {
        if i == targets.len() {
            return self.new_targets_ok(r, targets);
        }
        let current = r.before[i];
        // A declined target stays declined: the changes don't change how
        // many there are.
        if current.is_none() {
            return self.rest_can_follow(r, targets, i + 1, budget);
        }
        let keep = (!r.all).then_some(current);
        let others = r.could_be[i].iter().copied().filter(|t| *t != current);
        let mut found = false;
        for t in keep.into_iter().chain(others) {
            if *budget == 0 {
                break;
            }
            *budget -= 1;
            targets[i] = t;
            if self.may_stand(r, targets, i) && self.rest_can_follow(r, targets, i + 1, budget) {
                found = true;
                break;
            }
        }
        targets[i] = current;
        found
    }

    /// Whether target `i` fits those before it, whatever follows.
    fn may_stand(&self, r: &Retarget, targets: &[Target], i: usize) -> bool {
        let t = targets[i];
        self.differs_from_earlier(r, targets, i)
            && ((t == r.before[i] && !r.was_legal[i])
                || crate::card::spec_for(&r.specs, i).is_none_or(|spec| {
                    self.that_player_ok(
                        spec,
                        t,
                        r.ability.and_then(|a| a.trigger_player),
                        &targets[self.target_part(r.obj, i).min(i)..i],
                    )
                }))
    }

    /// CR 115.7a, 115.7d: `chooser` may choose new targets for `obj` on the
    /// stack; those become targeted (CR 115.7). With `all`, "change the
    /// targets", unless every target is changed to another legal one, none
    /// is.
    #[cold]
    #[inline(never)]
    pub(in crate::engine::casting) fn choose_new_targets(
        &mut self,
        obj: ObjId,
        chooser: PlayerId,
        all: bool,
    ) {
        if self.pick_new_targets(obj, chooser, all) {
            self.cbump();
            self.emit_targeted_objects(obj);
        }
    }

    /// `choose_new_targets` without the targets becoming targeted, for a
    /// copy being put onto the stack too (CR 707.10c); whether any changed.
    ///
    /// Each target in turn may stay, or become another legal for it, if the
    /// ones after it can then be left or changed so that the final set is
    /// legal: Arc Trail's two targets can be exchanged (CR 115.7e).
    pub(in crate::engine::casting) fn pick_new_targets(
        &mut self,
        obj: ObjId,
        chooser: PlayerId,
        all: bool,
    ) -> bool {
        let Some(r) = self.retarget(obj, all) else {
            return false;
        };
        let mut targets = r.before.clone();
        for i in 0..targets.len() {
            let current = r.before[i];
            if current.is_none() {
                continue;
            }
            let mut fits = |t: Target| {
                let mut budget = SEARCH_LIMIT;
                targets[i] = t;
                let ok = self.may_stand(&r, &targets, i)
                    && self.rest_can_follow(&r, &mut targets, i + 1, &mut budget);
                targets[i] = current;
                ok
            };
            // With `all`, keeping one keeps them all.
            let mut options: Vec<Choice> = Vec::new();
            if all || fits(current) {
                options.push(Choice::Target(current));
            }
            options.extend(
                r.could_be[i]
                    .iter()
                    .copied()
                    .filter(|t| *t != current && fits(*t))
                    .map(Choice::Target),
            );
            // Nothing to ask if it can only stay as it is; a single target it
            // must change to is still put to them, as when casting.
            let stays = options.iter().all(|c| *c == Choice::Target(current));
            let k = if stays {
                0
            } else {
                self.choose_mid(
                    chooser,
                    DecisionKind::CopyTarget {
                        spell: obj,
                        index: i,
                    },
                    options.clone(),
                )
            };
            if let Some(Choice::Target(t)) = options.get(k) {
                targets[i] = *t;
            }
            // CR 115.7a: unless every target was changed, none is.
            if all && targets[i] == current {
                return false;
            }
        }
        if targets == r.before {
            return false;
        }
        debug_assert!(self.new_targets_ok(&r, &targets), "illegal new targets");
        self.objects[obj].targets = targets.into_iter().collect();
        true
    }
}
