//! Paying a mana cost by hand (CR 601.2g-h, 602.2b): the player chooses
//! the permanents to tap, the mana abilities to activate and the mana to
//! spend. Off unless asked for (`Engine::set_pay_by_hand`,
//! `GameState::pay_asks`); without it, and from the moment the player
//! answers "the engine pays the rest", payment is the canonical one
//! (`payment.rs`).
//!
//! The payment is put to the player a step at a time
//! (`DecisionKind::PayMana`), each step one that leaves the rest payable:
//!
//! - tap a permanent for one mana, which pays one symbol at once
//!   (`Choice::TapForMana`), also for convoke, improvise and waterbend;
//! - spend a mana that is in the pool on one symbol (`Choice::SpendMana`);
//! - activate any other mana ability (`Choice::ActivateForMana`), whose
//!   mana goes into the pool.
//!
//! What an activation makes, and whether the cost can still be paid after
//! it, is found by carrying it out on a copy of the state (`outcomes`), so
//! an ability the automatic planner knows nothing of can be used too.

use std::fmt::Write as _;

use smallvec::SmallVec;

use super::payment::{Barred, LazySources, Sources, Spend, act_unit, pool_unit_id};
use super::{cost_spend, payment_plan_from, pool_unit_index, without};
use crate::card::{AbilityDef, Cost, CounterKind, ObjFilter, SpendWays};
use crate::decision::{Choice, ChoiceId, Decision, DecisionKind, ManaActivation, mana_symbol};
use crate::ids::{ObjId, PlayerId};
use crate::mana::{Color, Mana, ManaPool, ManaRequirement};
use crate::state::{Flow, GameState, MadeBy, MidDecision, ObjKind, RestrictedMana, Zone};

/// The ways left to pay a cost: the mana still to pay and the life that
/// goes with it, one for each way of paying its hybrid and Phyrexian
/// symbols (`ManaRequirement::expansions`) that the mana spent so far fits.
type Ways = SmallVec<[(ManaRequirement, u32); 8]>;

/// Most copies of the state made to find out what one ability can do.
const MAX_OUTCOMES: usize = 64;

/// Most steps one payment is asked for: an ability that costs as much mana
/// as it makes could otherwise be activated for ever.
const MAX_STEPS: usize = 250;

/// One mana of each kind a pool holds.
static KINDS: [Mana; 6] = [
    Mana::Colored(Color::White),
    Mana::Colored(Color::Blue),
    Mana::Colored(Color::Black),
    Mana::Colored(Color::Red),
    Mana::Colored(Color::Green),
    Mana::Colorless,
];

/// A cost being paid: by whom, what is left of it, and the sources that
/// may pay it.
#[derive(Clone)]
struct Bill {
    p: PlayerId,
    ways: Ways,
    sources: Sources,
}

/// One step of a payment.
#[derive(Clone)]
enum Step {
    /// Tap this source for this mana.
    Tap(ObjId, Mana),
    /// Spend this mana from the pool.
    Spend(Mana),
    /// Spend this unit of `GameState::restricted_pool`.
    Unit(usize, Mana),
    /// Activate a mana ability (a `Choice::Activate`).
    Activate(Choice),
}

/// What carrying out a step came to: the answers to the questions it
/// asked, the mana it added to the pool, and those answers in words.
struct Outcome {
    answers: Vec<ChoiceId>,
    made: [u8; 6],
    words: Vec<String>,
}

/// An option of a payment decision.
struct Offer {
    step: Step,
    answers: Vec<ChoiceId>,
    choice: Choice,
    label: String,
}

fn kind_index(m: Mana) -> usize {
    match m {
        Mana::Colored(c) => c as usize,
        _ => 5,
    }
}

fn count_of(pool: &ManaPool, m: Mana) -> u32 {
    match m {
        Mana::Colored(c) => pool.colored[c as usize],
        _ => pool.colorless,
    }
}

fn less_one(pool: &ManaPool, m: Mana) -> ManaPool {
    let mut left = *pool;
    match m {
        Mana::Colored(c) => {
            left.colored[c as usize] = left.colored[c as usize].saturating_sub(1);
        }
        _ => left.colorless = left.colorless.saturating_sub(1),
    }
    left
}

/// `{G}{G}{C}` for mana by kind.
fn mana_text(made: [u8; 6]) -> String {
    let mut out = String::new();
    for (n, k) in made.iter().zip(KINDS) {
        for _ in 0..*n {
            out.push_str(mana_symbol(k));
        }
    }
    out
}

/// A plain cost in symbols: `{2}{G}`.
fn cost_text(r: &ManaRequirement, life: u32) -> String {
    let mut out = String::new();
    if r.generic > 0 || (r.total() == 0 && life == 0) {
        out = format!("{{{}}}", r.generic);
    }
    for _ in 0..r.snow {
        out.push_str("{S}");
    }
    for _ in 0..r.colorless {
        out.push_str("{C}");
    }
    for c in Color::ALL {
        for _ in 0..r.colored[c as usize] {
            out.push_str(mana_symbol(Mana::Colored(c)));
        }
    }
    if life > 0 {
        if !out.is_empty() {
            out.push_str(" and ");
        }
        let _ = write!(out, "{life} life");
    }
    out
}

/// What is left to pay once one `m` has been spent: on a symbol of its own
/// kind if there is one, else on generic mana. `snow`: a snow source made
/// it, so it pays `{S}` first (CR 107.4h). `helps`: it is no mana but
/// stands for {1} (improvise, CR 702.126a), which pays no {C}.
fn settle(ways: &Ways, m: Mana, snow: bool, helps: bool) -> Ways {
    let mut out = Ways::new();
    for (r, l) in ways {
        let mut r = *r;
        let slot = match m {
            _ if snow && r.snow > 0 => &mut r.snow,
            Mana::Colored(c) if r.colored[c as usize] > 0 => &mut r.colored[c as usize],
            Mana::Colorless if r.colorless > 0 && !helps => &mut r.colorless,
            _ if r.generic > 0 => &mut r.generic,
            _ => continue,
        };
        *slot -= 1;
        if !out.contains(&(r, *l)) {
            out.push((r, *l));
        }
    }
    out
}

/// The kinds of mana a source listed as making `m` may be tapped for.
fn each_kind(m: Mana) -> &'static [Mana] {
    match m {
        Mana::Any => &KINDS[..5],
        // What only helps to pay (`generic_mana`).
        Mana::Colorless | Mana::Chosen => &KINDS[5..],
        Mana::Colored(c) => std::slice::from_ref(&KINDS[c as usize]),
    }
}

impl GameState {
    /// Whether `p` chooses how costs are paid.
    #[inline]
    pub(super) fn pays_by_hand(&self, p: PlayerId) -> bool {
        self.pay_asks != 0 && self.pay_asks & (1 << p.index().min(7)) != 0
    }

    /// Put the payment of `req` from `sources` to `p` a step at a time:
    /// the steps are carried out, `sources` loses what they used up, and
    /// what is left (mana, and life for Phyrexian symbols) is returned for
    /// the canonical payment to finish.
    #[cold]
    #[inline(never)]
    pub(super) fn pay_steps(
        &mut self,
        p: PlayerId,
        req: &ManaRequirement,
        sources: &mut Sources,
        barred: Barred<'_>,
    ) -> (ManaRequirement, u32) {
        let mut bill = Bill {
            p,
            ways: req.expansions().into_iter().collect(),
            sources: sources.clone(),
        };
        // CR 119.4, 119.8, and "Players can't pay life to cast spells".
        let life = if self.life_cant_change(p) || self.paying.is_some() && self.cost_life_banned() {
            0
        } else {
            self.player(p).life
        };
        bill.ways.retain(|w| {
            (w.1 == 0 || i64::from(w.1) <= i64::from(life.max(0)))
                && self.way_payable(p, &bill.sources, &self.player(p).mana_pool, w, barred, &[])
        });
        if bill.ways.is_empty() {
            // Payable in a way this doesn't see: left to the engine.
            return (*req, 0);
        }
        let object = self.paying.unwrap_or_default();
        // CR 601.2b: how many Phyrexian symbols are paid with life, for a
        // cost that hasn't asked yet (a special action's, an effect's).
        let mut lives: Vec<u32> = bill.ways.iter().map(|(_, l)| *l).collect();
        lives.sort_unstable();
        lives.dedup();
        if lives.len() > 1 {
            let options = lives.iter().map(|l| Choice::X(l / 2)).collect();
            let k = self.choose_mid(p, DecisionKind::PhyrexianLife { spell: object }, options);
            let l = lives[k.min(lives.len() - 1)];
            bill.ways.retain(|w| w.1 == l);
        }
        // Left to the engine from the start: exactly as if not asked.
        let mut untouched = lives.len() < 2;
        for _ in 0..MAX_STEPS {
            if bill.ways.iter().any(|(r, _)| r.total() == 0) {
                break;
            }
            // A question is waiting: this run is thrown away.
            if self.mid.pending.is_some() {
                break;
            }
            let offers = self.payment_offers(&bill, barred);
            // One way to go on is the engine's own.
            if offers.is_empty()
                || offers.len() == 1 && !matches!(offers[0].step, Step::Activate(_))
            {
                break;
            }
            let (left, life) = &bill.ways[0];
            let mut options = vec![Choice::Done];
            let rest = cost_text(left, *life);
            let mut labels = vec![format!("let the engine pay the rest: {rest}")];
            for offer in &offers {
                options.push(offer.choice.clone());
                labels.push(offer.label.clone());
            }
            let kind = DecisionKind::PayMana { spell: object };
            let picked = self.choose_mid_labeled(p, kind, options, labels);
            let Some(offer) = picked
                .checked_sub(1)
                .and_then(|i| offers.into_iter().nth(i))
            else {
                break;
            };
            untouched = false;
            let asked = self.take_step(&mut bill, &offer.step, offer.answers);
            debug_assert!(asked.is_none(), "the answers cover every question");
            let pool = self.player(p).mana_pool;
            let left: Ways = bill
                .ways
                .iter()
                .copied()
                .filter(|w| self.way_payable(p, &bill.sources, &pool, w, barred, &[]))
                .collect();
            debug_assert!(!left.is_empty(), "a step left the cost unpayable");
            if !left.is_empty() {
                bill.ways = left;
            }
        }
        if untouched {
            return (*req, 0);
        }
        sources.clone_from(&bill.sources);
        bill.ways
            .iter()
            .copied()
            .min_by_key(|(r, _)| r.total() > 0)
            .unwrap_or((*req, 0))
    }

    /// Whether one way to pay can be paid from `sources` and `pool`, the
    /// permanents `gone` being used up.
    fn way_payable(
        &self,
        p: PlayerId,
        sources: &Sources,
        pool: &ManaPool,
        way: &(ManaRequirement, u32),
        barred: Barred<'_>,
        gone: &[ObjId],
    ) -> bool {
        let (r, l) = way;
        // CR 119.4: the life for symbols and for the rest of the cost.
        let barred = barred.and_life(*l);
        let has = self.player(p).life;
        if barred.life > 0 && i64::from(has) < i64::from(barred.life) {
            return false;
        }
        let life = Self::life_besides(has, barred);
        let mut tapped: SmallVec<[ObjId; 8]> = SmallVec::from_slice(barred.tapped);
        tapped.extend_from_slice(gone);
        let barred = Barred {
            tapped: &tapped,
            ..barred
        };
        (r.snow > 0
            && self
                .snow_payment(
                    sources,
                    pool,
                    self.player(p).made_by.of(MadeBy::SNOW),
                    r,
                    life,
                )
                .is_some())
            || payment_plan_from(sources, pool, r, life).is_some()
            || (self.ability_mana_possible()
                && self
                    .ability_plan(p, sources, pool, r, life, barred)
                    .is_some())
    }

    fn any_way_payable(
        &self,
        p: PlayerId,
        sources: &Sources,
        pool: &ManaPool,
        ways: &Ways,
        barred: Barred<'_>,
        gone: &[ObjId],
    ) -> bool {
        ways.iter()
            .any(|w| self.way_payable(p, sources, pool, w, barred, gone))
    }

    /// The steps `bill` can go on with, each leaving the rest payable.
    #[allow(clippy::too_many_lines)] // one block per kind of step
    fn payment_offers(&mut self, bill: &Bill, barred: Barred<'_>) -> Vec<Offer> {
        let p = bill.p;
        let pool = self.player(p).mana_pool;
        let mut out: Vec<Offer> = Vec::new();
        for m in KINDS {
            if count_of(&pool, m) == 0 {
                continue;
            }
            let (ways, snow) = self.settle_spent(bill, m);
            let left = less_one(&pool, m);
            let made_by = self.player(p).made_by;
            self.player_mut(p).made_by = snow;
            let fits = self.any_way_payable(p, &bill.sources, &left, &ways, barred, &[]);
            self.player_mut(p).made_by = made_by;
            if fits {
                out.push(Offer {
                    step: Step::Spend(m),
                    answers: Vec::new(),
                    choice: Choice::SpendMana {
                        mana: m,
                        restricted: false,
                    },
                    label: format!("spend {} from your mana pool", mana_symbol(m)),
                });
            }
        }
        let mut units: SmallVec<[usize; 4]> = SmallVec::new();
        let mut taps: SmallVec<[(ObjId, Mana); 16]> = SmallVec::new();
        for &(id, m) in &bill.sources {
            if let Some(i) = pool_unit_index(id) {
                let same = |j: &usize| self.restricted_pool.get(*j) == self.restricted_pool.get(i);
                if units.iter().any(same) {
                    continue;
                }
                units.push(i);
                let ways = settle(&bill.ways, m, false, false);
                let rest: Sources = bill
                    .sources
                    .iter()
                    .copied()
                    .filter(|(s, _)| *s != id)
                    .collect();
                if self.any_way_payable(p, &rest, &pool, &ways, barred, &[]) {
                    out.push(Offer {
                        step: Step::Unit(i, m),
                        answers: Vec::new(),
                        choice: Choice::SpendMana {
                            mana: m,
                            restricted: true,
                        },
                        label: format!("spend restricted {} from your mana pool", mana_symbol(m)),
                    });
                }
                continue;
            }
            let perm = act_unit(id).map_or(id, |(perm, _)| perm);
            // Delve asked for its cards already (`choose_delve`).
            if self
                .objects
                .get(perm)
                .is_none_or(|o| o.zone != Zone::Battlefield || o.tapped)
            {
                continue;
            }
            for k in each_kind(m) {
                if !taps.iter().any(|(t, n)| {
                    n == k
                        && (*t == id
                            || act_unit(*t).map(|(q, _)| q) == Some(perm)
                            || act_unit(*t).is_some() == act_unit(id).is_some()
                                && self
                                    .interchangeable(&[act_unit(*t).map_or(*t, |(q, _)| q), perm]))
                }) {
                    taps.push((id, *k));
                }
            }
        }
        let own = self.mana_sources(p);
        for (id, m) in taps {
            let perm = act_unit(id).map_or(id, |(perm, _)| perm);
            let choice = Choice::TapForMana {
                source: perm,
                mana: m,
            };
            let name = self.name_of(perm).to_string();
            if act_unit(id).is_some() || self.mana_trigger_sources > 0 && self.mana_boosted(perm) {
                // It makes more than this one mana.
                let step = Step::Tap(id, m);
                for o in self.outcomes(bill, &step, barred) {
                    let mut made = o.made;
                    made[kind_index(m)] = made[kind_index(m)].saturating_add(1);
                    out.push(Offer {
                        step: step.clone(),
                        answers: o.answers,
                        choice: choice.clone(),
                        label: format!("tap {name} for {}", mana_text(made)),
                    });
                }
                continue;
            }
            let helps = self.only_helps(&own, id, m);
            let ways = settle(&bill.ways, m, self.is_snow(perm), helps);
            let rest = without(&bill.sources, &[perm]);
            if ways.is_empty() || !self.any_way_payable(p, &rest, &pool, &ways, barred, &[perm]) {
                continue;
            }
            let label = if helps {
                format!("tap {name} to help pay {}", mana_symbol(m))
            } else if self.sacrifices_for_mana(perm) {
                format!("tap and sacrifice {name} for {}", mana_symbol(m))
            } else {
                format!("tap {name} for {}", mana_symbol(m))
            };
            out.push(Offer {
                step: Step::Tap(id, m),
                answers: Vec::new(),
                choice,
                label,
            });
        }
        for c in self.mana_activations(bill, barred) {
            let Choice::Activate {
                source,
                ability,
                sacrifice,
                discard,
            } = c
            else {
                continue;
            };
            let mut name = format!("activate {}", self.name_of(source));
            for (verb, given) in [("giving up", sacrifice), ("discarding", discard)] {
                if let Some(g) = given.filter(|g| *g != source) {
                    let _ = write!(name, ", {verb} {}", self.name_of(g));
                }
            }
            let step = Step::Activate(c);
            for o in self.outcomes(bill, &step, barred) {
                if o.made == [0; 6] {
                    continue;
                }
                let mut label = format!("{name}: add {}", mana_text(o.made));
                if !o.words.is_empty() {
                    let _ = write!(label, " ({})", o.words.join(", "));
                }
                out.push(Offer {
                    step: step.clone(),
                    answers: o.answers,
                    choice: Choice::ActivateForMana(Box::new(ManaActivation {
                        source,
                        ability,
                        given: sacrifice.or(discard),
                        made: o.made,
                    })),
                    label,
                });
            }
        }
        out
    }

    /// Whether tapping `id` for `m` makes no mana but helps to pay
    /// (convoke, improvise, waterbend: CR 702.51a, 702.126a, 701.67a).
    fn only_helps(&self, own: &Sources, id: ObjId, m: Mana) -> bool {
        act_unit(id).is_none()
            && !own
                .iter()
                .any(|(s, k)| *s == id && (*k == m || *k == Mana::Any && m != Mana::Colorless))
            && self.restriction_on(id, m).is_none()
    }

    /// The mana abilities `bill`'s player may activate now, but for those
    /// `Step::Tap` stands for and those `barred`.
    fn mana_activations(&self, bill: &Bill, barred: Barred<'_>) -> Vec<Choice> {
        // "Spend only mana produced by creatures" (CR 106.6): the pool
        // doesn't say where an ability's mana came from.
        if self
            .paying
            .and_then(|o| self.objects.get(o))
            .is_some_and(|o| {
                o.kind != ObjKind::Ability && self.pool.get(o.def).spend_from.is_some()
            })
        {
            return Vec::new();
        }
        let mut all = self.mana_ability_choices(bill.p);
        all.retain(|c| {
            let Choice::Activate {
                source,
                ability,
                sacrifice,
                discard,
            } = c
            else {
                return false;
            };
            let AbilityDef::Activated(ab) = self.pool.ability(*ability) else {
                return false;
            };
            // Its {T} abilities are gone with the {T} already paid; what
            // it would do by leaving, it can't do twice.
            let leaves = super::leaves_as_cost(ab) || ab.cost.exile_hand || ab.cost.exile_self;
            !(ab.plain_tap_mana().is_some()
                || bill
                    .sources
                    .iter()
                    .any(|(s, _)| act_unit(*s).is_some_and(|(perm, _)| perm == *source))
                    && ab.plain_tap_restricted().is_some()
                || (ab.cost.tap || leaves) && self.to_tap(*source, barred)
                || leaves && (self.to_leave(*source, barred) || barred.source == Some(*source))
                || discard.is_some_and(|c| self.to_leave(c, barred))
                || sacrifice.is_some_and(|s| {
                    self.to_leave(s, barred)
                        || self.to_tap(s, barred)
                        || barred.source == Some(s) && !ab.cost.taps_chosen()
                }))
        });
        all
    }

    /// Every mana ability `p` may activate now, as `Choice::Activate`,
    /// but for those that ask for X or a mode first.
    fn mana_ability_choices(&self, p: PlayerId) -> Vec<Choice> {
        let sources = LazySources::new(self, p);
        let mut all: Vec<Choice> = Vec::new();
        self.activation_options(p, false, &sources, &mut all);
        let ps = self.player(p);
        for (zone, hand) in [(&ps.hand, true), (&ps.graveyard, false)] {
            for id in zone {
                let def = self.pool.get(self.objects[*id].def);
                for a in &def.ability_ids {
                    let AbilityDef::Activated(ab) = self.pool.ability(*a) else {
                        continue;
                    };
                    if !ab.is_mana_ability() {
                        continue;
                    }
                    if hand && ab.from_hand {
                        self.hand_ability_options(p, *id, *a, ab, false, &sources, &mut all);
                    } else if !hand && ab.from_graveyard {
                        self.graveyard_ability_options(p, *id, *a, ab, false, &sources, &mut all);
                    }
                }
            }
        }
        all.retain(|c| {
            matches!(c, Choice::Activate { ability, .. }
                if matches!(self.pool.ability(*ability), AbilityDef::Activated(ab)
                    if ab.is_mana_ability()
                        && !asks_first(&ab.cost)
                        && !matches!(ab.effects.as_slice(), [crate::card::Effect::Modes(_)])))
                && !self.choice_prohibited(p, c)
        });
        all
    }

    /// What `step` can come to, by the answers to what it asks, where the
    /// cost can still be paid afterwards.
    fn outcomes(&mut self, bill: &Bill, step: &Step, barred: Barred<'_>) -> Vec<Outcome> {
        let p = bill.p;
        let before = self.pool_by_kind(p);
        // An altar may take what the rest of the cost would be paid with.
        let rest = matches!(step, Step::Activate(_)) && self.rest_of_cost_payable(p);
        let mut out: Vec<Outcome> = Vec::new();
        let mut open: Vec<(Vec<ChoiceId>, Vec<String>)> = vec![(Vec::new(), Vec::new())];
        let mut tried = 0;
        while let Some((answers, words)) = open.pop() {
            tried += 1;
            if tried > MAX_OUTCOMES {
                break;
            }
            let log = std::mem::take(&mut self.log);
            let mut copy = self.clone();
            self.log = log;
            copy.logging = false;
            let mut after = bill.clone();
            if let Some(d) = copy.take_step(&mut after, step, answers.clone()) {
                // In the order the options are listed.
                for i in (0..d.options.len()).rev() {
                    let Ok(k) = ChoiceId::try_from(i) else {
                        continue;
                    };
                    let mut answers = answers.clone();
                    answers.push(k);
                    let mut words = words.clone();
                    // The mana made says which color was chosen.
                    if d.kind != DecisionKind::ChooseColor {
                        words.push(d.describe_option(i, &copy));
                    }
                    open.push((answers, words));
                }
                continue;
            }
            let pool = copy.player(p).mana_pool;
            if rest && !copy.rest_of_cost_payable(p)
                || !copy.any_way_payable(p, &after.sources, &pool, &after.ways, barred, &[])
            {
                continue;
            }
            let now = copy.pool_by_kind(p);
            let mut made = [0u8; 6];
            for (i, slot) in made.iter_mut().enumerate() {
                *slot = u8::try_from(now[i].saturating_sub(before[i])).unwrap_or(u8::MAX);
            }
            if !out.iter().any(|o| o.made == made && o.words == words) {
                out.push(Outcome {
                    answers,
                    made,
                    words,
                });
            }
        }
        out
    }

    /// Whether the parts of the cost still to be paid once the mana is
    /// (CR 601.2h), of the spell or ability being paid for, could be paid as
    /// things are: something to sacrifice, cards to discard or exile.
    fn rest_of_cost_payable(&self, p: PlayerId) -> bool {
        let Some((id, o)) = self.paying.and_then(|id| Some((id, self.objects.get(id)?))) else {
            return true;
        };
        if o.kind != ObjKind::Ability {
            return self.additional_payable(p, &self.chosen_cost_of(id), id)
                && self.additional_payable(p, self.own_additional_of(id), id);
        }
        o.ability
            .is_none_or(|sa| match self.pool.ability(sa.ability) {
                AbilityDef::Activated(ab) => self.additional_payable(p, &ab.cost, sa.source),
                _ => true,
            })
    }

    /// `p`'s mana by kind, restricted mana included.
    fn pool_by_kind(&self, p: PlayerId) -> [u32; 6] {
        let pool = &self.player(p).mana_pool;
        let mut out = [0; 6];
        out[..5].copy_from_slice(&pool.colored);
        out[5] = pool.colorless;
        for u in self.restricted_pool.iter().filter(|u| u.player == p) {
            out[kind_index(u.mana)] += 1;
        }
        out
    }

    /// Carry out `step`, its questions answered with `answers`; the first
    /// question they don't cover, if any, in which case what was done
    /// after it means nothing.
    fn take_step(
        &mut self,
        bill: &mut Bill,
        step: &Step,
        answers: Vec<ChoiceId>,
    ) -> Option<Decision> {
        let p = bill.p;
        match step {
            Step::Spend(m) => {
                let (ways, made_by) = self.settle_spent(bill, *m);
                self.spend_one(p, *m);
                bill.ways = ways;
                *self.player_mut(p).made_by.of_mut(MadeBy::SNOW) = *made_by.of(MadeBy::SNOW);
                None
            }
            Step::Unit(i, m) => {
                let plan: Sources = smallvec::smallvec![(pool_unit_id(*i), *m)];
                self.tap_for_plan(p, &plan);
                self.spend_one(p, *m);
                bill.ways = settle(&bill.ways, *m, false, false);
                self.refresh_units(bill);
                None
            }
            Step::Tap(id, m) => {
                let perm = act_unit(*id).map_or(*id, |(perm, _)| perm);
                let snow = self.is_snow(perm);
                let helps = self.only_helps(&self.mana_sources(p), *id, *m);
                let more = act_unit(*id).is_some()
                    || self.mana_trigger_sources > 0 && self.mana_boosted(perm);
                let plan: Sources = smallvec::smallvec![(*id, *m)];
                let (asked, ()) = self.with_answers(answers, |s| s.tap_for_plan(p, &plan));
                self.spend_one(p, *m);
                bill.ways = settle(&bill.ways, *m, snow, helps);
                bill.sources = without(&bill.sources, &[perm]);
                if more {
                    self.refresh_units(bill);
                }
                asked
            }
            Step::Activate(c) => {
                let before = self.restricted_pool_of(p).total();
                let source = match c {
                    Choice::Activate { source, .. } => *source,
                    _ => return None,
                };
                // What it is, before its cost takes it away.
                if self.spending.is_some() {
                    self.note_spent_source(source, 0);
                }
                let marks = [
                    self.is_cave(source),
                    self.objects.contains_key(source) && self.is_snow(source),
                    self.characteristics(source)
                        .is_some_and(|c| c.is_creature())
                        && self
                            .objects
                            .get(source)
                            .is_some_and(|o| o.zone == Zone::Battlefield),
                ];
                let asked = self.activate_mid_payment(p, c, answers);
                // What of it is unrestricted counts as it is spent
                // (`PlayerState::made_by`).
                let made = self.restricted_pool_of(p).total().saturating_sub(before);
                if let Some(s) = &mut self.spending {
                    let n = u8::try_from(made).unwrap_or(u8::MAX);
                    for (is, slot) in
                        marks
                            .into_iter()
                            .zip([&mut s.cave, &mut s.snow, &mut s.creature])
                    {
                        if is {
                            *slot = slot.saturating_add(n);
                        }
                    }
                }
                let on = |id: ObjId| {
                    self.objects
                        .get(id)
                        .is_some_and(|o| !o.tapped && o.zone != Zone::Hand)
                };
                bill.sources.retain(|(id, _)| {
                    pool_unit_index(*id).is_some() || on(act_unit(*id).map_or(*id, |(q, _)| q))
                });
                self.refresh_units(bill);
                asked
            }
        }
    }

    /// Run `f` with `answers` for what it asks: the first question left
    /// open.
    fn with_answers<T>(
        &mut self,
        answers: Vec<ChoiceId>,
        f: impl FnOnce(&mut Self) -> T,
    ) -> (Option<Decision>, T) {
        let outer = std::mem::replace(
            &mut self.mid,
            MidDecision {
                answers,
                next: 0,
                pending: None,
                armed: true,
                seen: Vec::new(),
            },
        );
        let out = f(self);
        let inner = std::mem::replace(&mut self.mid, outer);
        (inner.pending, out)
    }

    /// Activate a mana ability while a cost is being paid (CR 605.3a): its
    /// own costs are paid, its mana ones by the engine, and it resolves at
    /// once; then the payment goes on as it was.
    pub(super) fn activate_mid_payment(
        &mut self,
        p: PlayerId,
        c: &Choice,
        answers: Vec<ChoiceId>,
    ) -> Option<Decision> {
        let Choice::Activate {
            source,
            ability,
            sacrifice,
            discard,
        } = *c
        else {
            return None;
        };
        let flow = self.flow.clone();
        let (priority, passes) = (self.priority, self.consecutive_passes);
        let (spending, helped) = (self.spending.take(), self.helped.take());
        let (convoking, paying) = (self.convoking.take(), self.paying.take());
        let riders = std::mem::take(&mut self.spent_riders);
        let uncounterable = self.spent_uncounterable;
        let asks = std::mem::take(&mut self.pay_asks);
        let (asked, ()) = self.with_answers(answers, |s| {
            s.activate(p, source, ability, sacrifice, discard);
            if let Flow::Casting {
                spell,
                sacrifice,
                discard,
                ..
            } = s.flow
            {
                s.finish_ability_targets(spell, sacrifice, discard);
            }
        });
        self.pay_asks = asks;
        self.spent_uncounterable = uncounterable;
        self.spent_riders = riders;
        (self.convoking, self.paying) = (convoking, paying);
        (self.spending, self.helped) = (spending, helped);
        (self.priority, self.consecutive_passes) = (priority, passes);
        self.flow = flow;
        asked
    }

    /// What is left of `bill` once one `m` from the pool is spent on it, and
    /// what is then known of the mana left in the pool. Mana a snow source
    /// made may pay `{S}` (CR 107.4h), and is taken to have while the cost
    /// has one.
    fn settle_spent(&self, bill: &Bill, m: Mana) -> (Ways, MadeBy) {
        let ps = self.player(bill.p);
        let mut made_by = ps.made_by;
        let snow = made_by.of_mut(MadeBy::SNOW);
        let asked = self.spending.is_some() || bill.ways.iter().any(|(r, _)| r.snow > 0);
        let mut ways = settle(&bill.ways, m, false, false);
        if asked && count_of(snow, m) > 0 {
            *snow = less_one(snow, m);
            for way in settle(&bill.ways, m, true, false) {
                if !ways.contains(&way) {
                    ways.push(way);
                }
            }
        }
        made_by.clip(&less_one(&ps.mana_pool, m));
        (ways, made_by)
    }

    /// Spend one `m` from `p`'s pool on the cost being paid.
    fn spend_one(&mut self, p: PlayerId, m: Mana) {
        let pool = self.player(p).mana_pool;
        let left = less_one(&pool, m);
        if let Some(s) = &mut self.spending {
            s.add_paid(&pool, &left);
        }
        self.player_mut(p).mana_pool = left;
        if !self.player(p).made_by.is_empty() {
            self.spend_made_by(p, &pool, &left);
        }
        self.bump();
    }

    /// The restricted mana in the pool that may be spent on what is being
    /// paid for (CR 106.6), listed anew in `bill`'s sources: spending one
    /// moves the rest up.
    fn refresh_units(&self, bill: &mut Bill) {
        bill.sources
            .retain(|(id, _)| pool_unit_index(*id).is_none());
        if self.restricted_pool.is_empty() {
            return;
        }
        let object = self.paying.and_then(|id| Some((id, self.objects.get(id)?)));
        let list = &mut bill.sources;
        match object {
            Some((_, o)) if o.kind == ObjKind::Ability => {
                let Some(sa) = o.ability else {
                    return;
                };
                if let AbilityDef::Activated(ab) = self.pool.ability(sa.ability) {
                    let c = self.characteristics(sa.source);
                    let spend = Spend::Ability(c.as_ref(), self.ability_ways(sa.source, ab))
                        .paying(&self.activation_mana(sa.source, ab, bill.p));
                    self.pool_units_for(bill.p, spend, list);
                }
            }
            Some((id, _)) => {
                if let Some(c) = self.characteristics(id) {
                    let ways: SpendWays = self.spell_cost_ways(id);
                    self.pool_units_for(bill.p, Spend::Spell(&c, id, ways), list);
                }
            }
            None => {
                let req = bill.ways.first().map(|(r, _)| *r).unwrap_or_default();
                self.pool_units_for(bill.p, cost_spend(&req), list);
            }
        }
    }

    /// "Remove two +1/+1 counters from among creatures you control" (CR
    /// 602.2b): `p` chooses where each comes from. As `counters_among`: the
    /// permanents and how many from each.
    #[cold]
    #[inline(never)]
    pub(super) fn counters_by_hand(
        &mut self,
        p: PlayerId,
        among: &ObjFilter,
        kind: CounterKind,
        n: u32,
        except: ObjId,
    ) -> Vec<(ObjId, u32)> {
        // Every permanent with one, the counters it has left.
        let all = self.counters_among_total(p, among, kind, except);
        let mut have = self
            .counters_among(p, among, kind, all, except)
            .unwrap_or_default();
        let mut out: Vec<(ObjId, u32)> = Vec::new();
        for _ in 0..n {
            have.retain(|(_, c)| *c > 0);
            let k = match have.len() {
                0 => break,
                1 => 0,
                _ => {
                    let options = have.iter().map(|(id, _)| Choice::Sacrifice(*id)).collect();
                    let labels = have
                        .iter()
                        .map(|(id, _)| format!("take a counter from {}", self.name_of(*id)))
                        .collect();
                    self.choose_mid_labeled(p, DecisionKind::ChooseCard, options, labels)
                }
            };
            let id = have[k].0;
            have[k].1 -= 1;
            match out.iter_mut().find(|(o, _)| *o == id) {
                Some((_, m)) => *m += 1,
                None => out.push((id, 1)),
            }
        }
        out
    }

    /// Teamwork: the caster taps any number of untapped creatures they
    /// choose with total power `n` or more. As `teamwork_tappers`.
    #[cold]
    #[inline(never)]
    pub(super) fn teamwork_by_hand(&mut self, p: PlayerId, n: u8) -> Option<Vec<ObjId>> {
        self.teamwork_tappers(p, n)?;
        let mut left: Vec<(ObjId, i32)> = self
            .creatures_of(p)
            .filter(|id| !self.objects[*id].tapped)
            .filter_map(|id| Some((id, i32::from(self.characteristics(id)?.power))))
            .collect();
        let (need, mut total) = (i32::from(n), 0);
        let mut out = Vec::new();
        loop {
            // Each that leaves the rest able to make up what is missing.
            let most = |skip: ObjId| -> i32 {
                left.iter()
                    .filter(|(id, _)| *id != skip)
                    .map(|(_, power)| (*power).max(0))
                    .sum()
            };
            let cands: Vec<(ObjId, i32)> = left
                .iter()
                .copied()
                .filter(|(id, power)| total + power + most(*id) >= need)
                .collect();
            if cands.is_empty() {
                break;
            }
            // Nothing to choose: the one creature left to tap is needed.
            if let [(id, power)] = cands[..]
                && total < need
            {
                left.retain(|(o, _)| *o != id);
                total += power;
                out.push(id);
                continue;
            }
            let mut options: Vec<Choice> = Vec::new();
            let mut labels = Vec::new();
            if total >= need {
                options.push(Choice::Done);
                labels.push("tap no more".to_string());
            }
            for (id, _) in &cands {
                options.push(Choice::Sacrifice(*id));
                labels.push(format!("tap {}", self.name_of(*id)));
            }
            let first = usize::from(total >= need);
            let k = self.choose_mid_labeled(p, DecisionKind::ChooseCard, options, labels);
            let Some((id, power)) = k.checked_sub(first).and_then(|i| cands.get(i).copied()) else {
                break;
            };
            left.retain(|(o, _)| *o != id);
            total += power;
            out.push(id);
        }
        Some(out)
    }

    /// The permanents `p` may tap for one mana at priority (CR 605.3a), by
    /// the abilities payment uses without their being offered otherwise:
    /// `{T}: Add {G}`, a basic land's own, a Treasure's, and those whose
    /// mana is restricted (Cavern of Souls). Listed only for a player who
    /// pays by hand.
    #[cold]
    #[inline(never)]
    pub(super) fn tap_for_mana_options(&self, p: PlayerId, options: &mut Vec<Choice>) {
        let mut all = self.mana_sources(p);
        if self.restricted_mana_sources > 0 {
            let taxed = self.mana_taxes_in_play();
            for id in self.permanents_of(p) {
                let o = &self.objects[id];
                let Some(c) = self.characteristics(id) else {
                    continue;
                };
                if o.tapped
                    || self.summoning_sick(o, &c)
                    || self.mana_abilities_barred(p, id, &c)
                    || (taxed && self.plain_mana_taxed(p, id))
                {
                    continue;
                }
                for a in &c.abilities {
                    if let AbilityDef::RestrictedMana { mana, .. } = self.pool.ability(*a) {
                        let mana = match (*mana, o.chosen.color()) {
                            (Mana::Chosen, Some(c)) => Mana::Colored(c),
                            (m, _) => m,
                        };
                        all.push((id, mana));
                    }
                }
            }
        }
        let mut seen: SmallVec<[(ObjId, Mana); 16]> = SmallVec::new();
        for (id, m) in all {
            // `activated {T}: add {C}` is offered as an activation.
            let offered = options.iter().any(|c| {
                matches!(c, Choice::Activate { source, ability, .. }
                    if *source == id
                        && matches!(self.pool.ability(*ability),
                            AbilityDef::Activated(ab) if ab.plain_tap_mana() == Some(m)))
            });
            if offered {
                continue;
            }
            for k in each_kind(m) {
                if seen
                    .iter()
                    .any(|(t, n)| n == k && (*t == id || self.interchangeable(&[*t, id])))
                {
                    continue;
                }
                seen.push((id, *k));
                options.push(Choice::TapForMana {
                    source: id,
                    mana: *k,
                });
            }
        }
    }

    /// `p` taps `id` for `m` at priority; the mana stays in the pool,
    /// restricted if the ability says so (CR 106.6).
    #[cold]
    #[inline(never)]
    pub(in crate::engine) fn tap_for_mana_now(&mut self, p: PlayerId, id: ObjId, m: Mana) {
        let restriction = if self
            .mana_sources(p)
            .iter()
            .any(|(s, k)| *s == id && (*k == m || *k == Mana::Any && m != Mana::Colorless))
        {
            None
        } else {
            self.restriction_on(id, m)
        };
        let kinds = self.source_kinds(id);
        let plan: Sources = smallvec::smallvec![(id, m)];
        self.tap_for_plan(p, &plan);
        // Whether a spell can't be countered is settled as it is spent.
        self.spent_uncounterable = false;
        if let Some(restriction) = restriction {
            let pool = self.player(p).mana_pool;
            self.player_mut(p).mana_pool = less_one(&pool, m);
            self.restricted_pool.push(RestrictedMana {
                player: p,
                mana: m,
                restriction,
                rider: None,
                turn: false,
            });
        } else {
            self.mark_made_by(p, kinds, &[(m, 1)]);
        }
        self.bump();
        self.give_priority(p);
    }
}

/// Whether activating an ability with this cost asks for X before the
/// cost is paid (`activate`).
fn asks_first(cost: &Cost) -> bool {
    cost.mana.has_x() || cost.remove_x || cost.sacrifice_any > 0
}
