//! Which declarations of attackers are legal (CR 508.1c–d): the restrictions
//! on what each creature may attack and on how many may attack it, and the
//! requirements, of which as many must be obeyed as can be without paying.

use smallvec::{SmallVec, smallvec};

use super::MAX_SET_OPTIONS;
use super::combat::subsets;
use crate::card::Keyword;
use crate::decision::Choice;
use crate::ids::ObjId;
use crate::state::{GameState, Target};

/// Something an attacker may attack.
#[derive(Copy, Clone, PartialEq, Eq)]
struct Pick {
    /// Its position in `AttackRoom::targets`.
    at: usize,
    /// How many requirements attacking it obeys.
    obeys: usize,
    /// The generic mana it costs, and whether it costs nothing at all.
    tax: u32,
    free: bool,
}

struct Candidate {
    id: ObjId,
    picks: SmallVec<[Pick; 4]>,
}

/// The creatures that may attack, and what.
pub(super) struct AttackRoom {
    targets: Vec<Target>,
    /// How many may attack each (Crawlspace, Tomik, Orzhov Lawmage).
    places: Vec<usize>,
    candidates: Vec<Candidate>,
    /// "must attack you or a planeswalker you control with at least one
    /// creature": which targets meet it; none if nothing asks it.
    asked: Vec<bool>,
    /// No requirement and no limit: every declaration is as good.
    plain: bool,
}

/// What `AttackRoom::best` reads of a pick: `None`, not to be chosen.
type Worth<'a> = &'a dyn Fn(&Pick) -> Option<i64>;

fn obeyed(p: &Pick) -> Option<i64> {
    i64::try_from(p.obeys).ok()
}

/// CR 508.1d: no player is required to pay for an attack.
fn obeyed_free(p: &Pick) -> Option<i64> {
    if p.free { obeyed(p) } else { None }
}

/// A point `AttackRoom::best` has come to.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Placed {
    /// The attackers of each target, where that is limited.
    on: SmallVec<[usize; 4]>,
    /// The attackers, as far as their number matters.
    attackers: usize,
    /// Whether one attacks as `AttackRoom::asked` asks.
    met: bool,
    /// Those attacking whose restrictions are about the other attackers.
    fussy: SmallVec<[ObjId; 2]>,
}

/// Attackers asked about: each with what it attacks, if that is settled.
type Settled = (ObjId, Option<Target>);

impl AttackRoom {
    pub(super) fn can_attack(&self, id: ObjId) -> bool {
        self.candidate(id).is_some_and(|c| !c.picks.is_empty())
    }

    fn candidate(&self, id: ObjId) -> Option<&Candidate> {
        self.candidates.iter().find(|c| c.id == id)
    }

    /// The most `settled`, all attacking, are worth in all, with 1 more if
    /// they attack as `asked` asks; `None` if there isn't a place for each.
    fn worth(&self, settled: &[Settled], worth: Worth<'_>) -> Option<i64> {
        if self.asked.is_empty() && self.places.iter().all(|n| *n == usize::MAX) {
            return settled
                .iter()
                .map(|(id, at)| {
                    let picks = self.candidate(*id)?.picks.iter();
                    picks
                        .filter(|p| at.is_none_or(|t| self.targets[p.at] == t))
                        .filter_map(worth)
                        .max()
                })
                .sum();
        }
        self.best(settled, worth, &[], usize::MAX, &[], &|_| true)
    }

    /// `worth` with any of `open`, attacking for free, attacking too, no
    /// more than `most` in all and the whole declaration as `legal` asks.
    /// `fussy` are the creatures `legal` may turn down for the others'
    /// sake. Of many ways to the same state only the best is followed, and
    /// of many states the best few, so the answer may be too low, never too
    /// high.
    fn best(
        &self,
        settled: &[Settled],
        worth: Worth<'_>,
        open: &[ObjId],
        most: usize,
        fussy: &[ObjId],
        legal: &dyn Fn(&[ObjId]) -> bool,
    ) -> Option<i64> {
        const MOST_STATES: usize = 256;
        /// More attackers than any restriction on their number asks for.
        const MANY: usize = 8;
        let start = Placed {
            on: smallvec![0; self.targets.len()],
            attackers: 0,
            met: false,
            fussy: SmallVec::new(),
        };
        // The attackers, each with the one before it.
        let mut made: Vec<(usize, ObjId)> = Vec::new();
        let mut states: Vec<(Placed, i64, usize)> = vec![(start, 0, usize::MAX)];
        let forced = settled.iter().map(|(id, at)| (*id, *at, true));
        for (id, at, must) in forced.chain(open.iter().map(|id| (*id, None, false))) {
            let Some(c) = self.candidate(id) else {
                continue;
            };
            let mut next: Vec<(Placed, i64, usize)> = Vec::new();
            for (state, n, last) in states {
                for p in &c.picks {
                    if at.is_some_and(|t| self.targets[p.at] != t) {
                        continue;
                    }
                    let value = if must { worth(p) } else { obeyed_free(p) };
                    let limit = self.places[p.at];
                    let Some(value) = value.filter(|_| state.on[p.at] < limit) else {
                        continue;
                    };
                    if state.attackers >= most {
                        continue;
                    }
                    let mut s = state.clone();
                    let mut value = n + value;
                    if limit != usize::MAX {
                        s.on[p.at] += 1;
                    }
                    if most != usize::MAX || s.attackers < MANY {
                        s.attackers += 1;
                    }
                    if !s.met && self.asked.get(p.at) == Some(&true) {
                        s.met = true;
                        value += 1;
                    }
                    if fussy.contains(&id) {
                        s.fussy.push(id);
                    }
                    made.push((last, id));
                    next.push((s, value, made.len() - 1));
                }
                if !must {
                    next.push((state, n, last));
                }
            }
            states = keep_best(next, MOST_STATES);
            if states.is_empty() {
                return None;
            }
        }
        states.sort_by_key(|(_, n, _)| std::cmp::Reverse(*n));
        states
            .iter()
            .find(|(_, _, last)| {
                let mut set = Vec::new();
                let mut at = *last;
                while let Some((before, id)) = made.get(at) {
                    set.push(*id);
                    at = *before;
                }
                legal(&set)
            })
            .map(|(_, n, _)| *n)
    }
}

/// Of the ways to each state the best, and of those the best `most`.
fn keep_best(all: Vec<(Placed, i64, usize)>, most: usize) -> Vec<(Placed, i64, usize)> {
    let mut at: std::collections::HashMap<Placed, usize> =
        std::collections::HashMap::with_capacity(all.len());
    let mut out: Vec<(Placed, i64, usize)> = Vec::with_capacity(all.len());
    for s in all {
        if let Some(i) = at.get(&s.0) {
            if s.1 > out[*i].1 {
                out[*i] = s;
            }
        } else {
            at.insert(s.0.clone(), out.len());
            out.push(s);
        }
    }
    if out.len() > most {
        out.sort_by_key(|(_, n, _)| std::cmp::Reverse(*n));
        out.truncate(most);
    }
    out
}

fn unsettled(ids: &[ObjId]) -> Vec<Settled> {
    ids.iter().map(|id| (*id, None)).collect()
}

impl GameState {
    /// What each of `ids` may attack (CR 508.1b-c), and what that obeys and
    /// costs.
    pub(super) fn attack_room(&self, ids: &[ObjId]) -> AttackRoom {
        let defender = self.opponent(self.active_player);
        let mut targets = vec![Target::Player(defender)];
        // `planeswalkers_of` and `attackable_battles`, in one pass.
        let mut battles: SmallVec<[Target; 2]> = SmallVec::new();
        for id in &self.battlefield {
            let Some(c) = self.characteristics(*id) else {
                continue;
            };
            if c.is_planeswalker()
                && !c.has(Keyword::CantBeAttacked)
                && self.objects[*id].controller == defender
            {
                targets.push(Target::Object(*id));
            }
            if c.is_battle() && self.protector(*id) == Some(defender) {
                battles.push(Target::Object(*id));
            }
        }
        targets.extend(battles);
        let places: Vec<usize> = targets
            .iter()
            .map(|t| match t {
                Target::Player(p) => self.attack_player_limit(*p),
                Target::Object(pw) if self.one_attacker_limit(*pw) => 1,
                Target::Object(_) => usize::MAX,
            })
            .collect();
        let asked: Vec<bool> = if self.at_least_one_attacker() {
            targets
                .iter()
                .map(|t| matches!(t, Target::Player(_)) || self.is_planeswalker_target(*t))
                .collect()
        } else {
            Vec::new()
        };
        let candidates: Vec<Candidate> = ids
            .iter()
            .map(|id| Candidate {
                id: *id,
                picks: self.attack_picks(*id, &targets),
            })
            .collect();
        let plain = asked.is_empty()
            && places.iter().all(|n| *n == usize::MAX)
            && candidates
                .iter()
                .all(|c| c.picks.iter().all(|p| p.obeys == 0));
        AttackRoom {
            targets,
            places,
            candidates,
            asked,
            plain,
        }
    }

    fn attack_picks(&self, id: ObjId, targets: &[Target]) -> SmallVec<[Pick; 4]> {
        // Each effect that makes it attack is a requirement, met whatever it
        // attacks unless it says what (CR 508.1d).
        let any = self
            .characteristics(id)
            .map_or(0, |c| c.keywords.instances(Keyword::MustAttack));
        let demands = self.attack_demands_on(id);
        // CR 701.15b: a goaded creature also attacks a player other than
        // the one who goaded it if able.
        let (goaders, again) = if any > 0 || !demands.is_empty() {
            self.goaders(id)
        } else {
            (SmallVec::new(), 0)
        };
        let any = any.saturating_sub(again);
        let costly = self.attack_cost_cards > 0 && !self.attack_costs_of(id).is_empty();
        targets
            .iter()
            .enumerate()
            .filter(|(_, t)| !self.attack_banned(id, **t))
            .map(|(at, t)| {
                let aimed = demands.iter().filter(|d| d.is_none_or(|x| x == *t));
                let by_goad = match t {
                    Target::Player(p) => goaders.iter().filter(|g| *g != p).count(),
                    Target::Object(_) => 0,
                };
                let tax = self.attack_tax(&[(id, *t)]);
                Pick {
                    at,
                    obeys: any + aimed.count() + by_goad,
                    tax,
                    free: !costly && tax == 0 && self.attack_dues(&[(id, *t)]) == (0, 0),
                }
            })
            .collect()
    }

    /// Whether each of `set` has a place and their taxes can be paid there.
    fn attack_places_payable(&self, room: &AttackRoom, set: &[ObjId]) -> bool {
        // Twice each tax: `AttackRoom::asked` may count for 1 more.
        let least = room.worth(&unsettled(set), &|p| Some(-2 * i64::from(p.tax)));
        least.is_some_and(|n| {
            let tax = u32::try_from((1 - n) / 2).unwrap_or(u32::MAX);
            tax == 0 || self.can_pay_generic(self.active_player, tax)
        })
    }

    /// Whether the creatures of `set` may attack with each other.
    fn attack_together(&self, set: &[ObjId]) -> bool {
        self.set_legal(set, false) && !self.attacks_alone_illegally(set)
    }

    /// The legal declarations of attackers from `eligible`.
    pub(super) fn attack_declarations(
        &self,
        room: &AttackRoom,
        eligible: &[ObjId],
    ) -> Vec<Vec<ObjId>> {
        debug_assert!(1usize << eligible.len() <= MAX_SET_OPTIONS);
        let mut all: Vec<Vec<ObjId>> = subsets(eligible)
            .into_iter()
            .filter(|set| {
                self.attack_together(set)
                    && !self.combat.as_ref().is_some_and(|c| c.attack_refused(set))
            })
            .filter(|set| self.attack_set_affordable(set))
            .collect();
        if !room.plain {
            all.retain(|set| self.attack_places_payable(room, set));
        }
        // "If a creature you control attacks, this creature also attacks if
        // able." (Ekundu Cyclops), unless that leaves nothing.
        let along: Vec<bool> = all
            .iter()
            .map(|set| {
                self.linked_attackers(set, eligible).is_empty()
                    && !self.linked_attacker_displaced(set, eligible)
            })
            .collect();
        if along.contains(&true) {
            let mut along = along.into_iter();
            all.retain(|_| along.next().unwrap_or(true));
        }
        if !room.plain {
            let free = |set: &Vec<ObjId>| room.worth(&unsettled(set), &obeyed_free);
            let most = all.iter().filter_map(free).max().unwrap_or(0);
            all.retain(|set| room.worth(&unsettled(set), &obeyed) >= Some(most));
        }
        if all.is_empty() {
            all.push(Vec::new());
        }
        all
    }

    /// The creatures that may join `chosen`, attackers being declared one
    /// at a time, and whether the declaration may stop there.
    pub(super) fn next_attacker_options(
        &self,
        room: &AttackRoom,
        chosen: &[ObjId],
        eligible: &[ObjId],
    ) -> (Vec<Choice>, bool) {
        // "No more than one creature can attack each combat." (Silent
        // Arbiter).
        let most = self.attacker_cap();
        if chosen.len() >= most {
            return (Vec::new(), true);
        }
        let with = |id: ObjId| {
            let mut set = chosen.to_vec();
            set.push(id);
            set
        };
        let linked = self.linked_attackers(chosen, eligible);
        let mut open: Vec<ObjId> = eligible
            .iter()
            .copied()
            // "can only attack alone": not with others.
            .filter(|id| {
                chosen.is_empty()
                    || !(self.attacks_only_alone(*id)
                        || chosen.iter().any(|c| self.attacks_only_alone(*c)))
            })
            .filter(|id| self.attack_rule_sources == 0 || self.attack_set_affordable(&with(*id)))
            .collect();
        let alone = self.attack_together(chosen);
        if room.plain && alone {
            if !linked.is_empty() {
                open = linked;
            }
            return (open.into_iter().map(Choice::AddAttacker).collect(), {
                chosen.is_empty() || self.linked_attackers(chosen, eligible).is_empty()
            });
        }
        let fussy: Vec<ObjId> = eligible
            .iter()
            .chain(chosen)
            .copied()
            .filter(|id| self.attacks_by_the_others(*id))
            .collect();
        let legal = |set: &[ObjId]| self.attack_together(set);
        let can_reach = |set: &[ObjId]| {
            let rest: Vec<ObjId> = eligible
                .iter()
                .copied()
                .filter(|id| !set.contains(id))
                .collect();
            room.best(&unsettled(set), &obeyed, &rest, most, &fussy, &legal)
        };
        let now = room.worth(&unsettled(chosen), &obeyed);
        let goal = can_reach(chosen);
        // Creatures alike (a crowd of tokens) are judged once.
        let mut judged: Vec<(ObjId, bool)> = Vec::new();
        let picks = |id: ObjId| room.candidate(id).map(|c| &c.picks);
        open.retain(|id| {
            let known = judged.iter().find(|(x, _)| {
                picks(*x) == picks(*id) && !fussy.contains(x) && !fussy.contains(id)
            });
            if let Some((_, ok)) = known {
                return *ok;
            }
            let ok = can_reach(&with(*id)).is_some_and(|n| Some(n) >= goal);
            judged.push((*id, ok));
            ok
        });
        let short = now < goal;
        // The creatures that must attack first.
        let gains = |id: &ObjId| room.worth(&unsettled(&with(*id)), &obeyed) > now;
        let first: Vec<ObjId> = if short {
            open.iter().copied().filter(gains).collect()
        } else {
            linked.into_iter().filter(|id| open.contains(id)).collect()
        };
        let done = open.is_empty() || (!short && first.is_empty() && alone);
        if !first.is_empty() {
            open = first;
        }
        (open.into_iter().map(Choice::AddAttacker).collect(), done)
    }

    /// Whether a restriction on `id` is about the other attackers.
    fn attacks_by_the_others(&self, id: ObjId) -> bool {
        self.characteristics(id)
            .is_some_and(|c| c.has(Keyword::CantAttackAlone) || c.has(Keyword::AttacksOnlyAlone))
            || (self.attack_rule_sources > 0
            // "unless at least two other creatures attack".
            && !self.set_legal(&[id], false))
    }

    /// What the first of `remaining` may attack, the rest of them yet to
    /// choose: what leaves each a place and obeys the most requirements.
    pub(super) fn attack_target_options(
        &self,
        chosen: &[(ObjId, Target)],
        remaining: &[ObjId],
    ) -> Vec<Target> {
        let Some((attacker, rest)) = remaining.split_first() else {
            return Vec::new();
        };
        let all: Vec<ObjId> = chosen
            .iter()
            .map(|(id, _)| *id)
            .chain(remaining.iter().copied())
            .collect();
        let room = self.attack_room(&all);
        let Some(c) = room.candidate(*attacker) else {
            return Vec::new();
        };
        let targets = c.picks.iter().map(|p| room.targets[p.at]);
        if room.plain {
            return targets.collect();
        }
        let most = room.best(&[], &obeyed, &all, usize::MAX, &[], &|_| true);
        let judged: Vec<(Target, Option<i64>)> = targets
            .map(|t| {
                let mut settled: Vec<Settled> =
                    chosen.iter().map(|(id, at)| (*id, Some(*at))).collect();
                settled.push((*attacker, Some(t)));
                settled.extend(unsettled(rest));
                (t, room.worth(&settled, &obeyed))
            })
            .collect();
        let as_good = |least: Option<i64>| {
            let good = judged.iter().filter(|(_, n)| n.is_some() && *n >= least);
            good.map(|(t, _)| *t).collect::<Vec<Target>>()
        };
        let best = as_good(most);
        if best.is_empty() { as_good(None) } else { best }
    }
}
