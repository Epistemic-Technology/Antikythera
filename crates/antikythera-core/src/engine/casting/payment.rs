//! Paying costs (CR 601.2g-h, 118): the mana sources a player may tap and
//! what their mana may be spent on (CR 106.6), whether a cost can be paid,
//! the plan that pays it, and paying it, mana and the rest (life,
//! sacrifices, discards, taps). The cost itself is computed in `ways` and
//! `costs`; whether the spell may be cast or the ability activated is
//! `permissions`' question, asked before payment begins. Which mana
//! abilities may be activated to pay is still decided here
//! (`mana_sources`, `restricted_sources`). Payments that activate mana
//! abilities with costs of their own are in `engine/ability_mana.rs`.

use super::{CostBasis, EffectCtx, ways};
use crate::card::{
    AbilityDef, ActivatedAbility, Cost, CounterKind, Effect, Keyword, KeywordSet, PaidFor, SacCost,
    TargetSpec,
};
use crate::decision::{Choice, DecisionKind};
use crate::event::Event;
use crate::ids::{ObjId, PlayerId};
use crate::mana::{Color, Mana, ManaRequirement};
use crate::state::{AltCast, Chosen, GameState, MadeBy, ObjKind, Target, Zone};
use smallvec::SmallVec;

/// How a total-power tapping cost counts (`Cost::crew`): crew (CR
/// 702.122a), saddle (CR 702.171a), or a plain cost (`Cost::tap_power`).
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub(super) enum CrewWay {
    Crew,
    Saddle,
    Power,
}

impl CrewWay {
    pub(super) fn of(ab: &crate::card::ActivatedAbility) -> Self {
        if ab.cost.tap_power {
            CrewWay::Power
        } else if ab.saddles() {
            CrewWay::Saddle
        } else {
            CrewWay::Crew
        }
    }
}

/// A canonical payment plan: which sources to tap, and for what, so that
/// `pool` plus their mana covers `req`. With single-color sources a greedy
/// assignment (colored symbols first, then generic from whatever is left) is
/// exact; multi-type lands are assigned to the first color that needs them.
/// Mana sources, inline for typical board sizes.
pub(in crate::engine) type Sources = SmallVec<[(ObjId, Mana); 12]>;

/// `mana_sources_ref`'s list: the cache's own, borrowed, or one worked out
/// now.
pub(in crate::engine) enum SourcesRef<'a> {
    Cached(std::cell::Ref<'a, Sources>),
    Fresh(Sources),
}

impl std::ops::Deref for SourcesRef<'_> {
    type Target = Sources;

    fn deref(&self) -> &Sources {
        match self {
            SourcesRef::Cached(s) => s,
            SourcesRef::Fresh(s) => s,
        }
    }
}

/// A priority listing's mana sources (`mana_sources_ref`), found when
/// first read: at most priorities nothing listed has a cost to weigh (no
/// card in the hand may be cast at this time, no permanent has an
/// ability), and the list isn't needed.
pub(in crate::engine) struct LazySources<'a> {
    state: &'a GameState,
    p: PlayerId,
    list: std::cell::OnceCell<SourcesRef<'a>>,
}

impl<'a> LazySources<'a> {
    pub(in crate::engine) fn new(state: &'a GameState, p: PlayerId) -> Self {
        LazySources {
            state,
            p,
            list: std::cell::OnceCell::new(),
        }
    }
}

impl std::ops::Deref for LazySources<'_> {
    type Target = Sources;

    #[inline]
    fn deref(&self) -> &Sources {
        self.list
            .get_or_init(|| self.state.mana_sources_ref(self.p))
    }
}

/// `sources` less the permanents in `gone` (tapped for a cost).
/// The option for one permanent a cost may take: sacrificed, or tapped,
/// returned or exiled.
pub(super) fn cost_pick_choice(c: ObjId, sacrifice: bool) -> Choice {
    if sacrifice {
        Choice::Sacrifice(c)
    } else {
        Choice::Target(Target::Object(c))
    }
}

pub(in crate::engine) fn without(sources: &Sources, gone: &[ObjId]) -> Sources {
    sources
        .iter()
        .filter(|(s, _)| !gone.iter().any(|g| source_is(*s, *g)))
        .copied()
        .collect()
}

/// Whether the payment source `s` is the permanent `perm`: `perm` itself,
/// or a unit of restricted mana it would make (`act_unit_id`). A permanent
/// tapped or sacrificed as a cost makes neither.
pub(in crate::engine) fn source_is(s: ObjId, perm: ObjId) -> bool {
    s == perm || act_unit(s).is_some_and(|(of, _)| of == perm)
}

/// The first index of the ids that stand for restricted mana in a pool
/// (`GameState::restricted_pool`) among payment sources: past any arena
/// slot, so no object has one.
const POOL_UNIT_BASE: u64 = 0xFFFF_0000;

/// The source id of the `i`th unit of `GameState::restricted_pool`.
pub(in crate::engine) fn pool_unit_id(i: usize) -> ObjId {
    let i = u64::try_from(i).unwrap_or(0xFFFF);
    ObjId::from(slotmap::KeyData::from_ffi(
        (1u64 << 32) | (POOL_UNIT_BASE + i),
    ))
}

/// Which unit of the restricted pool a source id stands for, if any.
pub(in crate::engine) fn pool_unit_index(id: ObjId) -> Option<usize> {
    use slotmap::Key;
    let idx = id.data().as_ffi() & 0xFFFF_FFFF;
    idx.checked_sub(POOL_UNIT_BASE)
        .and_then(|i| usize::try_from(i).ok())
}

/// The id among payment sources of the `j`th mana an activated
/// restricted mana ability of `perm` adds
/// (`ActivatedAbility::plain_tap_restricted`): the permanent's id with
/// `j + 1` in the top bits of its slot, which no object has.
fn act_unit_id(perm: ObjId, j: usize) -> ObjId {
    use slotmap::Key;
    let ffi = perm.data().as_ffi();
    let tag = (u64::try_from(j).unwrap_or(0) + 1).min(7) << 28;
    ObjId::from(slotmap::KeyData::from_ffi(ffi | tag))
}

/// The permanent and unit `act_unit_id` made `id` from, if it did.
pub(super) fn act_unit(id: ObjId) -> Option<(ObjId, usize)> {
    use slotmap::Key;
    let ffi = id.data().as_ffi();
    let tag = (ffi >> 28) & 0xF;
    if !(1..=7).contains(&tag) {
        return None;
    }
    let perm = ObjId::from(slotmap::KeyData::from_ffi(ffi & !(0xF << 28)));
    Some((perm, usize::try_from(tag - 1).unwrap_or(0)))
}

/// What paying `req` as a cost of no spell or ability is, for restricted
/// mana: a cost with {C} or {X} if it has one.
pub(super) const fn cost_spend<'a>(req: &ManaRequirement) -> Spend<'a> {
    Spend::Special(crate::card::SpendWays::of_requirement(req))
}

/// What mana is being spent on, for restricted mana (CR 106.6).
#[derive(Copy, Clone)]
pub(in crate::engine) enum Spend<'a> {
    /// Casting a spell with these characteristics: the card (or the spell
    /// on the stack) `.1`, for where it is cast from and how
    /// (`GameState::spell_ways`), for a cost with the symbols `.2`
    /// (`SpendWays::of_requirement`).
    Spell(
        &'a crate::state::Characteristics,
        ObjId,
        crate::card::SpendWays,
    ),
    /// The same spell, as it would be with its kicker paid: weighing
    /// whether the kicker can be (`GameState::kicker_payable`).
    Kicking(
        &'a crate::state::Characteristics,
        ObjId,
        crate::card::SpendWays,
    ),
    /// Activating an ability of a source with these characteristics
    /// (`None`: not known), of the kind `.1` (`SpendWays::of_ability`;
    /// empty when not known), with the cost's symbols.
    Ability(
        Option<&'a crate::state::Characteristics>,
        crate::card::SpendWays,
    ),
    /// Foretelling a card (CR 702.143a).
    Foretell,
    /// A special action: unlocking a door (`SpendWays::UNLOCK`) or turning
    /// a permanent face up (`FACE_UP`), with the cost's symbols.
    Special(crate::card::SpendWays),
}

impl Spend<'_> {
    /// The same, paying `req`: "costs that contain {X}" is asked of the
    /// whole cost being paid.
    pub(super) fn paying(self, req: &ManaRequirement) -> Self {
        use crate::card::SpendWays;
        let has = SpendWays::of_requirement(req);
        let with = |w: SpendWays| SpendWays(w.0 & !(SpendWays::COST_C | SpendWays::COST_X) | has.0);
        match self {
            Spend::Spell(c, id, _) => Spend::Spell(c, id, has),
            Spend::Kicking(c, id, _) => Spend::Kicking(c, id, has),
            Spend::Ability(c, w) => Spend::Ability(c, with(w)),
            Spend::Special(w) => Spend::Special(with(w)),
            Spend::Foretell => Spend::Foretell,
        }
    }
}

pub(super) fn payment_plan_from(
    sources: &[(ObjId, Mana)],
    pool: &crate::mana::ManaPool,
    req: &ManaRequirement,
    life: i32,
) -> Option<Sources> {
    if req.is_plain() {
        return plain_payment_plan(sources, pool, req);
    }
    resolve_payment(sources, pool, req, life).map(|(plan, _, _)| plan)
}

/// The first expansion of `req` (hybrid and Phyrexian symbols resolved,
/// see `ManaRequirement::expansions`) that `sources` and `pool` can pay
/// with life to spare (CR 119.4): the plan, the plain requirement, and the
/// life to pay.
pub(in crate::engine) fn resolve_payment(
    sources: &[(ObjId, Mana)],
    pool: &crate::mana::ManaPool,
    req: &ManaRequirement,
    life: i32,
) -> Option<(Sources, ManaRequirement, u32)> {
    if req.is_plain() {
        return plain_payment_plan(sources, pool, req).map(|p| (p, *req, 0));
    }
    // `{S}` needs to know which sources are snow: `snow_payment`.
    if req.snow > 0 {
        return None;
    }
    req.expansions().into_iter().find_map(|(r, l)| {
        // `{S}`, another way than which may pay (`ColoredWith::Snow`).
        if i64::from(l) > i64::from(life) || r.snow > 0 {
            return None;
        }
        plain_payment_plan(sources, pool, &r).map(|p| (p, r, l))
    })
}

/// Whether activating `ab` takes its source off the battlefield as a cost.
pub(in crate::engine) fn leaves_as_cost(ab: &ActivatedAbility) -> bool {
    ab.cost.sacrifice == Some(SacCost::This)
        || ab.cost.exile_this
        || ab.cost.return_this
        || ab.cost.exile_hand
}

/// What the other parts of a total cost take, which its mana part then
/// can't use (CR 118.3, 601.2h: a player must have what every part takes).
/// Every check of whether mana can be paid (`payable_barred`) and every
/// payment (`pay_from_barred`, `pay_recorded`) leaves these aside, along
/// with the permanents already chosen for the spell being cast
/// (`GameState::to_leave`, `to_tap`).
#[derive(Copy, Clone, Default)]
pub(in crate::engine) struct Barred<'a> {
    /// The source of the ability being paid for (the card of the spell).
    pub source: Option<ObjId>,
    /// Permanents to be sacrificed, returned or exiled for the cost. They
    /// may be tapped for mana first, but not make it by leaving the
    /// battlefield, as mana abilities are activated before costs are paid
    /// (CR 601.2g-h, 602.2b): a Treasure pays one or the other.
    pub leaving: &'a [ObjId],
    /// Permanents to be tapped for the cost: crewing, conspire, "tap two
    /// untapped creatures you control". They make no mana by {T}, nor help
    /// pay by convoke or improvise.
    pub tapped: &'a [ObjId],
    /// The life those parts take, which can't also pay for mana: a Mana
    /// Confluence's, or a Phyrexian symbol's (CR 119.4).
    pub life: u32,
    /// "Spend only mana produced by creatures to cast this spell." (CR
    /// 106.6): whose mana abilities may be activated for it.
    pub only: Option<&'a crate::card::ObjFilter>,
    /// What is paid for, where a mana ability whose mana may be spent only
    /// on some things (Castle Garenbrig) may be activated for it (CR
    /// 106.6). `None`: such an ability isn't.
    pub paying: Option<Paying<'a>>,
}

/// What a payment pays for (`Barred::paying`), looked into only where an
/// activated mana ability restricts what its mana may be spent on.
#[derive(Copy, Clone)]
pub(in crate::engine) enum Paying<'a> {
    /// Casting a card this way, not begun.
    Offer(&'a CostBasis<'a>),
    /// The spell being cast.
    Spell(ObjId),
    /// Activating this ability of this card or permanent.
    Ability(ObjId, &'a ActivatedAbility),
    /// As restricted mana in the pool is judged.
    Spend(Spend<'a>),
}

impl Barred<'_> {
    /// With `life` more for the rest of the cost.
    pub(super) const fn and_life(self, life: u32) -> Self {
        Barred {
            life: self.life.saturating_add(life),
            ..self
        }
    }
}

/// `Barred` as worked out for a cost, before it is lent to a payment.
#[derive(Clone, Default)]
pub(in crate::engine) struct Held {
    pub leaving: SmallVec<[ObjId; 4]>,
    pub tapped: SmallVec<[ObjId; 4]>,
    pub life: u32,
}

impl Held {
    pub(in crate::engine) fn barred(&self, source: Option<ObjId>) -> Barred<'_> {
        Barred {
            source,
            leaving: &self.leaving,
            tapped: &self.tapped,
            life: self.life,
            only: None,
            paying: None,
        }
    }

    /// `barred` for casting `spell`, on the stack.
    pub(in crate::engine) fn barred_for(&self, spell: ObjId) -> Barred<'_> {
        Barred {
            paying: Some(Paying::Spell(spell)),
            ..self.barred(None)
        }
    }
}

/// A pool while a spell is paid for that only some of its mana may be spent
/// on (`GameState::set_pool_aside`).
pub(super) struct SetAside {
    /// What may not be spent on it, taken out meanwhile.
    rest: crate::mana::ManaPool,
    /// What may.
    kept: crate::mana::ManaPool,
    made_by: MadeBy,
    /// What doesn't empty as steps end (`combat_mana`, `turn_mana`).
    lasting: (u32, crate::mana::ManaPool),
}

/// `a` less `b`, kind by kind.
fn less_pool(a: &crate::mana::ManaPool, b: &crate::mana::ManaPool) -> crate::mana::ManaPool {
    let mut out = *a;
    for (have, less) in out.colored.iter_mut().zip(b.colored) {
        *have = have.saturating_sub(less);
    }
    out.colorless = out.colorless.saturating_sub(b.colorless);
    out
}

/// Every way to take `n` mana from `pool`, by how much of each kind, as few
/// kinds as there are.
fn picks_of(pool: &crate::mana::ManaPool, n: u32) -> Vec<crate::mana::ManaPool> {
    let mut out = vec![(crate::mana::ManaPool::default(), n)];
    for kind in (0..6).rev() {
        let have = pool.colored.get(kind).copied().unwrap_or(pool.colorless);
        out = out
            .into_iter()
            .flat_map(|(taken, left)| {
                (0..=have.min(left)).rev().map(move |k| {
                    let mut taken = taken;
                    *taken.colored.get_mut(kind).unwrap_or(&mut taken.colorless) = k;
                    (taken, left - k)
                })
            })
            .collect();
    }
    out.into_iter()
        .filter(|(_, left)| *left == 0)
        .map(|(taken, _)| taken)
        .collect()
}

/// The mana a source making `made` pays generic mana with. "One mana of any
/// color" has a color whatever it pays (CR 106.1b): the first, as nothing
/// that asks which was spent got to choose it (`pay_recorded`).
/// `Mana::Chosen` stands for what pays generic mana only
/// (`helper_sources`), and is counted as colorless.
pub(in crate::engine) const fn generic_mana(made: Mana) -> Mana {
    match made {
        Mana::Any => Mana::Colored(Color::White),
        Mana::Chosen => Mana::Colorless,
        m => m,
    }
}

#[allow(clippy::too_many_lines)] // one matching, kept in one place
fn plain_payment_plan(
    sources: &[(ObjId, Mana)],
    pool: &crate::mana::ManaPool,
    req: &ManaRequirement,
) -> Option<Sources> {
    /// One source: the kinds it makes by name (a bit per color, then
    /// colorless), whether it makes any color, and which need it pays.
    struct Src {
        id: ObjId,
        exact: u8,
        any: bool,
        pays: Option<usize>,
    }
    const COLORLESS: usize = 5;
    /// Kuhn's augmenting path: give need `u` a source, moving the need a
    /// source already pays to another source where that frees one.
    fn assign(
        u: usize,
        kinds: &[usize],
        order: &[SmallVec<[usize; 8]>; 6],
        srcs: &mut [Src],
        seen: &mut [bool],
    ) -> bool {
        for &v in &order[kinds[u]] {
            if seen[v] {
                continue;
            }
            seen[v] = true;
            let free = match srcs[v].pays {
                None => true,
                Some(w) => assign(w, kinds, order, srcs, seen),
            };
            if free {
                srcs[v].pays = Some(u);
                return true;
            }
        }
        false
    }
    // Each mana of the cost is one of the pool's or one source's: with too
    // few of both there is no plan. Most refusals at a priority (the lands
    // are tapped) end here.
    let cost = u64::from(req.colored.iter().sum::<u32>())
        + u64::from(req.colorless)
        + u64::from(req.generic);
    if cost > u64::from(pool.total()) + sources.len() as u64 {
        return None;
    }
    let mut pool = *pool;
    // The colored and colorless symbols the pool doesn't cover, one need
    // each, in color order.
    let mut kinds: SmallVec<[usize; 8]> = SmallVec::new();
    for (ci, need) in req.colored.iter().enumerate() {
        let from_pool = (*need).min(pool.colored[ci]);
        pool.colored[ci] -= from_pool;
        for _ in from_pool..*need {
            kinds.push(ci);
        }
    }
    let from_pool = req.colorless.min(pool.colorless);
    pool.colorless -= from_pool;
    for _ in from_pool..req.colorless {
        kinds.push(COLORLESS);
    }
    let mut srcs: SmallVec<[Src; 12]> = SmallVec::new();
    if !kinds.is_empty() {
        for &(id, mana) in sources {
            let at = if let Some(at) = srcs.iter().position(|s| s.id == id) {
                at
            } else {
                srcs.push(Src {
                    id,
                    exact: 0,
                    any: false,
                    pays: None,
                });
                srcs.len() - 1
            };
            match mana {
                Mana::Colored(c) => srcs[at].exact |= 1 << (c as usize),
                Mana::Colorless => srcs[at].exact |= 1 << COLORLESS,
                Mana::Any => srcs[at].any = true,
                Mana::Chosen => {}
            }
        }
        // The sources that can pay each kind, the least flexible first:
        // a basic land before a dual land before a land of any color, so
        // a source that could pay another symbol is kept for it and for
        // the next spell. Of two as flexible, the one that makes fewer of
        // the colors of this cost (a {B}{G}{U} land for the {G} of {R}{G},
        // not a {G}{U}{R} one): the next spell is likely to want those
        // again. Other ties stay in the order given.
        // Only for the kinds the cost has: the others' lists aren't read.
        let mut order: [SmallVec<[usize; 8]>; 6] = Default::default();
        let wanted = req
            .colored
            .iter()
            .enumerate()
            .fold(0u8, |w, (c, n)| w | (u8::from(*n > 0) << c));
        for (k, list) in order.iter_mut().enumerate() {
            if !kinds.contains(&k) {
                continue;
            }
            let mut named: SmallVec<[usize; 8]> = (0..srcs.len())
                .filter(|v| srcs[*v].exact & (1 << k) != 0)
                .collect();
            named.sort_by_key(|v| {
                let s = &srcs[*v];
                (s.any, s.exact.count_ones(), (s.exact & wanted).count_ones())
            });
            list.extend(named);
            if k != COLORLESS {
                list.extend(
                    (0..srcs.len()).filter(|v| srcs[*v].any && srcs[*v].exact & (1 << k) == 0),
                );
            }
        }
        let mut seen: SmallVec<[bool; 12]> = smallvec::smallvec![false; srcs.len()];
        for u in 0..kinds.len() {
            seen.iter_mut().for_each(|s| *s = false);
            if !assign(u, &kinds, &order, &mut srcs, &mut seen) {
                return None;
            }
        }
    }
    let mut tapped = Sources::new();
    for (u, k) in kinds.iter().enumerate() {
        let s = srcs.iter().find(|s| s.pays == Some(u))?;
        let mana = if *k == COLORLESS {
            Mana::Colorless
        } else {
            Mana::Colored(crate::mana::Color::ALL[*k])
        };
        tapped.push((s.id, mana));
    }
    // Generic: what is left of the pool, then the remaining sources in
    // the order given.
    let mut rest: Sources = sources
        .iter()
        .copied()
        .filter(|(id, _)| !srcs.iter().any(|s| s.pays.is_some() && s.id == *id))
        .collect();
    let mut generic = req.generic;
    let from_pool = generic.min(pool.total());
    generic -= from_pool;
    while generic > 0 {
        if rest.is_empty() {
            return None;
        }
        let (id, mana) = rest[0];
        rest.retain(|(s, _)| *s != id);
        tapped.push((id, generic_mana(mana)));
        generic -= 1;
    }
    Some(tapped)
}

impl GameState {
    /// The creatures `p` could blight (CR 701.68a): those they control that
    /// can have -1/-1 counters put on them (not Melira, Sylvok Outcast or
    /// her other creatures).
    pub(crate) fn blight_candidates(&self, p: PlayerId) -> impl Iterator<Item = ObjId> + '_ {
        self.creatures_of(p)
            .filter(|id| !self.counters_denied(*id, CounterKind::MinusOneMinusOne))
    }

    /// The creature a blight cost puts its counters on (CR 701.68a): the
    /// payer's choice of a creature they control; unanswered, the
    /// toughest.
    fn choose_blight(&mut self, p: PlayerId) -> Option<ObjId> {
        let mut cands: Vec<ObjId> = self.blight_candidates(p).collect();
        // The toughest first (the first of them, as `max_by_key` took the
        // last).
        cands.reverse();
        cands.sort_by_key(|id| {
            std::cmp::Reverse(self.characteristics(*id).map_or(0, |c| c.toughness))
        });
        self.choose_cost_picks(p, cands, 1, None, false)
            .first()
            .copied()
    }

    /// Whether `p` can pay `cost` to turn `id` face up (CR 116.2b).
    pub(in crate::engine) fn face_up_payable(
        &self,
        p: PlayerId,
        id: ObjId,
        cost: &Cost,
        sources: &Sources,
    ) -> bool {
        self.payable_for(
            p,
            sources,
            &self.special_cost(p, cost.mana.requirements(0)),
            Spend::Special(self.face_up_ways(id, cost)),
        ) && self.costs_payable(p, cost, id, PaidFor::Other)
    }

    /// What paying `cost` to turn `id` face up is, for restricted mana:
    /// `FACE_UP`, and `FACE_UP_MORPH` for a morph or megamorph cost (CR
    /// 702.37b) or a manifested card's mana cost (CR 701.40b), not a
    /// disguise cost or a cloaked card's mana cost.
    pub(super) fn face_up_ways(&self, id: ObjId, cost: &Cost) -> crate::card::SpendWays {
        use crate::card::{MorphKind, SpendWays};
        let ways = SpendWays(SpendWays::FACE_UP);
        let Some(o) = self.objects.get(id) else {
            return ways;
        };
        let with_morph = self.face_up_morph(id).unwrap_or(o.card);
        // With both a morph cost and a mana cost to turn it up for, `cost`
        // is the one or the other.
        let (by_mana, by_morph) = match self.pool.get(with_morph).morph.as_deref() {
            None => (true, false),
            Some((c, kind)) => {
                let mana = self
                    .face_up_mana_cost(id)
                    .is_some_and(|m| m.mana == cost.mana);
                let morph = !mana || c.mana == cost.mana;
                (mana, morph && *kind != MorphKind::Disguise)
            }
        };
        if by_morph || (by_mana && !self.pool.is_cloaked(o.def)) {
            ways.with(SpendWays::FACE_UP_MORPH)
        } else {
            ways
        }
    }

    /// Turn the face-down permanent `id` face up (CR 702.37e), paying its
    /// morph cost: mana (with `x` for an {X} in it), life, and the card
    /// discarded or permanent returned for it (`pick`, chosen by the
    /// player). Not `by_morph`, `cost` is a manifested card's mana cost
    /// (CR 701.40b), and megamorph adds no counter (CR 702.37b).
    pub(in crate::engine) fn pay_face_up(
        &mut self,
        p: PlayerId,
        id: ObjId,
        cost: &Cost,
        pick: Option<ObjId>,
        x: u32,
        by_morph: bool,
    ) {
        let req = self.special_cost(p, cost.mana.requirements(x));
        let sources = self.special_sources(p, self.face_up_ways(id, cost), &req);
        self.pay_from(p, &req, &sources, None);
        // "When this creature is turned face up, exile up to X ...": the
        // X paid in the disguise cost, for that trigger (CR 107.3m), as
        // an enters trigger reads the spell's X.
        if x > 0 {
            self.entered_x.retain(|(o, _)| *o != id);
            self.entered_x.push((id, x));
        }
        let (sac, discard) = if cost.discard > 0 {
            (None, pick)
        } else {
            (pick, None)
        };
        self.pay_other_costs(p, cost, id, sac, discard);
        // The permanent may have paid for itself: a face-down creature
        // that an effect makes a Bird, returned for "Morph—Return a Bird
        // you control to its owner's hand." Nothing is left to turn up.
        if self
            .objects
            .get(id)
            .is_none_or(|o| o.zone != Zone::Battlefield)
        {
            return;
        }
        self.turn_face_up(id, by_morph);
        self.log_event(crate::card::TurnEvent::TurnedFaceUp, p, 1);
    }

    /// Other untapped creatures `p` controls that could crew `vehicle`
    /// (or saddle it, with `saddle`), with the power each counts for (CR
    /// 702.122a, 702.171a; summoning sickness doesn't matter). One that
    /// can't crew Vehicles can't pay a crew cost (CR 702.122d); one that
    /// crews using its toughness, or as though its power were greater,
    /// counts that instead.
    pub(super) fn crew_candidates(
        &self,
        p: PlayerId,
        vehicle: ObjId,
        way: CrewWay,
    ) -> SmallVec<[(ObjId, u32); 4]> {
        self.creatures_of(p)
            .filter(|id| *id != vehicle && !self.objects[*id].tapped)
            .filter_map(|id| {
                let c = self.characteristics(id)?;
                if way == CrewWay::Crew && c.has(Keyword::CantCrew) {
                    return None;
                }
                let mut n = c.power();
                // A plain cost (Mossbridge Troll) counts power alone.
                for a in &c.abilities {
                    if way == CrewWay::Power {
                        break;
                    }
                    if let crate::card::AbilityDef::CrewsAs {
                        saddles,
                        toughness,
                        plus,
                    } = self.pool.ability(*a)
                        && (*saddles || way == CrewWay::Crew)
                    {
                        if *toughness {
                            n = c.toughness();
                        } else {
                            n = n.saturating_add(i32::try_from(*plus).unwrap_or(0));
                        }
                    }
                }
                Some((id, u32::try_from(n.max(0)).unwrap_or(0)))
            })
            .collect()
    }

    pub(super) fn crew_power(&self, p: PlayerId, vehicle: ObjId, way: CrewWay) -> u32 {
        self.crew_candidates(p, vehicle, way)
            .iter()
            .map(|(_, n)| n)
            .sum()
    }

    /// The creatures that crew: the weakest one strong enough alone, or
    /// else the strongest until the power suffices.
    pub(super) fn crew_choice(
        &self,
        p: PlayerId,
        vehicle: ObjId,
        need: u32,
        way: CrewWay,
    ) -> SmallVec<[ObjId; 4]> {
        let mut c = self.crew_candidates(p, vehicle, way);
        if let Some((id, _)) = c.iter().filter(|(_, n)| *n >= need).min_by_key(|(_, n)| *n) {
            return smallvec::smallvec![*id];
        }
        c.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
        let mut total = 0;
        let mut out = SmallVec::new();
        for (id, n) in c {
            if total >= need {
                break;
            }
            total += n;
            out.push(id);
        }
        out
    }

    /// The creatures `p` taps to crew or saddle `vehicle` (CR 702.122a:
    /// any number with total power `need` or more), chosen one at a time
    /// with "done" once the power suffices. Nothing is asked when every
    /// candidate is needed. Unanswered, `crew_choice`'s creatures.
    /// Only one that leaves the mana `req` payable from `sources` is
    /// offered (CR 601.2h), unless none does.
    pub(super) fn choose_crew(
        &mut self,
        p: PlayerId,
        vehicle: ObjId,
        ab: &ActivatedAbility,
        req: &ManaRequirement,
        sources: &Sources,
    ) -> SmallVec<[ObjId; 4]> {
        let (need, way) = (ab.cost.crew, CrewWay::of(ab));
        let judged = req.total() > 0;
        let pays = |st: &Self, crew: &[ObjId]| {
            !judged || st.tapping_pays(p, vehicle, ab, sources, req, crew)
        };
        let found = self.crew_picks(p, vehicle, need, way, &[], |crew| pays(self, crew));
        let judged = judged && found.is_some();
        let default = found.unwrap_or_else(|| self.crew_choice(p, vehicle, need, way));
        let mut rest: Vec<(ObjId, u32)> =
            self.crew_candidates(p, vehicle, way).into_iter().collect();
        if rest.len() <= default.len() {
            return default;
        }
        // The default's creatures first, so the first option is its next.
        rest.sort_by_key(|(id, _)| default.iter().position(|d| d == id).unwrap_or(usize::MAX));
        let mut out: SmallVec<[ObjId; 4]> = SmallVec::new();
        let mut total = 0;
        loop {
            if judged {
                rest.retain(|(c, _)| {
                    let mut with = out.clone();
                    with.push(*c);
                    self.crew_picks(p, vehicle, need, way, &with, |crew| pays(self, crew))
                        .is_some()
                });
            }
            if rest.is_empty() {
                break;
            }
            let enough = total >= need;
            let mut options: Vec<Choice> = Vec::new();
            if enough {
                options.push(Choice::Done);
            }
            options.extend(rest.iter().map(|(c, _)| cost_pick_choice(*c, false)));
            let k = self.choose_mid(p, DecisionKind::ChooseCard, options);
            if enough && k == 0 {
                break;
            }
            let (id, n) = rest.remove(k - usize::from(enough));
            total += n;
            out.push(id);
        }
        out
    }

    /// Convoke and improvise (CR 702.51, 702.126): untapped creatures (each
    /// paying one mana of its color, or generic) and untapped artifacts
    /// (generic) that may be tapped to help cast `def`; after mana
    /// sources, so they are used last. What pays generic mana alone, not
    /// {C} (CR 702.51a, 702.66a, 702.126a), is listed as `Mana::Chosen`,
    /// which no source of mana is.
    pub(in crate::engine) fn helper_sources(
        &self,
        p: PlayerId,
        keywords: KeywordSet,
        bend: u32,
    ) -> Sources {
        let convoke = keywords.contains(Keyword::Convoke);
        let improvise = keywords.contains(Keyword::Improvise);
        let mut out = Sources::new();
        // CR 702.66a: each card exiled from the graveyard pays for {1}.
        if keywords.contains(Keyword::Delve) {
            for id in &self.player(p).graveyard {
                out.push((*id, Mana::Chosen));
            }
        }
        // CR 701.67b: an additional waterbend cost's artifacts and
        // creatures pay only its own generic mana (`bend_cap`).
        if bend > 0 {
            out.extend(self.waterbend_sources(p, bend, None));
        }
        if !convoke && !improvise {
            return out;
        }
        for id in self.permanents_of(p) {
            if self.objects[id].tapped {
                continue;
            }
            let Some(c) = self.characteristics(id) else {
                continue;
            };
            if convoke && c.is_creature() {
                let mut any = false;
                for col in c.colors.iter() {
                    out.push((id, Mana::Colored(col)));
                    any = true;
                }
                if !any {
                    out.push((id, Mana::Chosen));
                }
            } else if improvise && c.types.contains(crate::card::CardType::Artifact) {
                out.push((id, Mana::Chosen));
            }
        }
        out
    }

    /// CR 701.67b: how much of a spell's generic mana its artifacts and
    /// creatures may pay: an additional waterbend cost's, and an optional
    /// one's ("you may waterbend {4}") once `cast` has chosen to pay it.
    /// `x` is the spell's X ("As an additional cost to cast this spell,
    /// waterbend {X}", CR 107.3). Cast `AltCast::Waterbend`, all of its
    /// mana value ("by waterbending {X} rather than paying its mana cost,
    /// where X is its mana value").
    pub(in crate::engine) fn bend_cap(
        def: &crate::card::CardDef,
        cast: crate::state::CastInfo,
        x: u32,
        alt: AltCast,
    ) -> u32 {
        let mut n = 0;
        if alt == AltCast::Waterbend {
            n += def.mana_cost.mana_value();
        }
        if def.additional.waterbend {
            n += def.additional.mana.requirements(x).generic;
        }
        if cast.optional_paid()
            && let Some(c) = def.optional_cost.as_deref()
            && c.waterbend
        {
            n += c.mana.requirements(0).generic;
        }
        n
    }

    /// CR 701.67a: the untapped artifacts and creatures `p` controls that
    /// may each be tapped to pay {1} of a waterbend cost, at most `cap` of
    /// them, `exclude` (a source tapping for its own {T}) left out. After
    /// mana sources, so they are used last.
    pub(in crate::engine) fn waterbend_sources(
        &self,
        p: PlayerId,
        cap: u32,
        exclude: Option<ObjId>,
    ) -> Sources {
        self.tap_helpers(p, cap, exclude, false)
    }

    /// The sources that help pay an activated ability's cost by tapping:
    /// a waterbend cost's artifacts and creatures (CR 701.67a), or with
    /// `Cost::convoke` its creatures only (Heirloom Epic). `generic` is
    /// the generic mana of the total cost. "For each generic mana in that
    /// cost": a waterbend cost's helpers pay no more than its own, with X
    /// as `x`, whatever raised the total (CR 701.67b).
    pub(in crate::engine) fn cost_tap_helpers(
        &self,
        p: PlayerId,
        cost: &crate::card::Cost,
        x: u32,
        generic: u32,
        exclude: Option<ObjId>,
    ) -> Sources {
        let cap = if cost.waterbend {
            generic.min(cost.mana.requirements(x).generic)
        } else {
            generic
        };
        self.tap_helpers(p, cap, exclude, cost.convoke)
    }

    fn tap_helpers(
        &self,
        p: PlayerId,
        cap: u32,
        exclude: Option<ObjId>,
        creatures_only: bool,
    ) -> Sources {
        let mut out = Sources::new();
        for id in self.permanents_of(p) {
            if self.objects[id].tapped || Some(id) == exclude {
                continue;
            }
            if self.characteristics(id).is_some_and(|c| {
                c.is_creature()
                    || (!creatures_only && c.types.contains(crate::card::CardType::Artifact))
            }) {
                out.push((id, Mana::Chosen));
            }
        }
        // Only `cap` of them may help: those that can't make mana instead,
        // before those that can and so pay for the rest.
        let cap = cap as usize;
        if out.len() > cap {
            let mana = self.mana_sources(p);
            out.sort_by_key(|(id, _)| {
                mana.iter().any(|(m, _)| m == id)
                    || self.has_mana_ability_now(*id)
                        && self
                            .characteristics(*id)
                            .is_some_and(|c| !self.summoning_sick(&self.objects[*id], &c))
            });
            out.truncate(cap);
        }
        out
    }

    /// The {X} and {C} in what casting `spell` costs, with the additional
    /// costs chosen (CR 601.2f; `SpendWays::of_requirement`).
    #[cold]
    #[inline(never)]
    pub(super) fn spell_cost_ways(&self, spell: ObjId) -> crate::card::SpendWays {
        let cast = self.objects[spell].cast;
        self.basis_cost_ways(&self.spell_basis(spell, 0, cast.other_cost(), cast.mode()))
    }

    /// The sources that may pay for the spell `spell` being cast.
    pub(in crate::engine) fn spell_sources(&self, spell: ObjId) -> Sources {
        let o = &self.objects[spell];
        let mut s = self.mana_sources(o.controller);
        if self.restricted_mana_possible()
            && let Some(c) = self.characteristics(spell)
            && let Some(all) = self.with_restricted(
                o.controller,
                &s,
                Spend::Spell(&c, spell, self.spell_cost_ways(spell)),
            )
        {
            s = all;
        }
        let def = self.pool.get(o.def);
        let keywords = self.spell_keywords(o.controller, def, spell).0;
        let bend = Self::bend_cap(def, o.cast, self.x_of(spell), o.alt);
        if Keyword::helps_pay(keywords) || bend > 0 {
            s.extend(self.helper_sources(o.controller, keywords, bend));
            if keywords.contains(Keyword::Delve) {
                self.spare_from_delve(&mut s, o.controller, spell, def, o.alt, self.x_of(spell));
            }
        }
        // CR 702.180b: the creature tapped for harmonize is tapped as a
        // cost, so it can't also tap for mana (the X of Nature's Rhythm).
        if let Some((_, c, _)) = self.harmonized.iter().find(|(sp, ..)| *sp == spell) {
            s.retain(|(id, _)| id != c);
        }
        s
    }

    /// Whether the permanent `id` is to leave the battlefield for a part of
    /// the cost being paid: one of `barred`'s, or chosen already for the
    /// spell being cast (bargain, casualty, "Buyback—Sacrifice a land").
    #[inline]
    pub(in crate::engine) fn to_leave(&self, id: ObjId, barred: Barred<'_>) -> bool {
        barred.leaving.contains(&id)
            || self.bargains.iter().any(|(_, s)| *s == id)
            || self.casualties.iter().any(|(_, s)| *s == id)
    }

    /// Whether the permanent `id` is to be tapped for a part of the cost
    /// being paid: one of `barred`'s, or chosen already for conspire.
    #[inline]
    pub(in crate::engine) fn to_tap(&self, id: ObjId, barred: Barred<'_>) -> bool {
        barred.tapped.contains(&id) || self.conspire_taps.iter().any(|(_, c)| *c == id)
    }

    /// Whether anything is `to_tap`.
    #[inline]
    pub(in crate::engine) fn taps_for_cost(&self, barred: Barred<'_>) -> bool {
        !barred.tapped.is_empty() || !self.conspire_taps.is_empty()
    }

    /// The sources left for the mana once the rest of the cost has what it
    /// takes (`to_leave`, `to_tap`); `None` when that is all of `sources`.
    #[inline]
    fn spare_sources(&self, sources: &[(ObjId, Mana)], barred: Barred<'_>) -> Option<Sources> {
        if barred.leaving.is_empty()
            && !self.taps_for_cost(barred)
            && self.bargains.is_empty()
            && self.casualties.is_empty()
        {
            return None;
        }
        Some(
            sources
                .iter()
                .copied()
                .filter(|(id, _)| {
                    let perm = act_unit(*id).map_or(*id, |(of, _)| of);
                    !(self.to_tap(perm, barred)
                        || self.to_leave(*id, barred) && self.sacrifices_for_mana(*id))
                })
                .collect(),
        )
    }

    /// Whether `id` has a mana ability that takes it off the battlefield
    /// (Treasure, Eldrazi Spawn, Black Lotus), or another permanent has one
    /// (Phyrexian Tower), or out of a hand (Simian
    /// Spirit Guide).
    pub(in crate::engine) fn leaves_for_mana(&self, id: ObjId) -> bool {
        match self.objects.get(id).map(|o| o.zone) {
            Some(Zone::Battlefield) => {}
            Some(Zone::Hand) => return self.exiled_for_mana(id),
            _ => return false,
        }
        self.sacrifices_for_mana(id)
            || self.altar_takes(id)
            || (self.has_mana_ability_now(id)
                && self.characteristics(id).is_some_and(|c| {
                    c.abilities.iter().any(|a| {
                        matches!(self.pool.ability(*a), AbilityDef::Activated(ab)
                            if ab.is_mana_ability() && leaves_as_cost(ab))
                    })
                }))
    }

    /// For a cost that sacrifices, returns or exiles `n` of `cands`
    /// (`first` one of them, if chosen): those of the `n` that could make
    /// mana by leaving the battlefield and must be kept for the cost, as
    /// few as will do. `None` if the mana can't be paid without them
    /// (`pays`).
    pub(in crate::engine) fn cost_reserve(
        &self,
        cands: &[ObjId],
        n: usize,
        first: Option<ObjId>,
        pays: impl Fn(&[ObjId]) -> bool,
    ) -> Option<SmallVec<[ObjId; 4]>> {
        let mut keep: SmallVec<[ObjId; 4]> = first
            .into_iter()
            .filter(|f| self.leaves_for_mana(*f))
            .collect();
        let need = n.saturating_sub(usize::from(first.is_some()));
        if need > 0 {
            let (mut own, other): (Vec<ObjId>, Vec<ObjId>) = cands
                .iter()
                .copied()
                .filter(|c| Some(*c) != first)
                .partition(|c| self.leaves_for_mana(*c));
            // A Treasure, which makes any color, is kept last.
            own.sort_by_key(|c| self.sacrifices_for_mana(*c));
            keep.extend(own.into_iter().take(need.saturating_sub(other.len())));
        }
        (keep.is_empty() || pays(&keep)).then_some(keep)
    }

    /// Whether `req` can be paid from `sources` with the permanents the
    /// cost `add` of `spell` sacrifices, returns or exiles still there to
    /// give up afterwards, `first` one of them if given, and its life and
    /// `life` more to pay.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::engine) fn chosen_cost_leaves_mana(
        &self,
        p: PlayerId,
        add: &Cost,
        spell: ObjId,
        sources: &[(ObjId, Mana)],
        req: &ManaRequirement,
        first: Option<ObjId>,
        life: u32,
    ) -> bool {
        let ps = self.player(p);
        let pays = |held: &Held| {
            let barred = Barred {
                paying: Some(Paying::Spell(spell)),
                ..held.barred(Some(spell))
            };
            self.payable_barred(p, sources, &ps.mana_pool, req, ps.life, barred)
        };
        let held = Held {
            life: life + add.life,
            ..Held::default()
        };
        self.rest_held(p, add, spell, 0, (first, None), &held, &pays)
            .is_some()
    }

    /// Whether `p` can pay a spell's additional costs (CR 601.2h): enough
    /// life (CR 119.4), other cards to discard, something to sacrifice,
    /// cards to exile from the graveyard. The spell's own card is never one
    /// of them, wherever it is cast from.
    pub(in crate::engine) fn additional_payable(
        &self,
        p: PlayerId,
        add: &Cost,
        spell: ObjId,
    ) -> bool {
        self.costs_payable(p, add, spell, PaidFor::CastOrActivate)
    }

    /// `additional_payable` for a cost of `paid_for`: "Players can't pay
    /// life or sacrifice creatures to cast spells or activate abilities."
    /// leaves one paid for anything else alone.
    pub(in crate::engine) fn costs_payable(
        &self,
        p: PlayerId,
        add: &Cost,
        spell: ObjId,
        paid_for: PaidFor,
    ) -> bool {
        let life = match paid_for {
            PaidFor::CastOrActivate => self.payable_cost_life(p),
            PaidFor::Other => self.payable_life(p),
        };
        if add.life > 0 && life < i32::try_from(add.life).unwrap_or(i32::MAX) {
            return false;
        }
        if add.discard > 0
            && self
                .discard_candidates(p, add.discard_filter.as_ref(), spell)
                .len()
                < add.discard as usize
        {
            return false;
        }
        if let Some(SacCost::Filter(f)) = &add.sacrifice
            && add.sacrifice_any == 0
            && self
                .sacrifice_candidates(p, f, spell, add.sacrifices_for(paid_for))
                .len()
                < add.chosen_count()
        {
            return false;
        }
        if let Some(g) = &add.exile_cards
            && !g.x
            && self.exile_candidates(p, g, spell).len() < g.n as usize
        {
            return false;
        }
        if let Some(b) = &add.behold
            && !self.enough_to_behold(p, b, spell)
        {
            return false;
        }
        // CR 701.68b, 701.59b.
        self.other_costs_payable(p, add, spell)
    }

    /// Whether `p` could pay `req` beside the additional cost `c` of the
    /// spell `id`, and `life` for the rest of its total cost.
    pub(in crate::engine) fn cost_option_payable(
        &self,
        p: PlayerId,
        c: &Cost,
        id: ObjId,
        sources: &Sources,
        req: ManaRequirement,
        life: u32,
    ) -> bool {
        if !self.additional_payable(p, c, id) {
            return false;
        }
        // "tap any number of untapped creatures you control": none is
        // payable too (X 0).
        if let (true, Some(SacCost::Filter(f))) = (c.taps_chosen(), &c.sacrifice)
            && c.sacrifice_any == 0
        {
            let pays = |picks: &SmallVec<[ObjId; 4]>| {
                let paying = Some(Paying::Spell(id));
                self.payable_tapping_for(p, sources, &req, picks, life + c.life, paying)
            };
            let Some(picks) =
                self.tap_picks_where(p, f, id, false, c.chosen_count(), None, sources, pays)
            else {
                return false;
            };
            return pays(&picks);
        }
        let paying = Some(Paying::Spell(id));
        self.payable_tapping_for(p, sources, &req, &[], life + c.life, paying)
            && self.chosen_cost_leaves_mana(p, c, id, sources, &req, None, life)
    }

    /// The permanents a "tap two untapped creatures you control" cost of
    /// `source` taps (CR 118.3): `first` if chosen, then the engine's
    /// pick of the rest, preferring ones that make no mana (in `sources`)
    /// so the mana can still be paid. `None` if there aren't `n`. The
    /// source isn't one of them when its own {T} is also paid
    /// (`skip_source`).
    #[allow(clippy::too_many_arguments)]
    pub(in crate::engine) fn tap_picks(
        &self,
        p: PlayerId,
        f: &crate::card::ObjFilter,
        source: ObjId,
        skip_source: bool,
        n: usize,
        first: Option<ObjId>,
        sources: &Sources,
    ) -> Option<SmallVec<[ObjId; 4]>> {
        let mut cands = self.sacrifice_candidates(p, f, source, None);
        if skip_source {
            cands.retain(|c| *c != source);
        }
        let mut picks: SmallVec<[ObjId; 4]> = SmallVec::new();
        if let Some(c) = first {
            if !cands.contains(&c) {
                return None;
            }
            picks.push(c);
        }
        // A plain mana source, or one with a mana ability payment may
        // activate (Boros Garrison's "{T}: Add {R}{W}").
        let makes_mana = |c: &ObjId| {
            sources.iter().any(|(s, _)| s == c)
                || (self.ability_mana_possible() && self.has_mana_ability_now(*c))
        };
        // Stable: the permanents' order otherwise.
        cands.sort_by_key(makes_mana);
        for c in cands {
            if picks.len() >= n {
                break;
            }
            if !picks.contains(&c) {
                picks.push(c);
            }
        }
        (picks.len() >= n).then_some(picks)
    }

    pub(in crate::engine) fn choose_cost_picks(
        &mut self,
        p: PlayerId,
        mut cands: Vec<ObjId>,
        n: usize,
        first: Option<ObjId>,
        sacrifice: bool,
    ) -> SmallVec<[ObjId; 4]> {
        let mut picks: SmallVec<[ObjId; 4]> = first.into_iter().collect();
        cands.retain(|c| !picks.contains(c));
        while picks.len() < n && !cands.is_empty() {
            let k = if cands.len() <= n - picks.len() || self.interchangeable(&cands) {
                0
            } else {
                let options: Vec<Choice> = cands
                    .iter()
                    .map(|c| cost_pick_choice(*c, sacrifice))
                    .collect();
                self.choose_mid(p, DecisionKind::ChooseCard, options)
            };
            picks.push(cands.remove(k));
        }
        picks
    }

    /// The permanents a cost taps (`tap_picks`), chosen by the paying
    /// player one at a time. Only a pick that leaves the rest of the cost
    /// payable is offered (`ok`: the mana, with those permanents tapped):
    /// with at most twelve left to choose from, any pick some choice of
    /// the rest completes; with more, a pick completed by the engine's
    /// own picks, then the candidates that make no mana. When the cost
    /// can't be paid with the engine's own pick, nothing is asked.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::engine) fn choose_tap_picks(
        &mut self,
        p: PlayerId,
        f: &crate::card::ObjFilter,
        source: ObjId,
        skip_source: bool,
        n: usize,
        first: Option<ObjId>,
        sources: &Sources,
        ok: impl Fn(&Self, &SmallVec<[ObjId; 4]>) -> bool,
    ) -> SmallVec<[ObjId; 4]> {
        let Some(default) =
            self.tap_picks_where(p, f, source, skip_source, n, first, sources, |x| {
                ok(self, x)
            })
        else {
            return SmallVec::new();
        };
        let mut cands = self.sacrifice_candidates(p, f, source, None);
        cands.retain(|c| !(skip_source && *c == source));
        if cands.len() <= n || !ok(self, &default) {
            return default;
        }
        // The order a greedy completion tries the rest in: the engine's
        // picks, then those that make no mana, then the others.
        let makes_mana = |c: &ObjId| sources.iter().any(|(s, _)| s == c);
        cands.sort_by_key(|c| (!default.contains(c), makes_mana(c)));
        let mut picks: SmallVec<[ObjId; 4]> = first.into_iter().collect();
        while picks.len() < n {
            let free: Vec<ObjId> = cands
                .iter()
                .copied()
                .filter(|c| !picks.contains(c))
                .collect();
            let need = n - picks.len();
            // A pick is offered if some choice of the rest still pays.
            let completes = |c: ObjId| {
                let rest: Vec<ObjId> = free.iter().copied().filter(|x| *x != c).collect();
                if rest.len() > 12 {
                    let mut all = picks.clone();
                    all.push(c);
                    all.extend(rest.iter().copied().take(need - 1));
                    return ok(self, &all);
                }
                (0u32..(1u32 << rest.len())).any(|mask| {
                    if mask.count_ones() as usize != need - 1 {
                        return false;
                    }
                    let mut all = picks.clone();
                    all.push(c);
                    all.extend(
                        rest.iter()
                            .enumerate()
                            .filter(|(i, _)| mask >> i & 1 == 1)
                            .map(|(_, x)| *x),
                    );
                    ok(self, &all)
                })
            };
            let offered: Vec<ObjId> = free.iter().copied().filter(|c| completes(*c)).collect();
            if offered.is_empty() {
                return default;
            }
            let k = if offered.len() == 1 || free.len() == need || self.interchangeable(&offered) {
                0
            } else {
                let options: Vec<Choice> = offered
                    .iter()
                    .map(|c| cost_pick_choice(*c, false))
                    .collect();
                self.choose_mid(p, DecisionKind::ChooseCard, options)
            };
            picks.push(offered[k]);
        }
        picks
    }

    /// `tap_picks`, but where its pick fails `ok` (the mana can't be paid
    /// with what is left, because the permanents it taps are the ones that
    /// make the needed mana), another choice of the same number that passes
    /// (CR 118.3: the player chooses what to tap). The search runs only
    /// when the first pick fails: every choice over at most twelve
    /// candidates, a greedy one over more (`tap_picks_greedy`); with none
    /// passing, the first pick.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::engine) fn tap_picks_where(
        &self,
        p: PlayerId,
        f: &crate::card::ObjFilter,
        source: ObjId,
        skip_source: bool,
        n: usize,
        first: Option<ObjId>,
        sources: &Sources,
        ok: impl Fn(&SmallVec<[ObjId; 4]>) -> bool,
    ) -> Option<SmallVec<[ObjId; 4]>> {
        let picks = self.tap_picks(p, f, source, skip_source, n, first, sources)?;
        if ok(&picks) {
            return Some(picks);
        }
        let mut cands = self.sacrifice_candidates(p, f, source, None);
        cands.retain(|c| !(skip_source && *c == source) && Some(*c) != first);
        let need = n.saturating_sub(usize::from(first.is_some()));
        if cands.len() > 12 {
            return Some(
                self.tap_picks_greedy(first, cands, need, sources, &ok)
                    .unwrap_or(picks),
            );
        }
        for mask in 0u32..(1u32 << cands.len()) {
            if mask.count_ones() as usize != need {
                continue;
            }
            let mut alt: SmallVec<[ObjId; 4]> = first.into_iter().collect();
            alt.extend(
                cands
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| mask >> i & 1 == 1)
                    .map(|(_, c)| *c),
            );
            if ok(&alt) {
                return Some(alt);
            }
        }
        Some(picks)
    }

    /// `tap_picks_where` over more than twelve candidates, too many to
    /// try every choice: those that make no mana first, then the mana
    /// sources by how little they can make (a land or creature with one
    /// color before Birds of Paradise, a source for each color it makes);
    /// if that pick fails `ok`, each pick swapped for another candidate in
    /// turn. `None` if no pick tried passes.
    fn tap_picks_greedy(
        &self,
        first: Option<ObjId>,
        mut cands: Vec<ObjId>,
        need: usize,
        sources: &Sources,
        ok: &impl Fn(&SmallVec<[ObjId; 4]>) -> bool,
    ) -> Option<SmallVec<[ObjId; 4]>> {
        let weight = |c: &ObjId| -> u32 {
            sources
                .iter()
                .filter(|(s, _)| s == c)
                .map(|(_, m)| match m {
                    Mana::Any => 5,
                    Mana::Colored(_) | Mana::Colorless | Mana::Chosen => 1,
                })
                .sum::<u32>()
                + u32::from(self.ability_mana_possible() && self.has_mana_ability_now(*c))
        };
        cands.sort_by_key(weight);
        let base = usize::from(first.is_some());
        let mut alt: SmallVec<[ObjId; 4]> = first.into_iter().collect();
        alt.extend(cands.iter().copied().take(need));
        if alt.len() < base + need {
            return None;
        }
        if ok(&alt) {
            return Some(alt);
        }
        for i in base..alt.len() {
            for d in cands.iter().copied().filter(|d| !alt.contains(d)) {
                let mut swapped = alt.clone();
                swapped[i] = d;
                if ok(&swapped) {
                    return Some(swapped);
                }
            }
        }
        None
    }

    /// Cards in `p`'s graveyard a "exile a creature card from your
    /// graveyard" cost of `source` could exile, oldest first.
    pub(in crate::engine) fn exile_candidates(
        &self,
        p: PlayerId,
        g: &crate::card::GraveExile,
        source: ObjId,
    ) -> SmallVec<[ObjId; 8]> {
        let filter = g.filter.as_ref();
        // "two other cards named Say Its Name": the name the source has.
        let filled = filter
            .filter(|f| f.same.is_some())
            .map(|f| self.with_same_of(f, Some(source)));
        let filter = filled.as_ref().or(filter);
        // "from a graveyard": every player's, the payer's first.
        let others: SmallVec<[PlayerId; 4]> = if g.any {
            self.players_in_game().filter(|q| *q != p).collect()
        } else {
            SmallVec::new()
        };
        // "Exile three artifact cards from your graveyard: Return this card
        // from your graveyard to your hand." (Salvage Titan's ruling): the
        // card whose ability it is may be one of them. A spell cast from
        // there isn't, nor is a card the cost exiles besides.
        let itself = self.objects.get(source).is_some_and(|o| {
            o.zone == Zone::Graveyard
                && self.pool.get(o.def).ability_ids.iter().any(|a| {
                    matches!(self.pool.ability(*a), AbilityDef::Activated(ab)
                        if ab.from_graveyard
                            && !ab.cost.exile_self
                            && !ab.cost.exile_this
                            && ab.cost.exile_cards.as_deref() == Some(g))
                })
        });
        let mut out: SmallVec<[ObjId; 8]> = std::iter::once(p)
            .chain(others)
            .flat_map(|q| self.player(q).graveyard.iter().copied())
            .filter(|id| {
                // A Treasure just sacrificed for mana is no card (CR 108.2b).
                (*id != source || itself)
                    && self.objects[*id].kind == ObjKind::Card
                    && filter.is_none_or(|f| {
                        self.characteristics(*id)
                            .is_some_and(|c| f.matches(*id, p, &c, Some(source), Some(p)))
                    })
            })
            .collect();
        // Itself last: exiled, it doesn't do what the ability says.
        if itself && let Some(i) = out.iter().position(|id| *id == source) {
            let this = out.remove(i);
            out.push(this);
        }
        out
    }

    /// Which of `spell`'s two additional costs its caster could pay
    /// (CR 601.2b): `Mode(0)` the first, `Mode(1)` the other.
    pub(in crate::engine) fn additional_cost_options(&self, spell: ObjId) -> Vec<Choice> {
        let o = &self.objects[spell];
        let def = self.pool.get(o.def);
        let sources = self.spell_sources(spell);
        // "... as though it had flash if you behold a Dragon as an
        // additional cost": cast when a sorcery couldn't have been, the
        // behold is the cost (Molten Exhale).
        let must_first = def.flash_with_additional && !self.sorcery_time(o.controller, Some(spell));
        // Beside a granted alternative cost that takes a permanent too
        // (CR 118.9d), whose emerge that permanent makes cheaper.
        let granted = (o.alt == AltCast::Granted)
            .then(|| self.granted_alt_rest(spell))
            .flatten()
            .filter(|g| g.sacrifice.is_some());
        let emerge = granted.is_some() && self.granted_emerge(spell);
        let changers = self.cost_changers();
        let way = self.way_life(&self.spell_basis(spell, 0, false, 0), &changers);
        let sneak = o.alt == AltCast::Sneak;
        std::iter::once(&def.additional)
            .chain(def.additional_or.as_deref())
            .enumerate()
            .filter(|(i, _)| !(must_first && *i == 1))
            // Beheld, the spell needs the targets only it has then (CR
            // 601.2c).
            .filter(|(i, _)| {
                *i == 1
                    || !def.behold_optional()
                    || self.targets_available(o.controller, def.kicked_cast_targets(), Some(spell))
            })
            .filter(|(_, c)| !sneak || !self.sneak_returns(o.controller, c, spell).is_empty())
            .filter(|(i, c)| {
                let req = self.open_requirements_as(spell, *i == 1, o.cast.mode());
                if let Some(g) = &granted {
                    if !self.payable_beside(o.controller, g, c, spell) {
                        return false;
                    }
                    if emerge && let Some(SacCost::Filter(f)) = &g.sacrifice {
                        let printed = self.printed_elsewhere(o.def);
                        let spend =
                            Spend::Spell(&printed, spell, crate::card::SpendWays::default());
                        let basis = self.open_basis(spell, 0, *i == 1, o.cast.mode());
                        return !self
                            .emerge_options(&basis, &changers, f, &sources, spend, way + c.life)
                            .is_empty();
                    }
                }
                self.cost_option_payable(o.controller, c, spell, &sources, req, way)
                    && self.spares_rider(spell, c)
            })
            .map(|(i, _)| Choice::Mode(i))
            .collect()
    }

    /// The permanents `spell`'s caster could tap first for its "tap two
    /// untapped creatures you control" additional cost `add`, leaving the
    /// mana payable.
    pub(in crate::engine) fn tap_first_options(&self, spell: ObjId, add: &Cost) -> Vec<ObjId> {
        let Some(SacCost::Filter(f)) = &add.sacrifice else {
            return Vec::new();
        };
        // "tap any number of untapped creatures you control": X of them.
        let n = if add.sacrifice_any > 0 {
            self.x_of(spell) as usize
        } else {
            add.chosen_count()
        };
        let p = self.objects[spell].controller;
        let sources = self.spell_sources(spell);
        let req = self.spell_requirements(spell, self.x_of(spell));
        let life = self.spell_life(spell);
        self.sacrifice_candidates(p, f, spell, None)
            .into_iter()
            .filter(|c| {
                let pays = |picks: &SmallVec<[ObjId; 4]>| {
                    let paying = Some(Paying::Spell(spell));
                    self.payable_tapping_for(p, &sources, &req, picks, life, paying)
                };
                self.tap_picks_where(p, f, spell, false, n, Some(*c), &sources, pays)
                    .is_some_and(|picks| pays(&picks))
            })
            .collect()
    }

    pub(in crate::engine) fn discard_candidates(
        &self,
        p: PlayerId,
        filter: Option<&crate::card::ObjFilter>,
        source: ObjId,
    ) -> Vec<ObjId> {
        // Grandeur: "Discard another card named ~" (the source's name).
        let filled = filter
            .filter(|f| f.same.is_some())
            .map(|f| self.with_same_of(f, Some(source)));
        let filter = filled.as_ref().or(filter);
        let mut cands: Vec<ObjId> = self
            .player(p)
            .hand
            .iter()
            .copied()
            .filter(|id| {
                *id != source
                    && filter.is_none_or(|f| {
                        self.characteristics(*id)
                            .is_some_and(|c| f.matches(*id, p, &c, Some(source), Some(p)))
                            && self.status_ok(f, *id)
                    })
            })
            .collect();
        // "Discard two nonland cards with the same name" (Sphinx of the
        // Chimes): only a card with a namesake among the others.
        if filter.is_some_and(|f| f.status.same_name) {
            let names: Vec<crate::card::NameId> = cands
                .iter()
                .map(|id| self.pool.def_name(self.objects[*id].def))
                .collect();
            let keep: Vec<bool> = names
                .iter()
                .map(|n| {
                    names
                        .iter()
                        .filter(|m| self.pool.shares_name(**m, *n))
                        .count()
                        > 1
                })
                .collect();
            let mut k = keep.into_iter();
            cands.retain(|_| k.next().unwrap_or(false));
        }
        cands
    }

    /// Whether `spell`'s caster could pay `c`, a mode's cost
    /// (`mode_cost_for`): enough permanents and cards, life, and energy.
    pub(super) fn mode_cost_payable(&self, spell: ObjId, c: &Cost) -> bool {
        let p = self.objects[spell].controller;
        if let Some(SacCost::Filter(f)) = &c.sacrifice
            && self
                .sacrifice_candidates(p, f, spell, c.sacrifices_for(PaidFor::CastOrActivate))
                .len()
                < c.chosen_count()
        {
            return false;
        }
        if c.discard > 0
            && self
                .discard_candidates(p, c.discard_filter.as_ref(), spell)
                .len()
                < c.discard as usize
        {
            return false;
        }
        i64::from(c.life) <= i64::from(self.payable_cost_life(p))
            && c.energy <= self.player(p).energy
            && self.other_costs_payable(p, c, spell)
            && self.spares_rider(spell, c)
    }

    /// The permanent and the card that pay `own`, `spell`'s own additional
    /// cost, beside another cost that took what the cast chose (CR
    /// 118.9d): the caster's choice of each.
    pub(super) fn choose_own_picks(
        &mut self,
        spell: ObjId,
        own: &Cost,
        sacrifice: &mut Option<ObjId>,
        discard: &mut Option<ObjId>,
    ) {
        let caster = self.objects[spell].controller;
        if let Some(SacCost::Filter(f)) = &own.sacrifice
            && (own.sacrifice_any == 0 || self.x_of(spell) > 0)
        {
            let paid_for = own.sacrifices_for(PaidFor::CastOrActivate);
            let cands = self.sacrifice_candidates_own(caster, f, spell, paid_for);
            let given_up = paid_for.is_some();
            *sacrifice = self
                .choose_cost_picks(caster, cands, 1, None, given_up)
                .first()
                .copied();
        }
        if own.discard > 0 && discard.is_none() {
            let cands = self.discard_candidates(caster, own.discard_filter.as_ref(), spell);
            *discard = self
                .choose_cost_picks(caster, cands, 1, None, false)
                .first()
                .copied();
        }
    }

    pub(in crate::engine) fn kicker_payable(&self, spell: ObjId) -> bool {
        let cast = self.objects[spell].cast;
        self.kicker_payable_as(&self.open_basis(spell, 0, cast.other_cost(), cast.mode()))
    }

    /// Whether the kicker could be paid on top of what the spell costs cast
    /// `b`'s way, which may still be only on offer.
    pub(in crate::engine) fn kicker_payable_as(&self, b: &CostBasis) -> bool {
        let (p, def, spell) = (b.p, b.def, b.id);
        if def.kicker.is_none() {
            return false;
        }
        // Two kickers are chosen together (`kicker2_options`).
        if def.kicker2.is_some() {
            return false;
        }
        // "Kicker—Sacrifice two lands.": enough to sacrifice (or return),
        // and the life to pay (CR 119.4).
        if let Some(c) = def.kicker_cost.as_deref() {
            if let Some(SacCost::Filter(f)) = &c.sacrifice
                && self
                    .sacrifice_candidates(p, f, spell, c.sacrifices_for(PaidFor::CastOrActivate))
                    .len()
                    < c.chosen_count()
            {
                return false;
            }
            if c.life > 0 && i64::from(c.life) > i64::from(self.payable_cost_life(p))
                || !self.other_costs_payable(p, c, spell)
            {
                return false;
            }
        }
        // On top of what the spell costs the way it is cast (`cost_of`:
        // nothing for a spell cast without paying its mana cost, CR
        // 118.9), not its mana cost.
        // "Kicker {X}. X can't be 0." (Thieving Skydiver): X of 1 at least.
        let mut kicked = CostBasis {
            x: b.x.max(u32::from(def.kicker_x_nonzero)),
            ..*b
        };
        kicked.cast.set_kicked(true);
        let req = self.cost_of(&kicked, &self.cost_changers());
        // "Kicker—Tap an untapped Vampire you control.": not one the mana
        // needs (CR 601.2h).
        if let Some(c) = def.kicker_cost.as_deref() {
            let life = self.way_life(&kicked, &self.cost_changers()) + def.additional.life;
            let mut sources = self.mana_sources(p);
            sources.extend(self.cost_helpers(p, spell));
            // Nor a Treasure sacrificed for the kicker, nor the life it
            // takes; mana only for some spells is judged below.
            if !self.cost_option_payable(p, c, spell, &sources, req, life)
                && (c.taps_chosen() || self.payable_tapping(p, &sources, &req, &[], 0))
            {
                return false;
            }
        }
        self.kicker_req_payable(p, spell, req)
    }

    /// `spell_requirements` for `spell` (being cast) with one more optional
    /// cost chosen by `choose`: CR 601.2f adds every additional cost before
    /// any reduction, so a reduction the mana cost has no generic mana for
    /// (Ruby Medallion and Burst Lightning's {R}) comes off the kicker.
    /// Flashback pays them too (CR 702.34a replaces the mana cost only).
    /// A reduction a target still to be chosen could bring (Killian, Ink
    /// Duelist) counts.
    pub(in crate::engine) fn requirements_with(
        &self,
        spell: ObjId,
        choose: impl FnOnce(&mut crate::state::CastInfo),
    ) -> ManaRequirement {
        let cast = self.objects[spell].cast;
        let mut basis = self.open_basis(spell, 0, cast.other_cost(), cast.mode());
        choose(&mut basis.cast);
        self.cost_of(&basis, &self.cost_changers())
    }

    /// `kicked_payable` for `req`, `spell`'s cost with a kicker, less the
    /// generic mana the cost changes of kicked spells (Vine Gecko) would
    /// take off once it is kicked (CR 601.2f: the total cost, kicker
    /// included).
    fn kicker_req_payable(&self, p: PlayerId, spell: ObjId, mut req: ManaRequirement) -> bool {
        let off = self.kicked_discount(spell);
        if off > 0 {
            req.generic = req.generic.saturating_sub(off);
        }
        self.kicked_payable(p, spell, &req)
    }

    /// `spell_payable` for `spell` as it would be kicked: mana spent only
    /// on kicked spells ("Spend this mana only to cast kicked spells.")
    /// counts toward a kicker not yet chosen (CR 601.2b, 702.33d).
    fn kicked_payable(&self, p: PlayerId, spell: ObjId, req: &ManaRequirement) -> bool {
        let helpers = self.cost_helpers(p, spell);
        let life = self.cast_life(spell);
        if helpers.is_empty() && !self.restricted_mana_possible() && life == 0 {
            return self.can_pay(p, req);
        }
        let Some(c) = self.characteristics(spell) else {
            return false;
        };
        let mut sources = self.mana_sources(p);
        sources.extend(helpers);
        self.payable_for_with(
            p,
            &sources,
            req,
            Spend::Kicking(&c, spell, crate::card::SpendWays::default()),
            life,
        )
    }

    /// Whether `spell` (being cast) has a buyback cost its caster could pay
    /// on top of its cost and any kicker (CR 702.27).
    pub(in crate::engine) fn buyback_payable(&self, spell: ObjId) -> bool {
        let o = &self.objects[spell];
        let def = self.pool.get(o.def);
        if def.buyback.is_none() {
            return false;
        }
        if def.buyback_sacrifice.is_some() && self.buyback_options(spell).is_empty() {
            return false;
        }
        // "Buyback—Discard two cards.": that many other cards in hand.
        if def.buyback_discard > 0
            && self.discard_candidates(o.controller, None, spell).len()
                < usize::from(def.buyback_discard)
        {
            return false;
        }
        let req = self.requirements_with(spell, |c| c.set_bought_back(true));
        self.spell_payable(o.controller, spell, &req)
    }

    /// Whether `spell` (being cast) has an offspring cost its caster could
    /// pay on top of its cost (CR 702.175a).
    pub(in crate::engine) fn offspring_payable(&self, spell: ObjId) -> bool {
        let o = &self.objects[spell];
        let def = self.pool.get(o.def);
        if def.offspring.is_none() {
            return false;
        }
        let req = self.requirements_with(spell, |c| c.set_offspring(true));
        self.spell_payable(o.controller, spell, &req)
    }

    /// "Kicker {R} and/or {W}" (CR 702.33f): which of `spell`'s two
    /// kickers its caster could pay on top of its cost, as kick counts (0
    /// neither, 1 the first, 2 the second, 3 both); empty for a spell
    /// without two kickers.
    pub(in crate::engine) fn kicker2_options(&self, spell: ObjId) -> Vec<u32> {
        let o = &self.objects[spell];
        let def = self.pool.get(o.def);
        if def.kicker.is_none() || def.kicker2.is_none() {
            return Vec::new();
        }
        let mut out = vec![0];
        for mask in 1..=3u32 {
            let req = self.requirements_with(spell, |c| c.set_kicks(mask));
            if self.kicker_req_payable(o.controller, spell, req) {
                out.push(mask);
            }
        }
        out
    }

    /// How many times `spell`'s caster could pay its multikicker cost on
    /// top of its cost (CR 702.33c), at most `CastInfo::MOST_TIMES`.
    pub(in crate::engine) fn multikicker_max(&self, spell: ObjId) -> u32 {
        let o = &self.objects[spell];
        let def = self.pool.get(o.def);
        if def.multikicker.is_none() {
            return 0;
        }
        let mut n = 0;
        while n < crate::state::CastInfo::MOST_TIMES {
            let req = self.requirements_with(spell, |c| c.set_kicks(n + 1));
            if !self.kicker_req_payable(o.controller, spell, req) {
                break;
            }
            n += 1;
        }
        n
    }

    /// How many times `spell`'s caster could pay the cost of the
    /// `instance`th of its replicates on top of its cost (CR 702.56a), at
    /// most `CastInfo::MOST_TIMES`.
    pub(in crate::engine) fn replicate_max(&self, spell: ObjId, instance: u8) -> u32 {
        let o = &self.objects[spell];
        let def = self.pool.get(o.def);
        let mut n = 0;
        // "Replicate—Pay {E}{E}{E}.": no more times than the energy pays.
        let cap = match def.replicate_energy {
            e if e == 0 || instance > 0 => crate::state::CastInfo::MOST_TIMES,
            e => (self.player(o.controller).energy / u32::from(e))
                .min(crate::state::CastInfo::MOST_TIMES),
        };
        while n < cap {
            let cast = self.objects[spell].cast;
            let basis = ways::CostBasis {
                weighed: ways::Weighed::Replicate(instance, n + 1),
                ..self.open_basis(spell, 0, cast.other_cost(), cast.mode())
            };
            let req = self.cost_of(&basis, &self.cost_changers());
            if !self.kicked_payable(o.controller, spell, &req) {
                break;
            }
            n += 1;
        }
        n
    }

    /// CR 702.138a, 601.2h: "Exile any number of other cards from your
    /// graveyard with `types` or more card types among them" (Nethergoyf).
    /// The payer picks each card until the types among those picked are
    /// enough, then any more, or done (`choose done` in scenarios).
    /// Unscripted, each pick is the card adding the most types not yet
    /// covered, stopping as soon as there are enough.
    #[cold]
    #[inline(never)]
    pub(super) fn pay_escape_types(&mut self, p: PlayerId, spell: ObjId, types: u8) {
        let mut cands: Vec<ObjId> = self
            .player(p)
            .graveyard
            .iter()
            .copied()
            .filter(|c| *c != spell)
            .collect();
        let mut have = crate::card::TypeSet::default();
        while !cands.is_empty() {
            let enough = have.len() >= u32::from(types);
            // The cards adding the most new types first (a stable sort:
            // graveyard order among equals).
            cands.sort_by_key(|c| {
                let t = self.card_types(&self.objects[*c]);
                std::cmp::Reverse(t.union(have).len() - have.len())
            });
            let mut options: Vec<Choice> = Vec::new();
            if enough {
                options.push(Choice::Done);
            }
            options.extend(cands.iter().map(|c| cost_pick_choice(*c, false)));
            let k = self.choose_mid(p, DecisionKind::ChooseCard, options);
            if enough && k == 0 {
                break;
            }
            let id = cands.remove(k - usize::from(enough));
            have = have.union(self.card_types(&self.objects[id]));
            self.move_object(id, Zone::Exile, true);
        }
    }

    /// The choices of the first permanent an activated ability's "tap two
    /// untapped Beasts you control" cost taps (CR 602.2b, 118.3): each
    /// with enough others (not the source when its own {T} is paid too)
    /// that the mana can still be paid without them.
    #[cold]
    #[inline(never)]
    pub(super) fn tap_cost_options(
        &self,
        p: PlayerId,
        ab: &ActivatedAbility,
        source: ObjId,
        sources: &Sources,
    ) -> Vec<Option<ObjId>> {
        let Some(SacCost::Filter(f)) = &ab.cost.sacrifice else {
            return Vec::new();
        };
        let n = ab.cost.chosen_count();
        let req = self.activation_mana(source, ab, p);
        let mut cands = self.sacrifice_candidates(p, f, source, None);
        if ab.cost.tap {
            cands.retain(|c| *c != source);
        }
        let pays =
            |picks: &SmallVec<[ObjId; 4]>| self.tap_cost_pays(p, ab, source, sources, &req, picks);
        cands
            .iter()
            .copied()
            .filter(|c| {
                self.tap_picks_where(p, f, source, ab.cost.tap, n, Some(*c), sources, pays)
                    .is_some_and(|picks| pays(&picks))
            })
            .map(Some)
            .collect()
    }

    /// Whether an activated ability's mana `req` can still be paid with
    /// `picks` tapped for its "tap two untapped Beasts you control" cost.
    pub(super) fn tap_cost_pays(
        &self,
        p: PlayerId,
        ab: &ActivatedAbility,
        source: ObjId,
        sources: &Sources,
        req: &ManaRequirement,
        picks: &SmallVec<[ObjId; 4]>,
    ) -> bool {
        // The source tapped for {T} makes no mana either (Heap Gate: "{1},
        // {T}, Tap an untapped Gate you control"); without it, the outer
        // check stands.
        let mut picks = picks.clone();
        if ab.cost.tap {
            picks.push(source);
        }
        *req == ManaRequirement::default()
            || !picks.iter().any(|x| {
                // A pick that makes mana by an activated ability (Ring
                // of the Lucii) is no plain source, but payment would
                // have used it.
                (*x != source || !ab.cost.tap)
                    && (sources.iter().any(|(s, _)| s == x) || self.has_mana_ability_now(*x))
            })
            || self.tapping_pays(p, source, ab, sources, req, &picks)
    }

    /// How a static ability lets the controller of `source` spend mana to
    /// activate its abilities (`SpellGrant::spend_abilities`).
    #[cold]
    #[inline(never)]
    pub(super) fn activation_spend(&self, source: ObjId) -> crate::card::SpendAs {
        let mut spend = crate::card::SpendAs::Normal;
        let Some(obj) = self.objects.get(source) else {
            return spend;
        };
        let p = obj.controller;
        let Some(chars) = self.characteristics(source) else {
            return spend;
        };
        for src in self.cost_changers() {
            let o = &self.objects[src];
            for a in self.own_abilities(src) {
                if let AbilityDef::CostChange(cc) = self.pool.ability(*a)
                    && let Some(g) = &cc.grant
                    && g.spend_abilities
                    && match cc.whose {
                        crate::card::Who::Any => true,
                        crate::card::Who::You => p == o.controller,
                        crate::card::Who::Opponents => p != o.controller,
                    }
                    && cc
                        .spells
                        .matches(source, p, &chars, Some(src), Some(o.controller))
                {
                    spend = spend.or(g.spend);
                }
            }
        }
        spend
    }

    /// Whether the activated ability on the stack as `obj` could be paid
    /// for with `t` as its next target.
    pub(in crate::engine) fn ability_target_payable(&self, obj: ObjId, t: Target) -> bool {
        let o = &self.objects[obj];
        let Some(sa) = o.ability else { return true };
        let AbilityDef::Activated(ab) = self.pool.ability(sa.ability) else {
            return true;
        };
        // With earlier targets chosen, `t` is a later one.
        let mut targets = o.targets.clone();
        targets.push(t);
        let x = self.x_of(obj);
        let mut req = self.activation_mana_x(sa.source, ab, x, o.controller, &targets);
        self.reduce_for_targets(o.controller, sa.source, ab, &targets, &mut req);
        let mut sources = self.ability_sources(o.controller, sa.source, ab);
        if ab.cost.tap {
            sources.retain(|(s, _)| !source_is(*s, sa.source));
        }
        self.ability_rest_payable(o.controller, sa.source, ab, x, (None, None), &sources, &req)
    }

    /// The creatures `spell`, being cast for its emerge cost, could
    /// sacrifice and still be paid for.
    pub(in crate::engine) fn emerge_sacrifices(
        &self,
        spell: ObjId,
        f: &crate::card::ObjFilter,
    ) -> Vec<ObjId> {
        let o = &self.objects[spell];
        let sources = self.spell_sources(spell);
        let basis = self.spell_basis(spell, self.x_of(spell), o.cast.other_cost(), o.cast.mode());
        let printed = self.printed_elsewhere(o.def);
        self.emerge_options(
            &basis,
            &self.cost_changers(),
            f,
            &sources,
            Spend::Spell(&printed, spell, crate::card::SpendWays::default()),
            self.spell_life(spell),
        )
    }

    /// The creatures an emerge or offering cost, cast `b`'s way, could be
    /// paid with by sacrificing, `life` paid beside it: each lowers the cost
    /// (CR 702.119a, 702.48c) before a minimum applies to it (Trinisphere,
    /// CR 601.2f). It may tap for mana first: mana abilities are activated
    /// before costs are paid (CR 601.2g-h). One whose mana ability
    /// sacrifices it pays one or the other, as `finish_cast` has it.
    pub(super) fn emerge_options(
        &self,
        b: &CostBasis,
        changers: &[ObjId],
        f: &crate::card::ObjFilter,
        sources: &Sources,
        spend: Spend,
        life: u32,
    ) -> Vec<ObjId> {
        let (p, spell) = (b.p, b.id);
        let ps = self.player(p);
        self.sacrifice_candidates(p, f, spell, Some(PaidFor::CastOrActivate))
            .into_iter()
            .filter(|c| {
                if self.characteristics(*c).is_none() {
                    return false;
                }
                let given = CostBasis {
                    given: Some(*c),
                    ..*b
                };
                let req = self.cost_of(&given, changers);
                let all = self.with_restricted(p, sources, spend.paying(&req));
                let barred = Barred {
                    source: Some(spell),
                    leaving: &[*c],
                    life,
                    paying: Some(Paying::Spend(spend.paying(&req))),
                    ..Barred::default()
                };
                let from = all.as_ref().unwrap_or(sources);
                self.payable_barred(p, from, &ps.mana_pool, &req, ps.life, barred)
            })
            .collect()
    }

    /// Permanents `p` could sacrifice for a "sacrifice a ..." cost of
    /// `source`.
    /// The totals of mana values (below 64, as bits) some nonempty set of
    /// `p`'s permanents matching `f` has: "Exile one or more other
    /// artifacts you control with total mana value X".
    pub(super) fn cost_mv_totals(
        &self,
        p: PlayerId,
        f: &crate::card::ObjFilter,
        source: ObjId,
    ) -> u64 {
        let mut sums: u64 = 0;
        for c in self.sacrifice_candidates(p, f, source, None) {
            let mv = self.mana_value(&self.objects[c]);
            if mv < 64 {
                sums |= (sums << mv) | (1u64 << mv);
            }
        }
        sums
    }

    /// For "Exile one or more ... with total mana value X": `p` chooses
    /// the permanents one at a time, each pick leaving a total the rest
    /// can still make exactly (CR 602.2b); once the total is made, "done"
    /// or another with mana value 0 (unanswered, done).
    fn choose_mv_total_picks(
        &mut self,
        p: PlayerId,
        f: &crate::card::ObjFilter,
        source: ObjId,
        total: u32,
    ) -> SmallVec<[ObjId; 4]> {
        let mv = |s: &Self, c: ObjId| s.mana_value(&s.objects[c]);
        // Whether `left` is a sum of some (possibly empty) subset of `cands`.
        let makes = |s: &Self, cands: &[ObjId], left: u32| -> bool {
            if left >= 64 {
                return false;
            }
            let mut sums: u64 = 1;
            for c in cands {
                let m = mv(s, *c);
                if m < 64 {
                    sums |= sums << m;
                }
            }
            sums & (1u64 << left) != 0
        };
        let mut picks: SmallVec<[ObjId; 4]> = SmallVec::new();
        let mut left = total;
        let mut cands = self.sacrifice_candidates(p, f, source, None);
        loop {
            // Each candidate that keeps the rest makeable.
            let ok: Vec<ObjId> = cands
                .iter()
                .copied()
                .filter(|c| {
                    let m = mv(self, *c);
                    m <= left && {
                        let rest: Vec<ObjId> = cands.iter().copied().filter(|d| d != c).collect();
                        makes(self, &rest, left - m)
                    }
                })
                .collect();
            if ok.is_empty() {
                break;
            }
            // The total is made: a mana value 0 one may still be added.
            let made = left == 0 && !picks.is_empty();
            let pick = if ok.len() == 1 && !made {
                ok[0]
            } else {
                let mut options: Vec<Choice> = Vec::new();
                if made {
                    options.push(Choice::Done);
                }
                options.extend(ok.iter().map(|c| cost_pick_choice(*c, false)));
                let k = self.choose_mid(p, DecisionKind::ChooseCard, options);
                if made && k == 0 {
                    break;
                }
                ok[(k - usize::from(made)).min(ok.len() - 1)]
            };
            left -= mv(self, pick);
            picks.push(pick);
            cands.retain(|c| *c != pick);
        }
        picks
    }

    /// The permanents `p` could choose for a cost of `source` that takes
    /// ones matching `f`: to sacrifice for `sacrificed`
    /// (`Cost::sacrifices_for`), or with `None` to return, tap, exile and
    /// so on.
    pub(in crate::engine) fn sacrifice_candidates(
        &self,
        p: PlayerId,
        f: &crate::card::ObjFilter,
        source: ObjId,
        sacrificed: Option<PaidFor>,
    ) -> Vec<ObjId> {
        let mut picks = self.sacrifice_candidates_own(p, f, source, sacrificed);
        // Beam me up's creature (`CardDef::beam_me_up`).
        if let Some(granted) = self.beams_up(source) {
            picks.retain(|s| !self.cant_be_beamed_up(*s, granted));
        }
        picks
    }

    /// `sacrifice_candidates` for a cost of the spell's own beside the
    /// creature returned to beam it up, which may be one that "can't be
    /// beamed up".
    pub(in crate::engine) fn sacrifice_candidates_own(
        &self,
        p: PlayerId,
        f: &crate::card::ObjFilter,
        source: ObjId,
        sacrificed: Option<PaidFor>,
    ) -> Vec<ObjId> {
        // "Sacrifice six creatures named Shadowborn Apostle": named like
        // the source.
        let filled;
        let f = if f.same.is_some() {
            filled = self.with_same_of(f, Some(source));
            &filled
        } else {
            f
        };
        // "Sacrifice a creature of the chosen type" (Etchings of the
        // Chosen): what the source chose as it entered.
        let f = &*self.with_source_chosen(f, source);
        self.permanents_of(p)
            .filter(|s| {
                let sc = &self.objects[*s];
                self.characteristics(*s)
                    .is_some_and(|c| f.matches(*s, sc.controller, &c, Some(source), Some(p)))
                    && self.status_ok_from(f, *s, source)
                    && sacrificed.is_none_or(|why| self.may_sacrifice_for(*s, why))
                    // "a permanent other than that creature or this
                    // Equipment" (Saw): not the source's host.
                    && !(f.not_attached
                        && self.attached_or_was(source) == Some(*s))
                    // "Sacrifice enchanted creature" (Betrothed of Fire).
                    && !(f.enchanted && self.attached_or_was(source) != Some(*s))
                    // "Sacrifice an Aura attached to this creature"
                    // (Faunsbane Troll): not one on another permanent.
                    && (f.attached_to != Some(crate::card::AttachedTo::Source)
                        || sc.attached_to == Some(source))
            })
            .collect()
    }

    /// Leaves out of `cands`, for a cost that untaps them, what can't
    /// become untapped (CR 118.3).
    pub(in crate::engine) fn retain_untappable(&self, cands: &mut Vec<ObjId>) {
        cands.retain(|c| {
            self.characteristics(*c)
                .is_some_and(|c| !c.has(Keyword::CantBecomeUntapped))
        });
    }

    /// Strive: whether `spell` could still be paid for with one more
    /// target, of the group that is first in `later` and has `begun`
    /// targets ("costs {1} less to cast for each creature it targets"
    /// counts that one too; CR 601.2f).
    pub(in crate::engine) fn strive_payable(
        &self,
        spell: ObjId,
        later: &[TargetSpec],
        begun: usize,
    ) -> bool {
        let o = &self.objects[spell];
        if self.pool.get(o.def).strive.is_none() {
            return true;
        }
        let b = CostBasis {
            weighed: ways::Weighed::Target,
            targets: ways::CostTargets::Next {
                target: Target::none(),
                later,
                begun,
            },
            ..self.spell_basis(spell, self.x_of(spell), o.cast.other_cost(), o.cast.mode())
        };
        let req = self.cost_of(&b, &self.cost_changers());
        let sources = self.spell_sources(spell);
        let paying = Some(Paying::Spell(spell));
        self.payable_tapping_for(
            o.controller,
            &sources,
            &req,
            &[],
            self.spell_life(spell),
            paying,
        )
    }

    /// Whether the permission `spell` is cast by makes its cost depend on
    /// its targets: "If that spell doesn't target a creature you control,
    /// it costs {8} more to cast this way." (Mavinda, Students' Advocate).
    pub(in crate::engine) fn rider_by_targets(&self, spell: ObjId) -> bool {
        self.exile_casts.as_ref().is_some_and(|e| {
            e.riders
                && e.rider_spells
                    .iter()
                    .any(|(s, r)| *s == spell && r.unless_own_creature > 0)
        })
    }

    /// Whether `spell` could be paid for with `t` as its next target, the
    /// specs in `later` still to be chosen, the first of them perhaps a
    /// variable group with `begun` targets, `t` among them: "if it targets
    /// ..." is any of its targets, so a cheaper cost still counts when a
    /// later target could bring it.
    pub(in crate::engine) fn target_payable(
        &self,
        spell: ObjId,
        t: Target,
        later: &[TargetSpec],
        begun: usize,
    ) -> bool {
        let o = &self.objects[spell];
        let def = self.pool.get(o.def);
        let statics = self.pool.target_cost_changes && self.cost_change_sources > 0;
        if def.target_cost.is_none() && !statics && !self.rider_by_targets(spell) {
            return true;
        }
        // Judged with the rest of the cost, so that what the target adds
        // (strive's cost too) is added before anything is taken off (CR
        // 601.2f). A further target of a strive spell is not foreseen: it
        // has a cost of its own (`strive_payable`).
        let strive = def.strive.is_some();
        let b = CostBasis {
            weighed: if strive && !t.is_none() {
                ways::Weighed::Target
            } else {
                ways::Weighed::Nothing
            },
            targets: ways::CostTargets::Next {
                target: t,
                later: if strive { &[] } else { later },
                begun,
            },
            ..self.spell_basis(spell, self.x_of(spell), o.cast.other_cost(), o.cast.mode())
        };
        let req = self.cost_of(&b, &self.cost_changers());
        let sources = self.spell_sources(spell);
        let paying = Some(Paying::Spell(spell));
        self.payable_tapping_for(
            o.controller,
            &sources,
            &req,
            &[],
            self.spell_life(spell),
            paying,
        )
    }

    /// Untapped mana sources `p` controls, as (object, mana produced): one
    /// entry per kind of mana a permanent can make. Basic land types give
    /// their mana intrinsically (CR 305.6); other mana abilities are listed
    /// on the card. Both are read from current characteristics, so a land
    /// turned into a Mountain taps for red.
    pub(in crate::engine) fn mana_sources(&self, p: PlayerId) -> Sources {
        let Some((slot, key)) = self.mana_key(p) else {
            return self.mana_sources_uncached(p);
        };
        {
            let cache = self.mana_cache.borrow();
            let (cv, taps, turn, cached) = &cache[slot];
            if (*cv, *taps, *turn) == key {
                // A copy of the slice, not `clone` (which pushes entry by
                // entry).
                return Sources::from_slice(cached);
            }
        }
        let fresh = self.mana_sources_uncached(p);
        // Not while a priority listing holds the cache (`mana_sources_ref`):
        // the list is then worked out afresh each time.
        if let Ok(mut cache) = self.mana_cache.try_borrow_mut() {
            cache[slot] = (key.0, key.1, key.2, Sources::from_slice(&fresh));
        }
        fresh
    }

    /// `mana_sources` for a priority listing, which runs at every priority:
    /// the cached list itself, borrowed, rather than a copy.
    pub(in crate::engine) fn mana_sources_ref(&self, p: PlayerId) -> SourcesRef<'_> {
        if let Some((slot, key)) = self.mana_key(p) {
            let cache = self.mana_cache.borrow();
            let (cv, taps, turn, _) = &cache[slot];
            if (*cv, *taps, *turn) == key {
                return SourcesRef::Cached(std::cell::Ref::map(cache, |c| &c[slot].3));
            }
        }
        SourcesRef::Fresh(self.mana_sources(p))
    }

    /// The slot of `mana_cache` that holds `p`'s mana sources and the key
    /// they are good for; `None` for a player it doesn't keep (beyond the
    /// first two: each player's list has a slot of its own) or a state it
    /// can't key (characteristics version 0).
    fn mana_key(&self, p: PlayerId) -> Option<(usize, (u64, u32, u32))> {
        // A mana ability borrowed from the top card of a library
        // (Conspicuous Snoop) changes with that card, which no `cbump`
        // marks: the tops are mixed in while such a static is in play.
        let cv = if self.top_static_sources > 0 {
            self.cversion ^ self.top_key().wrapping_mul(0x9E37_79B9_7F4A_7C15)
        } else {
            self.cversion
        };
        (p.index() < 2 && cv != 0)
            .then(|| (p.index(), (cv, self.tap_epoch[p.index()], self.turn_number)))
    }

    fn mana_sources_uncached(&self, p: PlayerId) -> Sources {
        let mut out = Sources::new();
        // Sources with other uses (creatures, permanents with activated
        // abilities such as Mishra's Factory) are listed last so that the
        // canonical payment plan taps plain lands first.
        let mut later = Sources::new();
        let mut any_sacrificed = false;
        let taxed = self.mana_taxes_in_play();
        // One current borrow of the characteristics for the walk.
        let chars = self.battlefield_chars();
        for id in self.permanents_of(p) {
            let o = &self.objects[id];
            if o.tapped {
                continue;
            }
            let Some(c) = chars.get(id, o) else {
                continue;
            };
            // CR 302.6: a creature's {T} abilities, mana abilities included,
            // need it to have been controlled since the turn began.
            // CR 602.5: no activated abilities, mana abilities included
            // (Encrust on a mana artifact; Voidstone Gargoyle's chosen
            // name).
            // Nor one whose mana ability costs mana (Oppressive Rays).
            if self.summoning_sick(o, c)
                || self.mana_abilities_barred(p, id, c)
                || (taxed && self.plain_mana_taxed(p, id))
            {
                continue;
            }
            let other_use =
                c.is_creature() || (self.activated_sources > 0 && self.flags_of(o).has_activated());
            // Locus of Enlightenment: a crafted mana ability already
            // activated this turn makes no more mana.
            let once = self.granted_once_sources > 0 && self.flags_of(o).has_granted_once();
            let list = if other_use { &mut later } else { &mut out };
            for color in c.land_mana() {
                list.push((id, Mana::Colored(color)));
            }
            for a in &c.abilities {
                if once && self.once_used(id, *a) {
                    continue;
                }
                match self.pool.ability(*a) {
                    // The color chosen as it entered; none, no mana.
                    AbilityDef::TapForMana(Mana::Chosen) => {
                        if let Some(c) = self.chosen_color_for(id, *a) {
                            list.push((id, Mana::Colored(c)));
                        }
                    }
                    AbilityDef::TapForMana(m) => list.push((id, *m)),
                    // `activated {T}: add {C}`: the same as `mana {C}`.
                    AbilityDef::Activated(ab) => {
                        if let Some(m) = ab.plain_tap_mana() {
                            if m == Mana::Chosen {
                                if let Some(c) = self.chosen_color_for(id, *a) {
                                    list.push((id, Mana::Colored(c)));
                                }
                            } else {
                                list.push((id, m));
                            }
                        }
                    }
                    // Sources that sacrifice themselves go after the rest.
                    AbilityDef::SacForMana(_) => any_sacrificed = true,
                    _ => {}
                }
            }
        }
        drop(chars);
        out.extend(later);
        if any_sacrificed {
            for id in self.permanents_of(p) {
                let o = &self.objects[id];
                if o.tapped {
                    continue;
                }
                let Some(c) = self.characteristics(id) else {
                    continue;
                };
                if self.summoning_sick(o, &c)
                    || self.mana_abilities_barred(p, id, &c)
                    || (taxed && self.plain_mana_taxed(p, id))
                    // "You can't sacrifice Treasure tokens." (Quark,
                    // Humble Proprietor; CR 701.21, 602.2b).
                    || !self.can_be_sacrificed(id)
                    // "Players can't ... sacrifice nonland permanents to
                    // ... activate abilities." (Yasharn).
                    || self.cost_sac_banned(id)
                {
                    continue;
                }
                for a in &c.abilities {
                    match self.pool.ability(*a) {
                        AbilityDef::SacForMana(Mana::Chosen) => {
                            if let Some(c) = self.chosen_color_for(id, *a) {
                                out.push((id, Mana::Colored(c)));
                            }
                        }
                        AbilityDef::SacForMana(m) => out.push((id, *m)),
                        _ => {}
                    }
                }
            }
        }
        if self.mana_trigger_sources > 0 {
            self.shift_sources(&mut out);
        }
        out
    }

    /// Whether `id` makes mana by sacrificing itself (and has no plain
    /// `{T}` mana ability the plan could have used instead). Read from the
    /// printed definition: no effect grants a sacrifice mana ability.
    #[inline]
    pub(in crate::engine) fn sacrifices_for_mana(&self, id: ObjId) -> bool {
        let def = self.pool.get(self.objects[id].def);
        let mut sac = false;
        for a in &def.ability_ids {
            match self.pool.ability(*a) {
                AbilityDef::TapForMana(_) => return false,
                AbilityDef::SacForMana(_) => sac = true,
                _ => {}
            }
        }
        sac
    }

    /// Whether `p` could pay `req` with their mana sources (see `payable`).
    /// A cost that isn't a spell's or an ability's (one an effect asks
    /// for, a special action's): restricted mana pays it where its
    /// restriction is only about spells, or names a cost with {C}
    /// (`cost_sources`).
    pub(in crate::engine) fn can_pay(&self, p: PlayerId, req: &ManaRequirement) -> bool {
        let req = &self.spent_freely(p, req);
        let ps = self.player(p);
        let sources = self.mana_sources(p);
        if self.restricted_mana_possible()
            && let Some(all) = self.with_restricted(p, &sources, cost_spend(req))
        {
            return self.payable(p, &all, &ps.mana_pool, req, ps.life, None);
        }
        self.payable(p, &sources, &ps.mana_pool, req, ps.life, None)
    }

    /// `can_pay` for a cost that takes `life` too ("pay {2} and 2 life"):
    /// that life can't also pay for the mana (CR 119.4).
    pub(in crate::engine) fn can_pay_beside(
        &self,
        p: PlayerId,
        req: &ManaRequirement,
        life: u32,
    ) -> bool {
        // "For each {B} in a cost" (K'rrik, Son of Yawgmoth): in one paid
        // as a spell or ability resolves too.
        let req = &self.special_cost(p, *req);
        if life == 0 {
            return self.can_pay(p, req);
        }
        let req = &self.spent_freely(p, req);
        i64::from(self.payable_life(p)) >= i64::from(life)
            && self.payable_tapping(p, &self.sources_for(p, req), req, &[], life)
    }

    /// Pay `req` and `life` (`can_pay_beside`).
    pub(in crate::engine) fn pay_beside(&mut self, p: PlayerId, req: &ManaRequirement, life: u32) {
        let mut req = self.special_cost(p, *req);
        // The life that pays for a symbol isn't what an effect says was
        // "lost this way" (extort).
        let lost = self.this_way.as_ref().map(|log| log.life_lost);
        // CR 107.4f: the player chooses how each Phyrexian symbol is paid;
        // one who pays by hand is asked as they do.
        if req.phyrexian_count() > 0 && !self.pays_by_hand(p) {
            let of = |k: u32| ManaRequirement {
                life_symbols: Some(u8::try_from(k).unwrap_or(u8::MAX)),
                ..req
            };
            let ways: Vec<u32> = (0..=req.phyrexian_count())
                .filter(|k| self.can_pay_beside(p, &of(*k), life))
                .collect();
            if ways.len() > 1 {
                let kind = DecisionKind::PhyrexianLife {
                    spell: ObjId::default(),
                };
                let options = ways.iter().map(|k| Choice::X(*k)).collect();
                let k = self.choose_mid(p, kind, options);
                req = of(ways[k.min(ways.len() - 1)]);
            }
        }
        let req = &req;
        if life == 0 {
            self.pay(p, req);
        } else {
            let sources = self.sources_for(p, req);
            let barred = Barred {
                life,
                ..Barred::default()
            };
            self.pay_from_barred(p, req, &sources, barred);
        }
        if let (Some(lost), Some(log)) = (lost, &mut self.this_way) {
            log.life_lost = lost;
        }
        self.pay_life(p, i32::try_from(life).unwrap_or(i32::MAX));
    }

    /// `can_pay` for a cost of attacking (Norn's Annex), which "Players
    /// can't pay life to cast spells or to activate abilities" doesn't stop
    /// from being paid with life.
    #[cold]
    pub(in crate::engine) fn can_pay_to_attack(&self, p: PlayerId, req: &ManaRequirement) -> bool {
        let ps = self.player(p);
        let life = if self.life_cant_change(p) { 0 } else { ps.life };
        let req = &self.spent_freely(p, req);
        let sources = self.sources_for(p, req);
        self.payable_life_judged(p, &sources, &ps.mana_pool, req, life, Barred::default())
    }

    /// The sources `p` may pay `req` from as an effect resolves.
    pub(in crate::engine) fn sources_for(&self, p: PlayerId, req: &ManaRequirement) -> Sources {
        let sources = self.mana_sources(p);
        let all = if self.restricted_mana_possible() {
            self.with_restricted(p, &sources, cost_spend(req))
        } else {
            None
        };
        all.unwrap_or(sources)
    }

    /// `can_pay` with the permanents of `keep` still on the battlefield
    /// afterwards.
    pub(in crate::engine) fn can_pay_keeping(
        &self,
        p: PlayerId,
        req: &ManaRequirement,
        keep: &[ObjId],
    ) -> bool {
        let req = &self.spent_freely(p, req);
        let sources = self.sources_for(p, req);
        let ps = self.player(p);
        let barred = Barred {
            leaving: keep,
            ..Barred::default()
        };
        self.payable_barred(p, &sources, &ps.mana_pool, req, ps.life, barred)
    }

    /// `pay`, as `can_pay_keeping`.
    pub(in crate::engine) fn pay_keeping(
        &mut self,
        p: PlayerId,
        req: &ManaRequirement,
        keep: &[ObjId],
    ) {
        let req = &self.spent_freely(p, req);
        let sources = self.sources_for(p, req);
        let barred = Barred {
            leaving: keep,
            ..Barred::default()
        };
        self.pay_from_barred(p, req, &sources, barred);
    }

    /// Whether `p` could pay `req` from `sources` and `pool`: the
    /// canonical plan (`payment_plan_from`), else one that activates
    /// `p`'s mana abilities (all but `exclude`'s, the source of an ability
    /// being paid for; see `ability_mana`). `pay_from` pays the same way.
    #[allow(clippy::inline_always)] // measured: out of line costs 0.7% instructions/game
    #[inline(always)]
    pub(in crate::engine) fn payable(
        &self,
        p: PlayerId,
        sources: &[(ObjId, Mana)],
        pool: &crate::mana::ManaPool,
        req: &ManaRequirement,
        life: i32,
        exclude: Option<ObjId>,
    ) -> bool {
        let barred = Barred {
            source: exclude,
            ..Barred::default()
        };
        self.payable_barred(p, sources, pool, req, life, barred)
    }

    /// `payable`, with more kept from making mana than an ability's source.
    #[allow(clippy::inline_always)] // as `payable`
    #[inline(always)]
    pub(in crate::engine) fn payable_barred(
        &self,
        p: PlayerId,
        sources: &[(ObjId, Mana)],
        pool: &crate::mana::ManaPool,
        req: &ManaRequirement,
        life: i32,
        barred: Barred<'_>,
    ) -> bool {
        // "Your life total can't change." (CR 119.8): no Phyrexian symbol
        // paid with life.
        // "Players can't pay life to cast spells or to activate abilities
        // that aren't mana abilities." (Karn's Sylex): nor for a Phyrexian
        // symbol.
        let life = if (self.player_static_sources > 0 || !self.player_rules.is_empty())
            && life > 0
            && req.phyrexian_count() > 0
            && (self.life_cant_change(p) || self.cost_life_banned())
        {
            0
        } else {
            life
        };
        // CR 119.4: what the rest of the cost takes comes first.
        if i64::from(barred.life) > i64::from(self.player(p).life.max(0)) {
            return false;
        }
        let life = Self::life_besides(life, barred);
        self.payable_life_judged(p, sources, pool, req, life, barred)
    }

    /// `payable_barred` with `life` what `p` may pay for Phyrexian symbols.
    #[allow(clippy::inline_always)] // as `payable`
    #[inline(always)]
    fn payable_life_judged(
        &self,
        p: PlayerId,
        sources: &[(ObjId, Mana)],
        pool: &crate::mana::ManaPool,
        req: &ManaRequirement,
        life: i32,
        barred: Barred<'_>,
    ) -> bool {
        let spare = self.spare_sources(sources, barred);
        let sources = spare.as_deref().unwrap_or(sources);
        if req.asks_snow()
            && self
                .snow_payment(
                    sources,
                    pool,
                    self.player(p).made_by.of(MadeBy::SNOW),
                    req,
                    life,
                )
                .is_some()
        {
            return true;
        }
        payment_plan_from(sources, pool, req, life).is_some()
            || (self.ability_mana_possible()
                && self
                    .ability_plan(p, sources, pool, req, life, barred)
                    .is_some())
    }

    /// `payable` with the permanents `tapped` tapped and `life` paid for the
    /// rest of the cost.
    pub(in crate::engine) fn payable_tapping(
        &self,
        p: PlayerId,
        sources: &[(ObjId, Mana)],
        req: &ManaRequirement,
        tapped: &[ObjId],
        life: u32,
    ) -> bool {
        self.payable_tapping_for(p, sources, req, tapped, life, None)
    }

    /// `payable_tapping` for what `paying` says.
    pub(in crate::engine) fn payable_tapping_for(
        &self,
        p: PlayerId,
        sources: &[(ObjId, Mana)],
        req: &ManaRequirement,
        tapped: &[ObjId],
        life: u32,
        paying: Option<Paying<'_>>,
    ) -> bool {
        let ps = self.player(p);
        let barred = Barred {
            tapped,
            life,
            paying,
            ..Barred::default()
        };
        self.payable_barred(p, sources, &ps.mana_pool, req, ps.life, barred)
    }

    /// Whether mana restricted by `r`, an ability of the permanent `id`,
    /// may be spent on what `barred` pays for (CR 106.6).
    #[cold]
    #[inline(never)]
    pub(in crate::engine) fn pays_for(
        &self,
        id: ObjId,
        r: &crate::card::ManaRestriction,
        barred: Barred<'_>,
    ) -> bool {
        let Some(paying) = barred.paying else {
            return false;
        };
        let filled = self.chosen_restriction(&self.objects[id], r);
        let r = filled.as_ref().unwrap_or(r);
        match paying {
            Paying::Offer(b) => b.def.printed.is_some_and(|mut c| {
                self.add_zone_types_for(b.p, &mut c);
                self.spend_allowed(r, Spend::Spell(&c, b.id, self.basis_cost_ways(b)))
            }),
            Paying::Spell(spell) => self.characteristics(spell).is_some_and(|c| {
                // A card not cast yet, for the rest of whose cost the mana
                // is judged: its way is judged by itself (`Offer`).
                let ways = if self.objects[spell].zone == Zone::Stack {
                    self.spell_cost_ways(spell)
                } else {
                    crate::card::SpendWays::default()
                };
                self.spend_allowed(r, Spend::Spell(&c, spell, ways))
            }),
            Paying::Ability(source, ab) => {
                let c = self.characteristics(source);
                let ways = self.ability_ways(source, ab);
                self.spend_allowed(r, Spend::Ability(c.as_ref(), ways))
            }
            Paying::Spend(spend) => self.spend_allowed(r, spend),
        }
    }

    /// Untapped sources of restricted mana `p` controls (CR 106.6) whose
    /// mana may be spent on `spend`. Empty without any in play.
    #[allow(clippy::too_many_lines)] // one arm per kind of source
    fn restricted_sources(&self, p: PlayerId, spend: Spend) -> Sources {
        let mut out = Sources::new();
        if !self.restricted_mana_possible() {
            return out;
        }
        let mut later = Sources::new();
        let taxed = self.mana_taxes_in_play();
        for id in self.permanents_of(p) {
            let o = &self.objects[id];
            // A granted one (Inga and Esika) only while something grants
            // abilities.
            if o.tapped || (self.grant_sources == 0 && !self.flags_of(o).has_restricted_mana()) {
                continue;
            }
            let Some(c) = self.characteristics(id) else {
                continue;
            };
            // CR 302.6 and 602.5, as for the other sources.
            if self.summoning_sick(o, &c)
                || self.mana_abilities_barred(p, id, &c)
                || (taxed && self.plain_mana_taxed(p, id))
            {
                continue;
            }
            // "{T}: Add {C}{C}. Spend this mana only to ..." (Eldrazi
            // Temple): the first such ability, each mana a unit of its own
            // (`act_unit_id`), activated as the plan is paid.
            let mut acted = false;
            // Locus of Enlightenment: a crafted mana ability already
            // activated this turn makes no more mana (`mana_sources`).
            let once = self.granted_once_sources > 0 && self.flags_of(o).has_granted_once();
            for a in &c.abilities {
                if once && self.once_used(id, *a) {
                    continue;
                }
                let (manas, restriction, act) = match self.pool.ability(*a) {
                    AbilityDef::RestrictedMana { mana, restriction } => {
                        (std::slice::from_ref(mana), restriction, false)
                    }
                    AbilityDef::Activated(ab) if !acted => {
                        let Some((made, only)) = ab.plain_tap_restricted() else {
                            continue;
                        };
                        acted = true;
                        if !self.activation_allowed(ab, *a, p, id) {
                            continue;
                        }
                        (made, only, true)
                    }
                    _ => continue,
                };
                // "a creature spell of the chosen type": the type this
                // permanent's controller chose as it entered.
                let filled = self.chosen_restriction(o, restriction);
                let restriction = filled.as_ref().unwrap_or(restriction);
                if !self.spend_allowed(restriction, spend) {
                    continue;
                }
                if act {
                    let color = o.chosen.color();
                    if manas.contains(&Mana::Chosen) && color.is_none() {
                        continue;
                    }
                    // "If a land is tapped for two or more mana, it
                    // produces {C} instead" (Damping Sphere): one unit.
                    if manas.len() >= 2 && self.mana_trigger_sources > 0 && self.mana_damped(id) {
                        later.push((act_unit_id(id, 0), Mana::Colorless));
                        continue;
                    }
                    // "it produces {B} instead of any other type"
                    // (Infernal Darkness): of one kind, the same units.
                    if self.mana_trigger_sources > 0
                        && let Some((kinds, one)) = self.mana_shift(id)
                    {
                        let n = if one { 1 } else { manas.len() };
                        if let [m] = Self::shifted_manas(kinds).as_slice() {
                            later.extend((0..n).map(|j| (act_unit_id(id, j), *m)));
                        }
                        continue;
                    }
                    for (j, m) in manas.iter().enumerate() {
                        let m = match (*m, color) {
                            (Mana::Chosen, Some(c)) => Mana::Colored(c),
                            (m, _) => m,
                        };
                        later.push((act_unit_id(id, j), m));
                    }
                    continue;
                }
                if self.mana_trigger_sources > 0
                    && let Some((kinds, _)) = self.mana_shift(id)
                {
                    out.extend(Self::shifted_manas(kinds).into_iter().map(|m| (id, m)));
                    continue;
                }
                for mana in manas {
                    match *mana {
                        Mana::Chosen => {
                            if let Some(c) = o.chosen.color() {
                                out.push((id, Mana::Colored(c)));
                            }
                        }
                        m => out.push((id, m)),
                    }
                }
            }
        }
        // After the one-mana sources, so a plan that needs one restricted
        // mana doesn't leave a second unspent.
        out.extend(later);
        if !self.restricted_pool.is_empty() {
            self.pool_units_for(p, spend, &mut out);
        }
        out
    }

    /// `restriction` of `o`'s mana with the type `o` chose filled in;
    /// `None` if it names no chosen type.
    fn chosen_restriction(
        &self,
        o: &crate::state::GameObject,
        restriction: &crate::card::ManaRestriction,
    ) -> Option<crate::card::ManaRestriction> {
        let asks = |f: &Option<crate::card::ObjFilter>| f.as_ref().is_some_and(|f| f.chosen);
        if !asks(&restriction.spells) && !asks(&restriction.ability_source) {
            return None;
        }
        let fill = |f: &crate::card::ObjFilter| {
            if f.chosen {
                f.with_chosen(o.chosen, &self.pool)
            } else {
                f.clone()
            }
        };
        let mut r = restriction.clone();
        r.spells = restriction.spells.as_ref().map(fill);
        r.ability_source = restriction.ability_source.as_ref().map(fill);
        Some(r)
    }

    /// The restriction on `mana` that the permanent `id`, tapped as a
    /// payment's plain source, made: that of the restricted mana ability
    /// making it, unless another of its abilities makes it freely.
    #[cold]
    #[inline(never)]
    pub(in crate::engine) fn restriction_on(
        &self,
        id: ObjId,
        mana: Mana,
    ) -> Option<Box<crate::card::ManaRestriction>> {
        let o = self.objects.get(id)?;
        if self.restricted_mana_sources == 0 {
            return None;
        }
        let makes = |m: Mana| match (m, mana) {
            (Mana::Any | Mana::Chosen, Mana::Colored(_)) => true,
            (a, b) => a == b,
        };
        let mut found = None;
        for a in &self.characteristics(id)?.abilities {
            match self.pool.ability(*a) {
                AbilityDef::RestrictedMana {
                    mana: m,
                    restriction,
                } if makes(*m) => found = found.or(Some(restriction)),
                AbilityDef::TapForMana(m) if makes(*m) => return None,
                _ => {}
            }
        }
        let r = found?;
        Some(Box::new(
            self.chosen_restriction(o, r).unwrap_or_else(|| r.clone()),
        ))
    }

    /// Whether payment needs to look for restricted mana (CR 106.6): a
    /// permanent with a restricted mana ability is in play, or restricted
    /// mana is in a pool. Two loads on every payment check.
    #[inline]
    pub(in crate::engine) fn restricted_mana_possible(&self) -> bool {
        self.restricted_mana_sources != 0 || !self.restricted_pool.is_empty()
    }

    /// Whether restricted mana `r` may be spent on `spend` (CR 106.6).
    fn spend_allowed(&self, r: &crate::card::ManaRestriction, spend: Spend) -> bool {
        use crate::card::SpendWays;
        let ways = r.ways;
        let kicking = matches!(spend, Spend::Kicking(..));
        match spend {
            Spend::Spell(sc, id, symbols) | Spend::Kicking(sc, id, symbols) => {
                if ways.0 == 0 && r.x_spells.is_none() {
                    return self.restriction_allows_spell(r, sc, id, kicking)
                        || (r.disturb && self.pays_disturb(sc, id));
                }
                let mut how = self.spell_ways(id);
                if self.pool.is_face_down(sc.def) {
                    how.0 |= SpendWays::FACE_DOWN;
                }
                let quals = ways.0 & SpendWays::SPELL_QUALIFIERS;
                // "This mana can't be spent to cast spells from your hand.":
                // any spell but those matching and cast that way.
                let spell_ok = if r.wording == crate::card::SpendWording::CantCast && quals != 0 {
                    !(r.spells
                        .as_ref()
                        .is_some_and(|f| f.matches_characteristics(sc))
                        && how.0 & quals == quals)
                } else {
                    self.restriction_allows_spell(r, sc, id, kicking) && how.0 & quals == quals
                };
                spell_ok
                    // "spells with {X} in their mana costs": the mana cost
                    // alone.
                    || r.x_spells.as_ref().is_some_and(|f| {
                        self.pool.get(sc.def).mana_cost.has_x()
                            && f.matches_characteristics(sc)
                            && self.spell_mana_value_ok(f, id)
                    })
                    || (how.0 | symbols.0) & ways.0 & SpendWays::COSTS != 0
            }
            Spend::Ability(src, how) => {
                r.allows_abilities(src, how)
                    || how.0 & ways.0 & (SpendWays::ABILITY_KINDS | SpendWays::COSTS) != 0
            }
            // "This mana can't be spent to cast nonartifact spells." bars
            // nothing that isn't casting a spell: foretelling is a special
            // action (CR 116.2h), as those below are.
            Spend::Foretell => r.wording == crate::card::SpendWording::CantCast || r.foretell,
            // "pay a mana cost to turn a manifested creature face up, or
            // pay a morph cost": not every way up.
            Spend::Special(how) => {
                let any_way_up = !ways.has(SpendWays::FACE_UP_MORPH);
                r.wording == crate::card::SpendWording::CantCast
                    || how.0 & ways.0 & (SpendWays::UNLOCK | SpendWays::COSTS) != 0
                    || (how.0 & ways.0 & SpendWays::FACE_UP != 0
                        && (any_way_up || how.has(SpendWays::FACE_UP_MORPH)))
            }
        }
    }

    /// Whether casting `id` as `sc` pays its disturb cost (CR 702.146a):
    /// the spell cast so, or the card in a graveyard offered as its back
    /// face, which is cast from there no other way.
    fn pays_disturb(&self, sc: &crate::state::Characteristics, id: ObjId) -> bool {
        self.objects.get(id).is_some_and(|o| {
            if o.zone == Zone::Stack {
                return o.alt == AltCast::Disturb;
            }
            let def = self.pool.get(o.def);
            o.zone == Zone::Graveyard && def.disturb.is_some() && def.faces.first() == Some(&sc.def)
        })
    }

    /// `ManaRestriction::allows_spell`, with the filter's mana value
    /// ("spells with mana value 5 or greater") judged too.
    fn restriction_allows_spell(
        &self,
        r: &crate::card::ManaRestriction,
        sc: &crate::state::Characteristics,
        id: ObjId,
        kicking: bool,
    ) -> bool {
        let matched = r.spells.as_ref().is_some_and(|f| {
            if f.status.kicked || f.or.as_ref().is_some_and(|o| o.status.kicked) {
                return self.kicked_spell_filter(f, sc, id, kicking);
            }
            // "without {X} in its mana cost" (Titans' Nest), "that have
            // foretell" (Niko Defies Destiny): the card's own qualifiers,
            // each side's for itself.
            let quals = |f: &crate::card::ObjFilter| {
                GameState::card_quals_ok(&f.status, self.pool.get(sc.def))
            };
            if f.or.as_ref().is_some_and(|o| o.status.any()) {
                let mut side = Some(f);
                while let Some(g) = side {
                    let mut one = g.clone();
                    one.or = None;
                    if one.matches_characteristics(sc)
                        && self.spell_mana_value_ok(&one, id)
                        && quals(&one)
                    {
                        return true;
                    }
                    side = g.or.as_deref();
                }
                return false;
            }
            f.matches_characteristics(sc)
                && self.spell_mana_value_ok(f, id)
                && (!f.status.any() || quals(f))
        });
        if r.wording == crate::card::SpendWording::CantCast {
            !matched
        } else {
            matched
        }
    }

    /// A restriction's spell filter with "kicked" on a side ("an instant or
    /// sorcery spell or a kicked spell"): that side matches a spell cast
    /// with its kicker paid (CR 702.33d), or, while the kicker is being
    /// weighed (`kicking`), one that would be. A card not yet cast isn't
    /// kicked: the kicker is chosen on the stack (CR 601.2b).
    #[cold]
    #[inline(never)]
    fn kicked_spell_filter(
        &self,
        f: &crate::card::ObjFilter,
        sc: &crate::state::Characteristics,
        id: ObjId,
        kicking: bool,
    ) -> bool {
        let mut base = f.clone();
        let alt = base.or.take();
        let side = |g: &crate::card::ObjFilter| {
            let mut g = g.clone();
            let kicked = std::mem::take(&mut g.status.kicked);
            g.matches_characteristics(sc)
                && self.spell_mana_value_ok(&g, id)
                && (!kicked
                    || self.objects.get(id).is_some_and(|o| {
                        let def = self.pool.get(o.def);
                        o.zone == Zone::Stack
                            && (def.kicker.is_some()
                                || def.kicker_cost.is_some()
                                || def.multikicker.is_some())
                            && (kicking || o.cast.kicked())
                    }))
        };
        side(&base) || alt.as_deref().is_some_and(side)
    }

    /// Whether the spell `id` (or the card, before it is cast) has the
    /// mana value `f` asks for: its mana cost's, with X as chosen on the
    /// stack (CR 202.3e) and 0 before (or as `at_each_x` supposes).
    fn spell_mana_value_ok(&self, f: &crate::card::ObjFilter, id: ObjId) -> bool {
        let Some((cmp, n)) = f.mana_value else {
            return true;
        };
        let Some(o) = self.objects.get(id) else {
            return false;
        };
        let cost = &self.pool.get(o.def).mana_cost;
        let mut mv = self.mana_value(o);
        if cost.has_x() {
            mv += cost.mana_value_x(self.x_of(id)) - cost.mana_value();
        }
        cmp.holds(mv, u32::from(n))
    }

    /// The greatest mana value a restriction on mana `p` could spend asks
    /// of a spell ("Spend this mana only to cast spells with mana value 4
    /// or greater."), if any does.
    fn restricted_mana_value(&self, p: PlayerId) -> Option<u32> {
        let asked = |r: &crate::card::ManaRestriction| {
            let mut most = None;
            let mut next = r.spells.as_ref();
            while let Some(f) = next {
                most = most.max(f.mana_value.map(|(_, n)| u32::from(n)));
                next = f.or.as_deref();
            }
            most
        };
        let pool = self
            .restricted_pool
            .iter()
            .filter(|u| u.player == p)
            .filter_map(|u| asked(&u.restriction))
            .max();
        if self.restricted_mana_sources == 0 {
            return pool;
        }
        self.permanents_of(p)
            .filter(|id| {
                self.grant_sources > 0 || self.flags_of(&self.objects[*id]).has_restricted_mana()
            })
            .filter_map(|id| self.characteristics(id))
            .flat_map(|c| c.abilities.iter().copied().collect::<SmallVec<[_; 4]>>())
            .filter_map(|a| match self.pool.ability(a) {
                AbilityDef::RestrictedMana { restriction, .. } => asked(restriction),
                AbilityDef::Activated(ab) => asked(ab.plain_tap_restricted()?.1),
                _ => None,
            })
            .max()
            .max(pool)
    }

    /// `f` with each X from 0 supposed chosen for `spell` (a card or a
    /// spell on the stack), up to the first whose mana value is past what
    /// every restriction on `p`'s mana asks for: from there on X changes
    /// nothing about which mana may pay. Empty when it never does, as
    /// nearly always.
    pub(in crate::engine) fn at_each_x<T>(
        &self,
        spell: ObjId,
        p: PlayerId,
        f: impl Fn(&GameState, u32) -> T,
    ) -> Vec<T> {
        if !self.restricted_mana_possible() {
            return Vec::new();
        }
        let cost = &self.pool.get(self.objects[spell].def).mana_cost;
        if !cost.has_x() {
            return Vec::new();
        }
        let Some(most) = self.restricted_mana_value(p) else {
            return Vec::new();
        };
        let mut supposed = self.clone();
        let mut out = Vec::new();
        for x in 0..=most + 1 {
            supposed.x_values.retain(|(id, _)| *id != spell);
            supposed.x_values.push((spell, x));
            out.push(f(&supposed, x));
            if cost.mana_value_x(x) > most {
                break;
            }
        }
        out
    }

    /// How the spell `id` is cast, or would be from where it is now, for a
    /// restriction (`SpendWays`): where from, face down or with flashback.
    #[cold]
    #[inline(never)]
    fn spell_ways(&self, id: ObjId) -> crate::card::SpendWays {
        use crate::card::SpendWays;
        let Some(o) = self.objects.get(id) else {
            return SpendWays::default();
        };
        let def = self.pool.get(o.def);
        let mut w = SpendWays::default();
        if self.has_freerunning(o.def) {
            w.0 |= SpendWays::FREERUNNING;
        }
        let from = if o.zone == Zone::Stack {
            o.cast.cast_from()
        } else {
            Some(o.zone)
        };
        // "your hand" isn't another player's, whose cards only the player
        // who shares that hand can cast (Sen Triplets).
        let own = if o.zone == Zone::Stack {
            o.owner == o.controller
        } else {
            !self.hand_shared(o.owner)
        };
        match from {
            Some(Zone::Hand) if own => w.0 |= SpendWays::FROM_HAND,
            Some(Zone::Graveyard) => {
                w.0 |= SpendWays::FROM_GRAVEYARD | SpendWays::NOT_FROM_HAND;
                // "Spend this mana only to cast spells with flashback from
                // a graveyard." (Altar of the Lost): not a card cast by its
                // own "You may cast this card from your graveyard"
                // (Gravecrawler), which is cast as with flashback.
                // Nor by retrace, jump-start, beam me up or harmonize.
                if self.has_flashback_now(id)
                    || (o.cast.flashback()
                        && !matches!(
                            o.alt,
                            AltCast::JumpStart
                                | AltCast::Retrace
                                | AltCast::BeamMeUp
                                | AltCast::Harmonize
                                | AltCast::GrantedHarmonize
                        )
                        && (def.flashback.is_none() || o.alt != AltCast::None))
                {
                    w.0 |= SpendWays::FLASHBACK;
                }
            }
            Some(Zone::Exile) => w.0 |= SpendWays::FROM_EXILE | SpendWays::NOT_FROM_HAND,
            _ => w.0 |= SpendWays::NOT_FROM_HAND,
        }
        if self.pool.is_face_down(o.def) {
            w.0 |= SpendWays::FACE_DOWN;
        }
        w
    }

    /// `p`'s restricted mana in the pool that may be spent on `spend`, as
    /// sources (`pool_unit_id`), so that payment spends it after the
    /// unrestricted pool and before tapping permanents.
    #[cold]
    #[inline(never)]
    pub(super) fn pool_units_for(&self, p: PlayerId, spend: Spend, out: &mut Sources) {
        let mut units = Sources::new();
        for (i, u) in self.restricted_pool.iter().enumerate() {
            if u.player != p {
                continue;
            }
            if self.spend_allowed(&u.restriction, spend) {
                units.push((pool_unit_id(i), u.mana));
            }
        }
        units.extend_from_slice(out);
        *out = units;
    }

    /// Spend the restricted pool mana `plan` names (CR 106.6): each unit
    /// moves into the pool, to be paid from there with the rest. The rest
    /// of the plan.
    #[cold]
    #[inline(never)]
    fn take_pool_units(&mut self, p: PlayerId, plan: &Sources) -> Sources {
        let mut taken: SmallVec<[usize; 4]> = SmallVec::new();
        let mut rest = Sources::new();
        for &(id, mana) in plan {
            match pool_unit_index(id) {
                Some(i) if i < self.restricted_pool.len() => {
                    taken.push(i);
                    self.player_mut(p).mana_pool.add(mana);
                    if let Some(r) = &self.restricted_pool[i].rider {
                        let r = (**r).clone();
                        self.spent_riders.push((p, r));
                    }
                    if self.restricted_pool[i]
                        .restriction
                        .ways
                        .has(crate::card::SpendWays::UNCOUNTERABLE)
                    {
                        self.spent_uncounterable = true;
                    }
                }
                Some(_) => {}
                None => rest.push((id, mana)),
            }
        }
        taken.sort_unstable();
        for i in taken.into_iter().rev() {
            self.restricted_pool.remove(i);
        }
        rest
    }

    /// "When you spend this mana to cast a Dragon creature spell, ...":
    /// the riders of the mana just spent to cast `spell` trigger if it
    /// matches, "it" being that spell.
    #[cold]
    #[inline(never)]
    pub(super) fn fire_mana_riders(&mut self, spell: ObjId) {
        let riders = std::mem::take(&mut self.spent_riders);
        let Some(c) = self.characteristics(spell) else {
            return;
        };
        let caster = self.objects[spell].controller;
        for (p, r) in riders {
            // "with mana value 6 or greater" (Gilanra): X as chosen.
            if r.spells.matches(spell, caster, &c, Some(r.source), Some(p))
                && self.status_ok(&r.spells, spell)
            {
                // "that spell can't be countered" (Boseiju, Who Shelters
                // All): as the spell becomes cast, not a trigger that could
                // be answered.
                if let crate::card::AbilityDef::Triggered(t) = self.pool.ability(r.ability)
                    && t.effects == [crate::card::Effect::SpellUncounterable]
                {
                    self.uncounterable_spells.push(spell);
                    continue;
                }
                let timestamp = self.tick();
                // "it gains riot" (Domri, Chaos Bringer): at once too, once
                // for each such mana spent (CR 702.136b).
                if let crate::card::AbilityDef::Triggered(t) = self.pool.ability(r.ability)
                    && let [
                        crate::card::Effect::Procedure {
                            what: crate::card::Procedure::SpellGainsRiot,
                            ..
                        },
                    ] = t.effects[..]
                {
                    self.rare
                        .get_or_insert_default()
                        .riots
                        .push((spell, timestamp));
                    continue;
                }
                // "If that mana is spent on a creature spell, it gains
                // haste." (Arena of Glory, Hall of the Bandit Lord): no
                // trigger either.
                if r.at_once {
                    let pool = std::sync::Arc::clone(&self.pool);
                    if let crate::card::AbilityDef::Triggered(t) = pool.ability(r.ability) {
                        let mut ctx = EffectCtx {
                            trigger_obj: Some(spell),
                            counts: pool.counts_owner(r.ability),
                            ..EffectCtx::new(r.source, p)
                        };
                        for e in &t.effects {
                            self.apply_effect(&mut ctx, e);
                        }
                    }
                    continue;
                }
                self.pending_triggers.push(crate::state::PendingTrigger {
                    trigger_other: None,
                    controller: p,
                    ability: crate::state::StackAbility {
                        ability: r.ability,
                        source: r.source,
                        def: r.def,
                        trigger_obj: Some(spell),
                        trigger_player: None,
                        trigger_amount: 0,
                    },
                    timestamp,
                });
            }
        }
    }

    /// `sources` with the restricted sources whose mana may be spent on
    /// `spend` in front, so that the canonical plan spends restricted mana
    /// before mana that could pay for anything; `None` when there are
    /// none (the common case, at the cost of one counter check).
    pub(super) fn with_restricted(
        &self,
        p: PlayerId,
        sources: &[(ObjId, Mana)],
        spend: Spend,
    ) -> Option<Sources> {
        if !self.restricted_mana_possible() {
            return None;
        }
        let mut all = self.restricted_sources(p, spend);
        if all.is_empty() {
            return None;
        }
        // A permanent whose restricted ability is listed as units ("{T}:
        // Add {C}{C}. Spend this mana only to ...", Eldrazi Temple) is
        // tapped for those or for its plain mana ability, not both: where
        // the units may be spent, they are at least as good, so its plain
        // entries go.
        let units: SmallVec<[ObjId; 2]> = all
            .iter()
            .filter_map(|(id, _)| act_unit(*id).map(|(perm, _)| perm))
            .collect();
        if units.is_empty() {
            all.extend_from_slice(sources);
        } else {
            all.extend(
                sources
                    .iter()
                    .filter(|(id, _)| !units.contains(id))
                    .copied(),
            );
        }
        Some(all)
    }

    /// The sources among `sources` that are permanents matching `from`
    /// (`AbilityDef::SpendOnlyFrom`, CR 106.6).
    #[cold]
    #[inline(never)]
    pub(in crate::engine) fn sources_only_from(
        &self,
        p: PlayerId,
        from: &crate::card::ObjFilter,
        sources: &[(ObjId, Mana)],
    ) -> Sources {
        sources
            .iter()
            .copied()
            // Delve, improvise and convoke spend no mana (CR 702.66a).
            .filter(|(id, made)| {
                *made == Mana::Chosen
                    || self.objects.get(*id).is_some_and(|o| {
                        o.zone == Zone::Battlefield
                            && self
                                .characteristics(*id)
                                .is_some_and(|c| from.matches(*id, o.controller, &c, None, Some(p)))
                            && self.status_ok(from, *id)
                    })
            })
            .collect()
    }

    /// Whether `p` could pay `req` with the mana of `sources` matching
    /// `from` alone, none of the pool (`AbilityDef::SpendOnlyFrom`).
    #[cold]
    #[inline(never)]
    pub(in crate::engine) fn payable_only_from(
        &self,
        p: PlayerId,
        from: &crate::card::ObjFilter,
        sources: &[(ObjId, Mana)],
        req: &ManaRequirement,
    ) -> bool {
        let only = self.sources_only_from(p, from, sources);
        let pool = self.pool_only_from(p, from);
        let barred = Barred {
            only: Some(from),
            ..Barred::default()
        };
        self.payable_barred(p, &only, &pool, req, self.player(p).life, barred)
    }

    /// The mana in `p`'s pool that permanents matching `from` made, for
    /// "Spend only mana produced by ..." (`MadeBy`, CR 106.6).
    #[cold]
    pub(in crate::engine) fn pool_only_from(
        &self,
        p: PlayerId,
        from: &crate::card::ObjFilter,
    ) -> crate::mana::ManaPool {
        use crate::card::{CardType, Subtype, Supertype};
        let ps = self.player(p);
        let kind = if from.subtypes.contains(&Subtype::TREASURE) {
            MadeBy::TREASURE
        } else if from.types.contains(CardType::Creature) {
            MadeBy::CREATURE
        } else if from.types.contains(CardType::Land) && from.supertypes.contains(Supertype::Basic)
        {
            MadeBy::BASIC_LAND
        } else {
            return crate::mana::ManaPool::default();
        };
        ps.made_by.of(kind).min_each(&ps.mana_pool)
    }

    /// Take out of `p`'s pool, until `put_pool_back`, the mana that
    /// permanents matching `from` didn't make: what was taken, and what was
    /// known of the whole pool.
    #[cold]
    pub(super) fn set_pool_aside(
        &mut self,
        p: PlayerId,
        from: &crate::card::ObjFilter,
    ) -> SetAside {
        let keep = self.pool_only_from(p, from);
        let ps = self.player_mut(p);
        let had = SetAside {
            rest: less_pool(&ps.mana_pool, &keep),
            made_by: ps.made_by,
            kept: keep,
            lasting: (ps.combat_mana, ps.turn_mana),
        };
        ps.mana_pool = keep;
        ps.made_by.clip(&keep);
        had
    }

    /// Undo `set_pool_aside` once the spell is paid for.
    #[cold]
    pub(super) fn put_pool_back(&mut self, p: PlayerId, aside: &SetAside) {
        let ps = self.player_mut(p);
        let used = less_pool(&aside.kept, &ps.mana_pool);
        for (i, n) in aside.rest.colored.iter().enumerate() {
            ps.mana_pool.colored[i] += n;
        }
        ps.mana_pool.colorless += aside.rest.colorless;
        (ps.combat_mana, ps.turn_mana) = aside.lasting;
        ps.kept_within_pool();
        ps.made_by = aside.made_by;
        for made in ps.made_by.each_mut() {
            *made = less_pool(made, &used);
        }
        ps.made_by.clip(&ps.mana_pool);
    }

    /// Whether `p` could pay `req` from `sources` and the pool, restricted
    /// mana included where `spend` allows it.
    pub(super) fn payable_for(
        &self,
        p: PlayerId,
        sources: &[(ObjId, Mana)],
        req: &ManaRequirement,
        spend: Spend,
    ) -> bool {
        self.payable_for_with(p, sources, req, spend, 0)
    }

    /// `payable_for` with `life` paid for the rest of the cost.
    pub(super) fn payable_for_with(
        &self,
        p: PlayerId,
        sources: &[(ObjId, Mana)],
        req: &ManaRequirement,
        spend: Spend,
        life: u32,
    ) -> bool {
        // The payment of a special action or of foretelling activates no
        // restricted mana ability.
        let paying = match spend {
            Spend::Special(_) | Spend::Foretell => None,
            _ => Some(Paying::Spend(spend.paying(req))),
        };
        if self.restricted_mana_possible()
            && let Some(all) = self.with_restricted(p, sources, spend.paying(req))
        {
            return self.payable_tapping_for(p, &all, req, &[], life, paying);
        }
        self.payable_tapping_for(p, sources, req, &[], life, paying)
    }

    /// Whether `p` could pay `req` for `spell`, being cast, from `sources`
    /// and mana only for some spells (CR 106.6).
    pub(in crate::engine) fn payable_for_spell(
        &self,
        p: PlayerId,
        spell: ObjId,
        sources: &[(ObjId, Mana)],
        req: &ManaRequirement,
    ) -> bool {
        let life = self.spell_life(spell);
        match self.characteristics(spell) {
            Some(c) => {
                let spend = Spend::Spell(&c, spell, crate::card::SpendWays::default());
                self.payable_for_with(p, sources, req, spend, life)
            }
            None => self.payable_tapping(p, sources, req, &[], life),
        }
    }

    /// `spell_life` of a spell being cast; 0 for a card not cast yet.
    fn cast_life(&self, card: ObjId) -> u32 {
        if self
            .objects
            .get(card)
            .is_some_and(|o| o.zone == Zone::Stack)
        {
            self.spell_life(card)
        } else {
            0
        }
    }

    /// Whether `p` could pay `req` to cast `card` (its current
    /// characteristics), restricted mana included.
    pub(in crate::engine) fn spell_payable(
        &self,
        p: PlayerId,
        card: ObjId,
        req: &ManaRequirement,
    ) -> bool {
        let helpers = self.cost_helpers(p, card);
        let life = self.cast_life(card);
        if helpers.is_empty() && !self.restricted_mana_possible() && life == 0 {
            return self.can_pay(p, req);
        }
        let Some(c) = self.characteristics(card) else {
            return false;
        };
        let mut sources = self.mana_sources(p);
        sources.extend(helpers);
        self.payable_for_with(
            p,
            &sources,
            req,
            Spend::Spell(&c, card, crate::card::SpendWays::default()),
            life,
        )
    }

    /// What convoke, improvise, and delve let `p` use to pay for `spell`
    /// besides mana (CR 702.51a, 702.126a, 702.66a): they apply to the
    /// total cost, a kicker or buyback included (CR 601.2f).
    fn cost_helpers(&self, p: PlayerId, spell: ObjId) -> Sources {
        let Some(o) = self.objects.get(spell) else {
            return Sources::new();
        };
        let keywords = self.spell_keywords(p, self.pool.get(o.def), spell).0;
        if Keyword::helps_pay(keywords) {
            self.helper_sources(p, keywords, 0)
        } else {
            Sources::new()
        }
    }

    /// What paying for `source`'s ability `ab` is (`SpendWays::of_ability`),
    /// with whether the source is a permanent.
    pub(super) fn ability_ways(
        &self,
        source: ObjId,
        ab: &crate::card::ActivatedAbility,
    ) -> crate::card::SpendWays {
        let ways = crate::card::SpendWays::of_ability(ab);
        if self
            .objects
            .get(source)
            .is_some_and(|o| o.zone != Zone::Battlefield)
        {
            ways.with(crate::card::SpendWays::OFF_BATTLEFIELD)
        } else {
            ways
        }
    }

    /// The sources `p` may tap to activate an ability: restricted mana that
    /// allows it first (CR 106.6).
    pub(super) fn ability_sources(
        &self,
        p: PlayerId,
        source: ObjId,
        ab: &crate::card::ActivatedAbility,
    ) -> Sources {
        let sources = self.own_source_last(self.mana_sources(p), source);
        if !self.restricted_mana_possible() {
            return sources;
        }
        let c = self.characteristics(source);
        let ways = self.ability_ways(source, ab);
        let spend = Spend::Ability(c.as_ref(), ways).paying(&self.activation_mana(source, ab, p));
        self.with_restricted(p, &sources, spend).unwrap_or(sources)
    }

    /// `sources` with `source`'s own mana after the other permanents', so
    /// that an ability isn't paid for by tapping its source while something
    /// else could (Mutavault animated to attack; the player chooses the
    /// mana abilities, CR 601.2g, 602.2b, and isn't asked), but before
    /// those that sacrifice themselves for mana.
    fn own_source_last(&self, sources: Sources, source: ObjId) -> Sources {
        let Some(first) = sources.iter().position(|(id, _)| *id == source) else {
            return sources;
        };
        if sources[first..].iter().all(|(id, _)| *id == source) {
            return sources;
        }
        let (own, rest): (Sources, Sources) =
            sources.iter().copied().partition(|(id, _)| *id == source);
        let at = rest
            .iter()
            .position(|(id, _)| self.sacrifices_for_mana(*id))
            .unwrap_or(rest.len());
        let mut out = Sources::new();
        out.extend(rest[..at].iter().copied());
        out.extend(own);
        out.extend(rest[at..].iter().copied());
        out
    }

    /// The sources `p` may tap to unlock a door or turn a permanent face up
    /// (`kind`), paying `req`: restricted mana that allows it first (CR
    /// 106.6).
    pub(in crate::engine) fn special_sources(
        &self,
        p: PlayerId,
        kind: crate::card::SpendWays,
        req: &ManaRequirement,
    ) -> Sources {
        let sources = self.mana_sources(p);
        self.with_restricted(p, &sources, Spend::Special(kind).paying(req))
            .unwrap_or(sources)
    }

    pub(in crate::engine) fn foretell_sources(&self, p: PlayerId) -> Sources {
        let sources = self.mana_sources(p);
        self.with_restricted(p, &sources, Spend::Foretell)
            .unwrap_or(sources)
    }

    /// `p` puts `n` `kind` counters on `id` as a cost (CR 118.3): no
    /// effect puts them there ("If an effect would put one or more
    /// counters", Doubling Season), even for a cost paid while one is
    /// applied, whose controller needn't be the player paying.
    pub(super) fn put_counters_as_cost(
        &mut self,
        p: PlayerId,
        id: ObjId,
        kind: CounterKind,
        n: u32,
    ) {
        let by = self.effect_controller.replace(p);
        let was = std::mem::replace(&mut self.paying_cost, true);
        self.add_counters(id, kind, n);
        self.paying_cost = was;
        self.effect_controller = by;
    }

    /// CR 601.2g–h: activate mana abilities per the plan, then pay from the
    /// pool.
    /// The non-mana parts of a cost (CR 118.3): life, a sacrifice ("~" is
    /// `this`), a discard. The choices were made as the spell or ability was
    /// announced.
    #[allow(clippy::too_many_lines)] // one block per cost part
    pub(super) fn pay_other_costs(
        &mut self,
        p: PlayerId,
        cost: &Cost,
        this: ObjId,
        sacrifice: Option<ObjId>,
        discard: Option<ObjId>,
    ) {
        if cost.life > 0 {
            self.pay_life(p, i32::try_from(cost.life).unwrap_or(i32::MAX));
        }
        // "Pay half your life, rounded up" (CR 107.1a).
        if cost.half_life {
            let life = self.player(p).life.max(0);
            self.pay_life(p, life - life / 2);
        }
        // CR 107.3: "pay X life", X announced as the spell was cast.
        if cost.life_x {
            let x = self.x_of(this);
            self.pay_life(p, i32::try_from(x).unwrap_or(i32::MAX));
        }
        if let Some((k, n)) = cost.remove_counters {
            // "Remove a +1/+1 counter from a creature you control".
            // "Remove two +1/+1 counters from among artifacts you
            // control".
            if let Some(f) = &cost.remove_among {
                let picks = if self.pays_by_hand(p) {
                    self.counters_by_hand(p, f, k, n, this)
                } else {
                    self.counters_among(p, f, k, n, this).unwrap_or_default()
                };
                for (from, m) in picks {
                    self.remove_counters(from, k, m);
                }
            } else if let Some(from) = if cost.remove_from_creature {
                // The paying player's choice of creature (CR 602.2b).
                let cands: Vec<ObjId> = self
                    .creatures_of(p)
                    .filter(|id| self.objects[*id].counters(k) >= n)
                    .collect();
                self.choose_cost_picks(p, cands, 1, None, false)
                    .first()
                    .copied()
            } else if cost.remove_time {
                let cands: Vec<ObjId> = self.time_counter_bearers(p).collect();
                self.choose_cost_picks(p, cands, 1, None, false)
                    .first()
                    .copied()
            } else {
                Some(this)
            } {
                if k == CounterKind::Any {
                    self.remove_any_counters_chosen(p, from, n);
                } else if cost.remove_time && self.is_in(from, Zone::Exile) {
                    // The last one lets its owner cast it (CR 702.62a).
                    self.remove_exiled_counters(from, k, n);
                } else {
                    self.remove_counters(from, k, n);
                }
            }
        }
        // CR 701.43a: an exerted permanent won't untap during its
        // controller's next untap step.
        if cost.exert
            && let Some(o) = self.objects.get(this)
        {
            let by = o.controller;
            self.exerted.push((this, by));
            self.note_exert(this);
        }
        if cost.discard_hand {
            let hand: Vec<ObjId> = self.player(p).hand.clone();
            for c in hand {
                self.discard_card(p, c);
            }
        }
        // "Sacrifice all lands you control" (CR 701.21): every one the
        // payer controls as the cost is paid, the source too if it matches.
        if let Some(f) = &cost.sacrifice_all {
            let all: Vec<ObjId> = self
                .battlefield
                .iter()
                .copied()
                .filter(|id| {
                    self.objects[*id].controller == p && self.filter_matches(f, *id, this, p)
                })
                .collect();
            // At once: each sees the others go (CR 603.10a), as below.
            let together = self.begin_together(all.len());
            for s in all {
                self.sacrifice(s);
            }
            self.end_together(together);
        }
        // "Put a -1/-1 counter on this creature" (CR 118.3).
        if let Some((k, n)) = cost.put_counters {
            self.put_counters_as_cost(p, this, k, n);
        }
        if cost.reveal_hand {
            self.reveal_hand(p);
        }
        // CR 702.57a: "Reveal this card from your hand".
        if cost.reveal_self
            && let Some(o) = self.objects.get_mut(this)
        {
            o.revealed = u8::MAX;
        }
        if cost.energy > 0 {
            self.spend_energy(p, cost.energy);
        }
        if let Some(b) = &cost.behold {
            self.pay_behold(p, b, this);
        }
        if cost.blight > 0
            && let Some(c) = self.choose_blight(p)
        {
            self.put_counters_as_cost(p, c, CounterKind::MinusOneMinusOne, cost.blight);
        }
        if cost.evidence > 0 {
            let before = self.player(p).exile.len();
            // "where X is the total mana value of the permanents this spell
            // targets" (CR 601.2h: after the targets).
            let n = if cost.evidence == crate::card::EVIDENCE_TARGETS {
                self.targets_mana_value(this, None)
            } else {
                cost.evidence
            };
            if n > 0 {
                self.collect_evidence(p, n, this);
            }
            // "Collect evidence 6: ..." on a permanent that refers to the
            // cards "exiled with it" (Kylox's Voltstrider, CR 607.2a): the
            // cards the cost exiled are linked to it.
            if self
                .objects
                .get(this)
                .is_some_and(|o| o.zone == Zone::Battlefield && self.pool.get(o.def).links_exile)
            {
                let new: Vec<ObjId> = self.player(p).exile.iter().skip(before).copied().collect();
                for c in new {
                    self.link_exile(this, c, false);
                }
            }
        }
        // A processor's cost (CR 400.3: to the owner's graveyard).
        // The payer chooses each (CR 601.2h); unanswered, the longest
        // exiled.
        if cost.process > 0 {
            let mut cands = self.process_candidates(p);
            let mut picks: Vec<ObjId> = Vec::new();
            while picks.len() < cost.process as usize && !cands.is_empty() {
                // All of them, or alike: nothing to choose.
                let id = if cands.len() + picks.len() <= cost.process as usize {
                    cands[0]
                } else {
                    self.pick_exiled(p, &cands, false).unwrap_or(cands[0])
                };
                cands.retain(|c| *c != id);
                picks.push(id);
            }
            for id in picks {
                self.move_object(id, Zone::Graveyard, false);
            }
        }
        if cost.forage {
            let def = self.objects.get(this).map(|o| o.def);
            self.forage(p, this, def, PaidFor::CastOrActivate);
        }
        // CR 702.167a: craft's materials, graveyard cards first.
        if let Some(f) = cost.craft.as_deref() {
            for m in self.choose_craft_picks(p, f, this) {
                if self.objects[m].zone == Zone::Battlefield {
                    self.craft_exiled.push(m);
                }
                self.move_object(m, Zone::Exile, true);
            }
        }
        // "Mill a card" (CR 701.17a).
        if cost.mill > 0 {
            self.mill(p, cost.mill);
        }
        // "Exile the top ten cards of your library".
        for _ in 0..cost.exile_top {
            let Some(top) = self.player(p).library.last().copied() else {
                break;
            };
            self.move_object(top, Zone::Exile, true);
        }
        // "Sacrifice a green creature, a white creature, and a blue
        // creature": the payer chooses one for each filter in turn among
        // those that leave the rest payable, then they are sacrificed
        // together (CR 701.21a).
        if let Some(fs) = cost.sac_also.as_deref() {
            let cands: Vec<Vec<ObjId>> = fs
                .iter()
                .map(|f| self.sac_also_candidates(p, f, cost, this))
                .collect();
            let mut picks: Vec<ObjId> = Vec::with_capacity(cands.len());
            for i in 0..cands.len() {
                let ok: Vec<ObjId> = cands[i]
                    .iter()
                    .copied()
                    .filter(|c| {
                        let mut t = picks.clone();
                        if t.contains(c) {
                            return false;
                        }
                        t.push(*c);
                        GameState::craft_assign(&cands, i + 1, &mut t)
                    })
                    .collect();
                if ok.is_empty() {
                    break;
                }
                picks.push(self.choose_cost_picks(p, ok, 1, None, true)[0]);
            }
            let together = self.begin_together(picks.len());
            for s in picks {
                self.sacrifice(s);
            }
            self.end_together(together);
        }
        if let Some((part, n)) = cost.part {
            // Hankyu's counters are on the granter the choice carried.
            let on = match part {
                crate::card::CostPart::AimCounters => sacrifice.unwrap_or(this),
                _ => this,
            };
            self.pay_cost_part(p, part, n, on);
        }
        // CR 606.4: loyalty costs are counters put on or removed from the
        // planeswalker.
        if cost.loyalty > 0 {
            self.put_counters_as_cost(p, this, CounterKind::Loyalty, cost.loyalty.unsigned_abs());
        } else if cost.loyalty < 0 {
            self.remove_counters(this, CounterKind::Loyalty, cost.loyalty.unsigned_abs());
        }
        match cost.sacrifice {
            Some(SacCost::This) => self.sacrifice(this),
            // "Sacrifice Blazing Torch": the granter the choice carried.
            Some(SacCost::Granter) => {
                if let Some(g) = sacrifice
                    && self.objects.contains_key(g)
                {
                    match cost.chosen {
                        crate::card::ChosenCost::Sacrifice | crate::card::ChosenCost::Return => {
                            self.sacrifice(g);
                        }
                        // "Exile The Dominion Bracelet".
                        crate::card::ChosenCost::Exile => {
                            self.move_object(g, Zone::Exile, false);
                        }
                        // "Tap Fishing Pole".
                        crate::card::ChosenCost::Tap => {
                            self.tap(g);
                            self.note_tapped_for_cost(g);
                        }
                        // "Unattach Leonin Bola": it stays on the
                        // battlefield, unattached (CR 701.3d).
                        crate::card::ChosenCost::Unattach => {
                            if let Some(from) = self.objects[g].attached_to.take() {
                                self.cbump();
                                self.emit(Event::Unattached { obj: g, from });
                            }
                        }
                        // Only with `SacCost::Filter` (the parser's).
                        crate::card::ChosenCost::Untap => self.untap(g),
                    }
                }
            }
            // "Exile one or more other artifacts you control with total
            // mana value X": `count` is the X.
            Some(SacCost::Filter(ref f)) if cost.sacrifice_any == 5 => {
                let picks = self.choose_mv_total_picks(p, f, this, cost.count);
                let together = self.begin_together(picks.len());
                for s in picks {
                    self.move_object(s, Zone::Exile, false);
                }
                self.end_together(together);
            }
            // "Sacrifice X Goats" (an activated ability's, `sacrifice_any`):
            // no first choice came with the action; the player chooses
            // each of the X.
            Some(SacCost::Filter(ref f))
                if sacrifice.is_none()
                    && cost.sacrifice_any > 0
                    && cost.chosen == crate::card::ChosenCost::Sacrifice =>
            {
                let cands = self.sacrifice_candidates(p, f, this, Some(PaidFor::CastOrActivate));
                let picks = self.choose_cost_picks(p, cands, cost.count as usize, None, true);
                let together = self.begin_together(picks.len());
                for s in picks {
                    self.sacrifice(s);
                }
                self.end_together(together);
            }
            Some(SacCost::Filter(ref f)) => {
                if let Some(first) = sacrifice {
                    // "Sacrifice two Goblins": the one chosen with the
                    // action, then the player's choice of each of the rest.
                    let picks: SmallVec<[ObjId; 4]> = if cost.count > 1 && cost.different_names {
                        // "with different names" (CR 201.2): each of the
                        // rest named unlike those chosen before it.
                        let mut picks: SmallVec<[ObjId; 4]> = smallvec::smallvec![first];
                        while picks.len() < cost.chosen_count() {
                            let mut cands = self.sacrifice_candidates(
                                p,
                                f,
                                this,
                                cost.sacrifices_for(PaidFor::CastOrActivate),
                            );
                            cands.retain(|c| {
                                picks
                                    .iter()
                                    .all(|q| self.objects[*q].def != self.objects[*c].def)
                            });
                            let one = self.choose_cost_picks(
                                p,
                                cands,
                                1,
                                None,
                                cost.chosen == crate::card::ChosenCost::Sacrifice,
                            );
                            if one.is_empty() {
                                break;
                            }
                            picks.extend(one);
                        }
                        picks
                    } else if cost.count > 1 {
                        let mut cands = self.sacrifice_candidates(
                            p,
                            f,
                            this,
                            cost.sacrifices_for(PaidFor::CastOrActivate),
                        );
                        if cost.chosen == crate::card::ChosenCost::Untap {
                            self.retain_untappable(&mut cands);
                        }
                        self.choose_cost_picks(
                            p,
                            cands,
                            cost.chosen_count(),
                            Some(first),
                            cost.chosen == crate::card::ChosenCost::Sacrifice,
                        )
                    } else {
                        smallvec::smallvec![first]
                    };
                    let together = matches!(
                        cost.chosen,
                        crate::card::ChosenCost::Sacrifice
                            | crate::card::ChosenCost::Return
                            | crate::card::ChosenCost::Exile
                    ) && self.begin_together(picks.len());
                    for s in picks {
                        // The mana payment may have sacrificed the pick
                        // for its own mana (a Treasure chosen for
                        // Disappearing Act's "return a permanent you
                        // control"): nothing is left to move. See
                        // KNOWN-ISSUES.md.
                        if !self.objects.contains_key(s) {
                            continue;
                        }
                        match cost.chosen {
                            crate::card::ChosenCost::Sacrifice => self.sacrifice(s),
                            crate::card::ChosenCost::Return => {
                                self.move_object(s, Zone::Hand, false);
                            }
                            crate::card::ChosenCost::Exile => {
                                let new = self.move_object(s, Zone::Exile, false);
                                // CR 607.2q: a card exiled to pay a
                                // permanent spell's cost is "exiled with"
                                // the permanent it becomes (Fear of
                                // Abduction).
                                if self.objects.get(this).is_some_and(|o| {
                                    o.zone == Zone::Stack && self.pool.get(o.def).links_exile
                                }) && self
                                    .objects
                                    .get(new)
                                    .is_some_and(|o| o.zone == Zone::Exile)
                                {
                                    self.link_exile(this, new, false);
                                }
                            }
                            crate::card::ChosenCost::Tap => {
                                self.tap(s);
                                self.note_tapped_for_cost(s);
                            }
                            // "Unattach this Equipment" (Sunforger).
                            crate::card::ChosenCost::Unattach => {
                                if let Some(from) = self.objects[s].attached_to.take() {
                                    self.cbump();
                                    self.emit(Event::Unattached { obj: s, from });
                                }
                            }
                            // "Untap two tapped creatures you control"
                            // (Halo Fountain).
                            crate::card::ChosenCost::Untap => self.untap(s),
                        }
                    }
                    self.end_together(together);
                }
            }
            None => {}
        }
        // "Exile any number of black cards from your graveyard with
        // fifteen or more black mana symbols among their mana costs": the
        // payer's choice of each (CR 601.2h), until the symbols are
        // enough, then of any more, or done (`choose done` in scenarios;
        // unscripted, the cards with the most symbols, as few as will do).
        if let Some((color, n)) = cost.exile_pips {
            let mut cands = self.pip_cards(p, color, this);
            let mut total = 0;
            while !cands.is_empty() {
                let enough = total >= u32::from(n);
                let mut options: Vec<Choice> = Vec::new();
                if enough {
                    options.push(Choice::Done);
                }
                options.extend(cands.iter().map(|(c, _)| cost_pick_choice(*c, false)));
                let k = self.choose_mid(p, DecisionKind::ChooseCard, options);
                if enough && k == 0 {
                    break;
                }
                let (id, pips) = cands.remove(k - usize::from(enough));
                total += pips;
                self.move_object(id, Zone::Exile, true);
            }
        }
        // "Exile two cards from your graveyard": the oldest that match,
        // sparing what the spell or ability being paid for (the top of the
        // stack) targets.
        if let Some(g) = &cost.exile_cards {
            let mut cands = self.exile_candidates(p, g, this);
            if g.top {
                cands.reverse();
            }
            if let Some(top) = self.stack.last().and_then(|t| self.objects.get(*t)) {
                cands.sort_by_key(|c| top.targets.contains(&Target::Object(*c)));
            }
            // The payer chooses each (CR 601.2h): which cards escape
            // leaves in the graveyard matters.
            let gone = self.choose_cost_picks(p, cands.into_vec(), g.n as usize, None, false);
            // "a creature card exiled with it" (Ludevic, Necrogenius; CR
            // 607.2a): what the cost of its own ability exiled. The ability
            // that says so may be its other face's.
            let links = self.objects.get(this).is_some_and(|o| {
                let d = self.pool.get(o.def);
                o.zone == Zone::Battlefield
                    && (d.links_exile || d.faces.iter().any(|f| self.pool.get(*f).links_exile))
            });
            for id in gone {
                let new = self.move_object(id, Zone::Exile, true);
                if links && self.is_in(new, Zone::Exile) {
                    self.link_exile(this, new, false);
                }
            }
        }
        // "Discard X cards" as an activation cost (Gix, Yawgmoth Praetor):
        // X is announced after the action is chosen, so no card came with
        // it; the first is chosen here, the rest below.
        let discard = if discard.is_none() && cost.discard_x && !cost.discard_random {
            let cands = self.discard_candidates(p, cost.discard_filter.as_ref(), this);
            self.choose_cost_picks(p, cands, cost.discard.min(1) as usize, None, false)
                .first()
                .copied()
        } else {
            discard
        };
        if cost.discard_random {
            // CR 701.9b: the cards are chosen at random from the hand,
            // drawing on the game's random number generator.
            for _ in 0..cost.discard {
                let n = self.player(p).hand.len();
                if n == 0 {
                    break;
                }
                let i = rand::Rng::random_range(&mut self.rng, 0..n);
                let card = self.player(p).hand[i];
                self.discard_card(p, card);
            }
        } else if cost.discard > 0
            && let Some(c) = discard.filter(|c| self.objects.contains_key(*c))
        {
            // "with the same name": the first card's, read before it moves.
            let first_def = self.objects[c].def;
            if cost.hand_to_top {
                // "Put a card from your hand on top of your library".
                self.put_in_library(c, crate::card::LibraryPlace::Top);
            } else {
                // "Exile a blue card with mana value X from your hand"
                // (the Shoals; CR 107.3): X is the card's mana value.
                if cost.discard_x_value {
                    let mv = self.pool.get(self.objects[c].def).mana_cost.mana_value();
                    self.x_values.retain(|(id, _)| *id != this);
                    self.x_values.push((this, mv));
                }
                self.discard_or_exile(p, c, cost.discard_exile);
            }
            // "Discard two cards": the card chosen with the action, then
            // the player's choice of each of the rest (CR 601.2h), asked
            // as the cost is paid; nothing is asked when every card that
            // could be chosen is needed.
            for left in (1..cost.discard).rev() {
                let cands: Vec<ObjId> = self
                    .player(p)
                    .hand
                    .iter()
                    .copied()
                    .filter(|id| {
                        *id != this
                            && cost.discard_filter.as_ref().is_none_or(|f| {
                                let o = &self.objects[*id];
                                let ch = self.zone_characteristics(*id, o);
                                f.matches(*id, o.owner, &ch, None, Some(p))
                                    && self.status_ok(f, *id)
                                    // "with the same name": the first
                                    // card's.
                                    && (!f.status.same_name
                                        || self.pool.defs_share_name(o.def, first_def))
                            })
                    })
                    .collect();
                if cands.is_empty() {
                    break;
                }
                let k = if cands.len() <= left as usize || self.interchangeable(&cands) {
                    0
                } else {
                    let options: Vec<Choice> = cands
                        .iter()
                        .map(|c| Choice::Discard {
                            card: *c,
                            def: self.objects[*c].def,
                        })
                        .collect();
                    self.choose_mid(p, DecisionKind::ChooseCard, options)
                };
                self.discard_or_exile(p, cands[k], cost.discard_exile);
            }
        }
    }

    /// A card leaving the hand for a cost: discarded, or with
    /// `Cost::discard_exile` exiled ("exile a blue card from your hand").
    fn discard_or_exile(&mut self, p: PlayerId, card: ObjId, exile: bool) {
        if exile {
            self.move_object(card, Zone::Exile, true);
        } else {
            self.discard_card(p, card);
        }
    }

    /// Craft's materials (CR 702.167a, 601.2h): for each in turn, the
    /// card or permanent `p` chooses among those that leave the rest
    /// payable; for "one or more", then any number of other matching
    /// ones, one at a time with "done". Unanswered, a graveyard card where
    /// one will do, then every other matching graveyard card
    /// (`craft_picks`).
    fn choose_craft_picks(
        &mut self,
        p: PlayerId,
        craft: &crate::card::Craft,
        this: ObjId,
    ) -> Vec<ObjId> {
        let cands: Vec<Vec<ObjId>> = craft
            .materials
            .iter()
            .map(|f| self.craft_candidates(p, f, this))
            .collect();
        let mut picks: Vec<ObjId> = Vec::with_capacity(cands.len());
        for i in 0..cands.len() {
            let ok: Vec<ObjId> = cands[i]
                .iter()
                .copied()
                .filter(|c| {
                    let mut t = picks.clone();
                    if t.contains(c) {
                        return false;
                    }
                    t.push(*c);
                    GameState::craft_assign(&cands, i + 1, &mut t)
                })
                .collect();
            if ok.is_empty() {
                return picks;
            }
            // Graveyard cards first, the old pick.
            let mut ok = ok;
            let grave = &self.player(p).graveyard;
            ok.sort_by_key(|c| !grave.contains(c));
            picks.push(self.choose_cost_picks(p, ok, 1, None, false)[0]);
        }
        if craft.or_more
            && let Some(last) = cands.last()
        {
            // Any number more; unanswered, every other graveyard card.
            let grave = &self.player(p).graveyard;
            let mut rest: Vec<(ObjId, bool)> = last
                .iter()
                .filter(|c| !picks.contains(c))
                .map(|c| (*c, grave.contains(c)))
                .collect();
            rest.sort_by_key(|(_, g)| !g);
            while !rest.is_empty() {
                let defaults = rest.iter().filter(|(_, g)| *g).count();
                let mut options: Vec<Choice> = rest
                    .iter()
                    .map(|(c, _)| cost_pick_choice(*c, false))
                    .collect();
                options.insert(defaults, Choice::Done);
                let k = self.choose_mid(p, DecisionKind::ChooseCard, options);
                if k == defaults {
                    break;
                }
                picks.push(rest.remove(k - usize::from(k > defaults)).0);
            }
        }
        picks
    }

    /// Note that `p` activated a mana ability of `id`: for "if you
    /// activated an ability of an artifact this turn", and for "target
    /// planeswalker that was activated this turn" (Cut Short).
    pub(super) fn note_artifact_ability(&mut self, p: PlayerId, id: ObjId) {
        if self
            .objects
            .get(id)
            .is_some_and(|o| !self.pool.get(o.def).is_land())
            && !self.walkers_activated.contains(&id)
            && self.is_planeswalker(id)
        {
            self.walkers_activated.push(id);
        }
        let bit = 1u8 << p.index().min(7);
        if self.artifact_ability_used & bit == 0
            && self
                .characteristics(id)
                .is_some_and(|c| c.types.contains(crate::card::CardType::Artifact))
        {
            self.artifact_ability_used |= bit;
        }
    }

    /// Remember a permanent tapped to pay a cost, for "the tapped
    /// creature's power" as the ability resolves, or by a resolving
    /// "tap any number of ..." (`ThisWay::Tapped`).
    pub(super) fn note_tapped_for_cost(&mut self, id: ObjId) {
        let Some(owner) = self.objects.get(id).map(|o| o.owner) else {
            return;
        };
        if let Some(log) = &mut self.this_way {
            log.moved.push(crate::state::Moved {
                old: id,
                new: id,
                from: Zone::Battlefield,
                to: Zone::Battlefield,
                owner,
                sacrificed: false,
                destroyed: false,
                milled: false,
                drawn: false,
                returned: false,
                modified: false,
            });
        }
    }

    /// `want` (what `spell`'s own text asks about the mana spent to cast
    /// it) with what the triggered abilities of `caster`'s permanents ask
    /// about it, those that trigger on its cast: "Whenever you cast a
    /// creature spell, if {S} of any of that spell's colors was spent to
    /// cast it" (Boreal Outrider), "if three or more mana from creatures
    /// was spent" (Inga and Esika). Payment then spends that mana where it
    /// can, as a player would.
    #[cold]
    #[inline(never)]
    pub(super) fn watched_spent_use(
        &self,
        caster: PlayerId,
        spell: ObjId,
        mut want: crate::card::SpentUse,
    ) -> crate::card::SpentUse {
        use crate::card::{Condition, SpentKind, StaticCondition, TriggerSpec, Who};
        let Some(sc) = self.characteristics(spell) else {
            return want;
        };
        for id in self.permanents_of(caster) {
            if !self.flags_of(&self.objects[id]).watches_spent() {
                continue;
            }
            let Some(c) = self.characteristics(id) else {
                continue;
            };
            for a in &c.abilities {
                let AbilityDef::Triggered(t) = self.pool.ability(*a) else {
                    continue;
                };
                let Some(Condition::Static(i)) = t.condition else {
                    continue;
                };
                let StaticCondition::ManaSpent {
                    kind,
                    at_least,
                    that: true,
                } = *self.pool.condition(i)
                else {
                    continue;
                };
                let fits = match &t.trigger {
                    TriggerSpec::CastsFiltered {
                        whose: Who::You,
                        filter,
                        ..
                    } => filter.matches_characteristics(&sc),
                    TriggerSpec::CastsSpell {
                        whose: Who::You,
                        noncreature,
                        instant_or_sorcery,
                        ..
                    } => {
                        (!*noncreature || !sc.is_creature())
                            && (!*instant_or_sorcery
                                || sc.types.contains(crate::card::CardType::Instant)
                                || sc.types.contains(crate::card::CardType::Sorcery))
                    }
                    _ => false,
                };
                if !fits {
                    continue;
                }
                match kind {
                    SpentKind::Snow | SpentKind::SnowOfItsColors => want.snow = true,
                    SpentKind::Creature => want.creature = true,
                    SpentKind::Color(col) => {
                        let w = &mut want.colors[col as usize];
                        *w = (*w).max(at_least);
                    }
                    SpentKind::Treasure => want.treasure = want.treasure.max(1),
                    SpentKind::Colors => want.converge = true,
                    SpentKind::Total | SpentKind::Colorless | SpentKind::SameColor => {}
                }
            }
        }
        want
    }

    /// Pay costs for the stack object `obj`, remembering what they
    /// sacrificed or discarded for "the sacrificed creature" and "If a
    /// Saproling was sacrificed this way" as it resolves.
    pub(super) fn pay_costs_recorded(&mut self, obj: ObjId, pay: impl FnOnce(&mut Self)) {
        let outer = self.this_way.replace(crate::state::ThisWayLog::default());
        pay(self);
        let paid = std::mem::replace(&mut self.this_way, outer).map(|l| l.moved);
        if let Some(paid) = paid
            && !paid.is_empty()
        {
            // Costs paid in parts (web-slinging's return, then the rest).
            match self.paid_costs.iter_mut().find(|(o, _)| *o == obj) {
                Some((_, moved)) => moved.extend(paid),
                None => self.paid_costs.push((obj, paid)),
            }
        }
    }

    /// Pay `generic` mana for a combat tax (CR 508.1h, 509.1g): the
    /// player activates mana abilities for it, so chooses the permanents
    /// tapped, one mana at a time (`DecisionKind::ChooseCard`), each pick
    /// one that leaves the rest payable, the engine's own pick first.
    /// Nothing is asked where the candidates are alike (all Plains) or the
    /// payment needs more than tapping lands for one mana each; the rest
    /// is paid as `pay` would.
    pub(in crate::engine) fn pay_tax_chosen(&mut self, p: PlayerId, generic: u32) {
        if generic == 0 {
            return;
        }
        let req_of = |n: u32| ManaRequirement {
            generic: n,
            ..Default::default()
        };
        // A player who pays by hand is asked by `pay`.
        while !self.pays_by_hand(p) {
            let ps = self.player(p);
            let (pool, life) = (ps.mana_pool, ps.life);
            if pool.total() >= generic {
                break;
            }
            let req = req_of(generic);
            let mut sources = self.mana_sources(p);
            if self.restricted_mana_possible()
                && let Some(all) = self.with_restricted(p, &sources, cost_spend(&req))
            {
                sources = all;
            }
            let Some((plan, _, _)) = resolve_payment(&sources, &pool, &req, life) else {
                break;
            };
            let Some(&(first, _)) = plan.first() else {
                break;
            };
            let unrestricted = |id: ObjId| pool_unit_index(id).is_none() && act_unit(id).is_none();
            if !unrestricted(first) {
                break;
            }
            let one = req_of(generic - 1);
            let mut cands: Vec<ObjId> = vec![first];
            for &(id, _) in &sources {
                if !cands.contains(&id)
                    && unrestricted(id)
                    && payment_plan_from(&without(&sources, &[id]), &pool, &one, life).is_some()
                {
                    cands.push(id);
                }
            }
            if cands.len() < 2 || self.interchangeable(&cands) {
                break;
            }
            let options: Vec<Choice> = cands
                .iter()
                .map(|c| Choice::Target(Target::Object(*c)))
                .collect();
            let k = self.choose_mid(p, DecisionKind::ChooseCard, options);
            let c = cands[k.min(cands.len() - 1)];
            let Some(&(_, made)) = sources.iter().find(|(s, _)| *s == c) else {
                break;
            };
            let one_tap: Sources = smallvec::smallvec![(c, generic_mana(made))];
            self.tap_for_plan(p, &one_tap);
        }
        self.pay(p, &req_of(generic));
    }

    pub(in crate::engine) fn pay(&mut self, p: PlayerId, req: &ManaRequirement) {
        let req = &self.spent_freely(p, req);
        let mut sources = self.mana_sources(p);
        if self.restricted_mana_possible()
            && let Some(all) = self.with_restricted(p, &sources, cost_spend(req))
        {
            sources = all;
        }
        self.pay_from(p, req, &sources, None);
    }

    /// `pay` from these sources (a spell's, with convoke or improvise).
    /// Restricted mana (CR 106.6) is in `sources` only where it may be
    /// spent, and the plan taps a source only once the pool can't cover
    /// that part of the cost, so all the mana it makes is spent here and
    /// none is left in the pool to be spent on something else.
    /// `exclude` is the source of an ability being paid for, whose own
    /// mana abilities are not activated (see `payable`).
    pub(in crate::engine) fn pay_from(
        &mut self,
        p: PlayerId,
        req: &ManaRequirement,
        sources: &Sources,
        exclude: Option<ObjId>,
    ) {
        let barred = Barred {
            source: exclude,
            ..Barred::default()
        };
        self.pay_from_barred(p, req, sources, barred);
    }

    /// What the rest of a cost leaves of `life` (`Barred::life`).
    pub(super) fn life_besides(life: i32, barred: Barred<'_>) -> i32 {
        if barred.life == 0 {
            return life;
        }
        life.saturating_sub(i32::try_from(barred.life).unwrap_or(i32::MAX))
            .max(0)
    }

    /// `pay_from`, as `payable_barred`.
    pub(in crate::engine) fn pay_from_barred(
        &mut self,
        p: PlayerId,
        req: &ManaRequirement,
        sources: &Sources,
        barred: Barred<'_>,
    ) {
        self.begin_payment();
        // CR 601.2g-h: the player chooses; what they leave is paid as ever.
        if self.pays_by_hand(p) {
            let mut sources = self
                .spare_sources(sources, barred)
                .unwrap_or_else(|| sources.clone());
            let (req, life) = self.pay_steps(p, req, &mut sources, barred);
            self.pay_rest(p, &req, &sources, barred.and_life(life));
            self.pay_symbols_life(p, life);
            return;
        }
        self.pay_rest(p, req, sources, barred);
    }

    /// Forget what the last payment spent: riders count only for the spell
    /// this payment casts.
    fn begin_payment(&mut self) {
        if !self.spent_riders.is_empty() {
            self.spent_riders.clear();
        }
        self.spent_uncounterable = false;
    }

    /// The life a payment by hand settled on for Phyrexian symbols (CR
    /// 107.4f).
    fn pay_symbols_life(&mut self, p: PlayerId, life: u32) {
        if life > 0 {
            self.pay_life(p, i32::try_from(life).unwrap_or(i32::MAX));
        }
    }

    /// The canonical payment of `req`, or of what a payment by hand left.
    fn pay_rest(
        &mut self,
        p: PlayerId,
        req: &ManaRequirement,
        sources: &Sources,
        barred: Barred<'_>,
    ) {
        let spare = self.spare_sources(sources, barred);
        let sources = spare.as_ref().unwrap_or(sources);
        let ps = self.player(p);
        let left = Self::life_besides(ps.life, barred);
        if req.asks_snow()
            && let Some((plan, req, life, floated)) = self.snow_payment(
                sources,
                &ps.mana_pool,
                ps.made_by.of(MadeBy::SNOW),
                req,
                left,
            )
        {
            self.tap_for_plan(p, &plan);
            let marks = *self.player(p).made_by.of(MadeBy::SNOW);
            self.finish_payment(p, &req, life);
            // What paid {S} was the snow sources' mana, asked about or not.
            if !floated.is_empty() {
                let ps = self.player_mut(p);
                let snow = ps.made_by.of_mut(MadeBy::SNOW);
                *snow = snow.min_each(&less_pool(&marks, &floated));
            }
            return;
        }
        let Some((plan, req, life)) = resolve_payment(sources, &ps.mana_pool, req, left) else {
            let plan = self
                .ability_plan(p, sources, &ps.mana_pool, req, left, barred)
                .expect("cast was offered only when payable");
            self.pay_with_abilities(p, &plan);
            return;
        };
        let preferred;
        let plan = if self.restricted_mana_sources > 0 {
            preferred = self.prefer_uncounterable(plan, sources, &req);
            &preferred
        } else {
            &plan
        };
        let restricted_first;
        let (plan, req) = if !self.restricted_pool.is_empty() && !ps.mana_pool.is_empty() {
            restricted_first = self.restricted_pool_first(p, plan, sources, &req);
            (&restricted_first.0, restricted_first.1)
        } else {
            (plan, req)
        };
        // Lands under Mana Flare or Mana Reflection make more than the one
        // mana each that the plan counts: tap no more of them than the
        // cost takes.
        if self.mana_trigger_sources > 0
            && plan.len() > 1
            && plan.iter().all(|(id, _)| {
                self.objects
                    .get(*id)
                    .is_some_and(|o| !self.flags_of(o).has_restricted_mana())
            })
            && let Some(mut fewer) = self.fewer_taps(p, plan, sources, &req)
        {
            fewer.life = life;
            self.pay_with_abilities(p, &fewer);
            return;
        }
        self.tap_for_plan(p, plan);
        self.finish_payment(p, &req, life);
    }

    /// `plan` and `req` changed to spend restricted mana in `p`'s pool
    /// (CR 106.6) in place of unrestricted mana the pool would pay with,
    /// keeping the mana that could pay for anything, as a player would.
    /// Each unit taken pays one symbol of `req` it can (its color, {C}, or
    /// generic), named in the returned requirement as its own kind so that
    /// the pool pays exactly that symbol with it; it is taken only where
    /// what is left in the pool afterwards is unrestricted mana alone.
    #[cold]
    #[inline(never)]
    fn restricted_pool_first(
        &self,
        p: PlayerId,
        plan: &Sources,
        sources: &Sources,
        req: &ManaRequirement,
    ) -> (Sources, ManaRequirement) {
        let free = self.player(p).mana_pool;
        let mut have = free;
        for (_, m) in plan {
            have.add(*m);
        }
        let mut plan = plan.clone();
        // What `have` still pays, and the symbols the units taken pay.
        let mut rest = *req;
        let mut forced = ManaRequirement::default();
        for &(id, m) in sources {
            if pool_unit_index(id).is_none() || plan.iter().any(|(s, _)| *s == id) {
                continue;
            }
            let mut r = rest;
            let mut f = forced;
            match m {
                Mana::Colored(c) if r.colored[c as usize] > 0 => {
                    r.colored[c as usize] -= 1;
                    f.colored[c as usize] += 1;
                }
                Mana::Colorless if r.colorless > 0 => {
                    r.colorless -= 1;
                    f.colorless += 1;
                }
                Mana::Colored(c) if r.generic > 0 => {
                    r.generic -= 1;
                    f.colored[c as usize] += 1;
                }
                Mana::Colorless if r.generic > 0 => {
                    r.generic -= 1;
                    f.colorless += 1;
                }
                _ => continue,
            }
            let Some(left) = have.payment_plan(&r) else {
                continue;
            };
            let within = left.colored.iter().zip(free.colored).all(|(l, f)| *l <= f)
                && left.colorless <= free.colorless;
            if within {
                plan.push((id, m));
                rest = r;
                forced = f;
            }
        }
        rest.add(&forced);
        (plan, rest)
    }

    /// Whether the payment source entry `(id, made)` is mana of a
    /// permanent's restricted ability that makes the spell it pays for
    /// uncounterable (Cavern of Souls's "Add one mana of any color. Spend
    /// this only to cast a creature spell of the chosen type, and that
    /// spell can't be countered."), not its plain {C}.
    pub(super) fn uncounterable_entry(&self, id: ObjId, made: Mana) -> bool {
        made != Mana::Colorless
            && self
                .objects
                .get(id)
                .is_some_and(|o| o.zone == Zone::Battlefield)
            && self.characteristics(id).is_some_and(|c| {
                c.abilities.iter().any(|a| {
                    matches!(self.pool.ability(*a), AbilityDef::RestrictedMana { restriction, .. }
                        if restriction.ways.has(crate::card::SpendWays::UNCOUNTERABLE))
                })
            })
    }

    /// The permanent whose mana would make `spell` uncounterable as it is
    /// paid for (`uncounterable_entry`), when `req` could be paid without
    /// that mana too: then its caster chooses (CR 601.2g-h).
    #[cold]
    #[inline(never)]
    pub(super) fn uncounterable_choice(
        &self,
        spell: ObjId,
        req: &ManaRequirement,
        barred: Barred<'_>,
    ) -> Option<ObjId> {
        let caster = self.objects[spell].controller;
        let mut sources = self.spell_sources(spell);
        if let Some(spare) = self.spare_sources(&sources, barred) {
            sources = spare;
        }
        let source = sources
            .iter()
            .find(|(id, made)| self.uncounterable_entry(*id, *made))?
            .0;
        sources.retain(|(id, made)| !self.uncounterable_entry(*id, *made));
        let ps = self.player(caster);
        self.payable_barred(caster, &sources, &ps.mana_pool, req, ps.life, barred)
            .then_some(source)
    }

    /// `plan` changed to spend the mana that makes its spell uncounterable
    /// (Cavern of Souls) when `sources` offers it: the player would, and
    /// the canonical plan taps a land of the right color first. A source
    /// with such an ability takes the place of another source in the plan,
    /// for the same mana; where it already pays generic mana, it pays it
    /// with colored mana, which only that ability makes.
    #[cold]
    #[inline(never)]
    fn prefer_uncounterable(
        &self,
        mut plan: Sources,
        sources: &Sources,
        req: &ManaRequirement,
    ) -> Sources {
        let restricted = |id: ObjId| {
            self.objects
                .get(id)
                .is_some_and(|o| o.zone == Zone::Battlefield)
                && self.characteristics(id).is_some_and(|c| {
                    c.abilities.iter().any(|a| {
                        matches!(self.pool.ability(*a), AbilityDef::RestrictedMana { restriction, .. }
                            if restriction.ways.has(crate::card::SpendWays::UNCOUNTERABLE))
                    })
                })
        };
        // The color a generic symbol is paid with: one the cost asks for.
        let generic_color = Color::ALL
            .into_iter()
            .zip(req.colored)
            .find(|(_, n)| *n > 0)
            .map_or(Color::ALL[0], |(c, _)| c);
        let mut seen: SmallVec<[ObjId; 2]> = SmallVec::new();
        for &(id, made) in sources {
            if made == Mana::Colorless || seen.contains(&id) || !restricted(id) {
                continue;
            }
            seen.push(id);
            let fits = |m: Mana| match (made, m) {
                (Mana::Any, Mana::Colored(_)) => true,
                (a, b) => a == b,
            };
            if let Some(i) = plan.iter().position(|(s, _)| *s == id) {
                if plan[i].1 == Mana::Colorless && made == Mana::Any {
                    if req.colorless == 0 {
                        plan[i].1 = Mana::Colored(generic_color);
                    } else if let Some(j) =
                        plan.iter().enumerate().skip(i + 1).position(|(_, (s, m))| {
                            *m == Mana::Colorless && !seen.contains(s) && !restricted(*s)
                        })
                    {
                        // It pays a {C} another colorless source could pay
                        // (Thought-Knot Seer with a Wastes): that source
                        // pays the {C}, and it a generic symbol, colored.
                        let j = i + 1 + j;
                        plan[i].0 = plan[j].0;
                        plan[j] = (id, Mana::Colored(generic_color));
                    }
                }
                continue;
            }
            let swap = plan
                .iter()
                .position(|(s, m)| fits(*m) && !seen.contains(s) && !restricted(*s))
                .or_else(|| {
                    (req.colorless == 0 && made == Mana::Any)
                        .then(|| {
                            plan.iter().position(|(s, m)| {
                                *m == Mana::Colorless && !seen.contains(s) && !restricted(*s)
                            })
                        })
                        .flatten()
                });
            if let Some(i) = swap {
                let mana = match plan[i].1 {
                    Mana::Colorless => Mana::Colored(generic_color),
                    m => m,
                };
                plan[i] = (id, mana);
            }
        }
        plan
    }

    /// A payment of `req`, which has `{S}` symbols (CR 107.4h): each paid
    /// with the mana of a different snow source (a snow permanent) that the
    /// plan taps, the rest planned as usual from the other sources and the
    /// pool. Returns the plan, the requirement with `{S}` turned into
    /// generic mana (paid from the pool once the snow sources' mana is
    /// in it), and the life to pay. Mana already in the pool pays no
    /// `{S}`: the pool doesn't remember where its mana came from. A second
    /// mana made as a source is tapped (a triggered mana ability's, whose
    /// own source may be snow: Glittering Frost) is `ability_plan`'s.
    #[cold]
    #[inline(never)]
    pub(super) fn snow_payment(
        &self,
        sources: &[(ObjId, Mana)],
        pool: &crate::mana::ManaPool,
        marks: &crate::mana::ManaPool,
        req: &ManaRequirement,
        life: i32,
    ) -> Option<(Sources, ManaRequirement, u32, crate::mana::ManaPool)> {
        if req.colored_with == crate::mana::ColoredWith::Snow {
            return req.expansions().iter().find_map(|(r, l)| {
                let left = life - i32::try_from(*l).unwrap_or(i32::MAX);
                (left >= 0)
                    .then(|| self.snow_payment(sources, pool, marks, r, left))
                    .flatten()
                    .map(|(plan, r, more, floated)| (plan, r, more + l, floated))
            });
        }
        let k = usize::try_from(req.snow).ok()?;
        let mut rest = *req;
        rest.snow = 0;
        // Each snow source once, with the first mana it's listed for.
        let mut snow: SmallVec<[(ObjId, Mana); 8]> = SmallVec::new();
        for &(id, mana) in sources {
            if snow.iter().any(|(s, _)| *s == id) {
                continue;
            }
            let is_snow = self
                .objects
                .get(id)
                .is_some_and(|o| o.zone == Zone::Battlefield)
                && self
                    .characteristics(id)
                    .is_some_and(|c| c.supertypes.contains(crate::card::Supertype::Snow));
            if is_snow {
                snow.push((id, generic_mana(mana)));
            }
        }
        // Snow mana in the pool first: as much of it as will do.
        let marks = marks.min_each(pool);
        let most = k.min(usize::try_from(marks.total()).unwrap_or(k));
        for j in (1..=most).rev() {
            for floated in picks_of(&marks, u32::try_from(j).unwrap_or(0)) {
                let left = less_pool(pool, &floated);
                if let Some((plan, mut r, l)) =
                    Self::snow_taps(&snow, sources, &left, &rest, k - j, life)
                {
                    r.add(&ManaRequirement {
                        colored: floated.colored,
                        colorless: floated.colorless,
                        ..ManaRequirement::default()
                    });
                    return Some((plan, r, l, floated));
                }
            }
        }
        Self::snow_taps(&snow, sources, pool, &rest, k, life)
            .map(|(plan, r, l)| (plan, r, l, crate::mana::ManaPool::default()))
    }

    /// `snow_payment` with `k` `{S}` paid by tapping sources of `snow`, and
    /// `rest` from the others and `pool`.
    fn snow_taps(
        snow: &[(ObjId, Mana)],
        sources: &[(ObjId, Mana)],
        pool: &crate::mana::ManaPool,
        rest: &ManaRequirement,
        k: usize,
        life: i32,
    ) -> Option<(Sources, ManaRequirement, u32)> {
        if snow.len() < k {
            return None;
        }
        // Every way to choose `k` of them, in order, until the rest of the
        // cost can be paid without them.
        let mut pick: SmallVec<[usize; 4]> = (0..k).collect();
        loop {
            let chosen = |id: ObjId| pick.iter().any(|i| snow[*i].0 == id);
            let others: Sources = sources
                .iter()
                .copied()
                .filter(|(id, _)| !chosen(*id))
                .collect();
            if let Some((plan, mut r, l)) = resolve_payment(&others, pool, rest, life) {
                let mut full: Sources = pick.iter().map(|i| snow[*i]).collect();
                full.extend_from_slice(&plan);
                r.generic += u32::try_from(k).unwrap_or(0);
                return Some((full, r, l));
            }
            // The next combination in lexicographic order.
            let n = snow.len();
            let mut i = k;
            loop {
                if i == 0 {
                    return None;
                }
                i -= 1;
                if pick[i] < n - k + i {
                    break;
                }
            }
            pick[i] += 1;
            for j in i + 1..k {
                pick[j] = pick[j - 1] + 1;
            }
        }
    }

    /// Whether `id` is a Cave, for "mana from a Cave".
    #[cold]
    pub(super) fn is_cave(&self, id: ObjId) -> bool {
        self.characteristics(id)
            .is_some_and(|c| c.has_subtype(crate::card::Subtype::CAVE))
    }

    /// Whether `id` is a snow permanent (CR 205.4g), for "{S} spent".
    #[cold]
    pub(in crate::engine) fn is_snow(&self, id: ObjId) -> bool {
        self.characteristics(id)
            .is_some_and(|c| c.supertypes.contains(crate::card::Supertype::Snow))
    }

    /// Whether `id` is a Treasure (CR 111.10a), for "mana from a Treasure".
    #[cold]
    pub(super) fn is_treasure(&self, id: ObjId) -> bool {
        self.characteristics(id)
            .is_some_and(|c| c.has_subtype(crate::card::Subtype::TREASURE))
    }

    /// What `id` is of the kinds of source `MadeBy` tells apart, a bit for
    /// each.
    #[cold]
    #[inline(never)]
    pub(super) fn source_kinds(&self, id: ObjId) -> u8 {
        use crate::card::{CardType, Subtype, Supertype};
        let Some(c) = self.characteristics(id) else {
            return 0;
        };
        let here = self
            .objects
            .get(id)
            .is_some_and(|o| o.zone == Zone::Battlefield);
        let basic = c.types.contains(CardType::Land) && c.supertypes.contains(Supertype::Basic);
        [
            (MadeBy::TREASURE, c.has_subtype(Subtype::TREASURE)),
            (MadeBy::SNOW, c.supertypes.contains(Supertype::Snow)),
            (MadeBy::CAVE, c.has_subtype(Subtype::CAVE)),
            (MadeBy::CREATURE, here && c.is_creature()),
            (MadeBy::BASIC_LAND, here && basic),
        ]
        .into_iter()
        .filter(|(_, is)| *is)
        .fold(0, |bits, (kind, _)| bits | 1 << kind)
    }

    /// `made`, just put into `p`'s pool, is mana from a source of these
    /// `kinds` (`source_kinds`, `PlayerState::made_by`).
    #[cold]
    #[inline(never)]
    pub(super) fn mark_made_by(&mut self, p: PlayerId, kinds: u8, made: &[(Mana, u32)]) {
        let ps = self.player_mut(p);
        for (kind, marks) in ps.made_by.each_mut().enumerate() {
            if kinds & 1 << kind != 0 {
                for (m, n) in made {
                    marks.add_n(*m, *n);
                }
            }
        }
        ps.made_by.clip(&ps.mana_pool);
    }

    /// `made`, just put into `p`'s pool, is mana from a Treasure.
    #[cold]
    #[inline(never)]
    pub(super) fn mark_treasure_mana(&mut self, p: PlayerId, made: &[(Mana, u32)]) {
        self.mark_made_by(p, 1 << MadeBy::TREASURE, made);
    }

    /// A payment took `p`'s pool from `before` to `after`. If what was
    /// spent is being recorded, the mana from Treasures and the other
    /// sources `MadeBy` tells apart went first, as the player would choose;
    /// if not, it is what is left.
    #[cold]
    #[inline(never)]
    pub(super) fn spend_made_by(
        &mut self,
        p: PlayerId,
        before: &crate::mana::ManaPool,
        after: &crate::mana::ManaPool,
    ) {
        let recorded = self.spending.is_some();
        let gone = less_pool(before, after);
        let mut spent = [0u8; 5];
        let mut snow_colors = 0;
        for (kind, marks) in self.player_mut(p).made_by.each_mut().enumerate() {
            if recorded {
                let n = marks.min_each(&gone);
                *marks = less_pool(marks, &n);
                spent[kind] = u8::try_from(n.total()).unwrap_or(u8::MAX);
                if kind == MadeBy::SNOW {
                    snow_colors = (0..5).fold(0, |b, c| b | u8::from(n.colored[c] > 0) << c);
                }
            }
            *marks = marks.min_each(after);
        }
        if let Some(s) = &mut self.spending {
            s.treasure = s.treasure.saturating_add(spent[MadeBy::TREASURE]);
            s.snow = s.snow.saturating_add(spent[MadeBy::SNOW]);
            s.cave = s.cave.saturating_add(spent[MadeBy::CAVE]);
            s.creature = s.creature.saturating_add(spent[MadeBy::CREATURE]);
            s.snow_colors |= snow_colors;
        }
    }

    /// The sources of the permanents `wanted` before the others, each part
    /// in its order.
    fn put_first(sources: &mut Sources, wanted: impl Fn(ObjId) -> bool) {
        let (mut first, others): (Sources, Sources) =
            sources.iter().copied().partition(|(id, _)| wanted(*id));
        first.extend_from_slice(&others);
        *sources = first;
    }

    /// The `sources` a recorded payment pays from, ordered and narrowed to
    /// what `want` asks about the mana spent.
    fn wanted_sources(
        &self,
        sources: &Sources,
        pool: &crate::mana::ManaPool,
        req: &ManaRequirement,
        life: i32,
        want: crate::card::SpentUse,
        barred: Barred<'_>,
    ) -> Sources {
        let mut sources = self
            .spare_sources(sources, barred)
            .unwrap_or_else(|| sources.clone());
        if want.cave {
            // Caves first, so generic mana is paid with them.
            Self::put_first(&mut sources, |id| self.is_cave(id));
        }
        if want.snow {
            // Snow permanents first, so generic mana is paid with them.
            Self::put_first(&mut sources, |id| self.is_snow(id));
        }
        if want.creature && resolve_payment(&sources, pool, req, life).is_some() {
            // Creatures' mana where it can pay: each other permanent's
            // left out while the cost stays payable without it (a Forest
            // is a less flexible source than an Elf that also makes mana
            // of any color, so ordering alone wouldn't do).
            let creature = |id: ObjId| {
                self.objects
                    .get(id)
                    .is_some_and(|o| o.zone == Zone::Battlefield)
                    && self.characteristics(id).is_some_and(|c| c.is_creature())
            };
            let others: SmallVec<[ObjId; 8]> = sources
                .iter()
                .map(|(id, _)| *id)
                .filter(|id| {
                    pool_unit_index(*id).is_none() && act_unit(*id).is_none() && !creature(*id)
                })
                .collect();
            for id in others.into_iter().rev() {
                let fewer = without(&sources, &[id]);
                if resolve_payment(&fewer, pool, req, life).is_some() {
                    sources = fewer;
                }
            }
        }
        if want.treasure > 0 {
            // Treasures first, so generic mana is paid with them.
            let mut first: Sources = sources
                .iter()
                .copied()
                .filter(|(id, _)| self.is_treasure(*id))
                .collect();
            if want.treasure == 1 {
                first.truncate(1);
            }
            sources.retain(|e| !first.contains(e));
            first.extend_from_slice(&sources);
            sources = first;
        }
        sources
    }

    /// Pay for `spell` and record what was spent (CR 601.2h). The payment
    /// is the canonical one, except that it spends what the text asking
    /// about the mana spent wants (`want`) where it can: mana
    /// of the colors a condition names (generic mana paid with them), as
    /// many colors as it can for converge, Treasures first for "mana from
    /// a Treasure". Every rider of this kind is a bonus, so the player
    /// would choose that payment.
    #[inline(never)]
    pub(super) fn pay_recorded(
        &mut self,
        spell: ObjId,
        p: PlayerId,
        req: &ManaRequirement,
        sources: &Sources,
        want: crate::card::SpentUse,
        barred: Barred<'_>,
    ) {
        let outer = self.spending.replace(crate::state::SpentMana::default());
        if self.mana_from_watchers > 0 && barred.source.is_none() {
            self.cast_sources.clear();
        }
        self.begin_payment();
        // CR 601.2g-h: the player chooses; what they leave is paid as ever.
        let by_hand;
        let (req, sources, by_hand_life) = if self.pays_by_hand(p) {
            let mut left = self
                .spare_sources(sources, barred)
                .unwrap_or_else(|| sources.clone());
            let (rest, life) = self.pay_steps(p, req, &mut left, barred);
            by_hand = (rest, left);
            (&by_hand.0, &by_hand.1, life)
        } else {
            (req, sources, 0)
        };
        // The life settled on is paid last: the mana leaves it.
        let barred = barred.and_life(by_hand_life);
        let ps = self.player(p);
        let (pool, life) = (ps.mana_pool, Self::life_besides(ps.life, barred));
        let sources = self.wanted_sources(sources, &pool, req, life, want, barred);
        // Turn generic mana into the wanted colors, one at a time, while
        // the cost stays payable.
        let mut r = *req;
        // A colored reduction waiting for a choice of halves is settled
        // first, not to take off the mana added here.
        if r.symbols_less() > 0
            && let Some((_, settled, 0)) = resolve_payment(&sources, &pool, &r, life)
        {
            r = settled;
        }
        let fits = |r: &ManaRequirement| resolve_payment(&sources, &pool, r, life).is_some();
        if r.symbols_less() == 0 && fits(&r) {
            let wants: SmallVec<[(usize, u32); 5]> = if want.converge {
                (0..5).map(|i| (i, 1)).collect()
            } else {
                (0..5)
                    .filter(|i| want.colors[*i] > 0)
                    .map(|i| (i, u32::from(want.colors[i])))
                    .collect()
            };
            for (ci, n) in wants {
                while r.colored[ci] < n && r.generic > 0 {
                    let mut next = r;
                    next.generic -= 1;
                    next.colored[ci] += 1;
                    if !fits(&next) {
                        break;
                    }
                    r = next;
                }
            }
        }
        self.pay_rest(p, &r, &sources, barred);
        self.pay_symbols_life(p, by_hand_life);
        if self.mana_from_watchers > 0 && barred.source.is_none() {
            for e in &mut self.cast_sources {
                if slotmap::Key::is_null(&e.0) {
                    e.0 = spell;
                }
            }
        }
        let spent = std::mem::replace(&mut self.spending, outer).unwrap_or_default();
        self.spent_mana.push((spell, spent));
    }

    /// What an activated ability's own effects ask about the mana spent to
    /// activate it (`StaticCondition::ActivationSpent`): `None` for almost
    /// every ability, whose activations record nothing.
    pub(super) fn activation_spent_use(
        &self,
        ab: &crate::card::ActivatedAbility,
    ) -> Option<crate::card::SpentUse> {
        let mut out = None;
        for e in &ab.effects {
            let (Effect::IfCondition(i, _)
            | Effect::Instead {
                cond: crate::card::EffectCond::Static(i),
                ..
            }) = e
            else {
                continue;
            };
            if let crate::card::StaticCondition::ActivationSpent { kind, n, .. } =
                self.pool.condition(*i)
            {
                let w = out.get_or_insert_with(crate::card::SpentUse::default);
                w.record = true;
                match kind {
                    crate::card::SpentKind::Treasure => w.treasure = w.treasure.max(1),
                    crate::card::SpentKind::Colors => w.converge = true,
                    crate::card::SpentKind::Snow => w.snow = true,
                    crate::card::SpentKind::Color(c) => {
                        w.colors[*c as usize] = w.colors[*c as usize].max(*n);
                    }
                    _ => {}
                }
            }
        }
        out
    }

    /// `n` mana permanent `id` made while a spell whose payment is
    /// recorded is paid for: "mana from a Cave", and "using mana produced
    /// by this" (`cast_sources`).
    #[inline(never)]
    pub(super) fn note_spent_source(&mut self, id: ObjId, n: usize) {
        if self.mana_from_watchers > 0 && !self.cast_sources.iter().any(|e| e.1 == id) {
            self.cast_sources.push((ObjId::default(), id));
        }
        if self.is_cave(id)
            && let Some(s) = &mut self.spending
        {
            s.cave = s.cave.saturating_add(u8::try_from(n).unwrap_or(u8::MAX));
        }
        // CR 107.4h: mana a snow permanent made.
        if self.is_snow(id)
            && let Some(s) = &mut self.spending
        {
            s.snow = s.snow.saturating_add(u8::try_from(n).unwrap_or(u8::MAX));
        }
        // "mana from creatures" (Inga and Esika).
        if self.characteristics(id).is_some_and(|c| c.is_creature())
            && let Some(s) = &mut self.spending
        {
            s.creature = s
                .creature
                .saturating_add(u8::try_from(n).unwrap_or(u8::MAX));
        }
    }

    /// CR 607.2a: the cards delve exiled for `spell` are exiled with it
    /// (and with the permanent it becomes, `move_object`).
    #[cold]
    #[inline(never)]
    pub(super) fn link_delved(&mut self, spell: ObjId) {
        for card in std::mem::take(&mut self.delve_exiled) {
            if self
                .objects
                .get(card)
                .is_some_and(|o| o.zone == Zone::Exile)
            {
                self.linked_exiles.push(crate::state::LinkedExile {
                    source: spell,
                    card,
                    until: false,
                    to_hand: false,
                    to_graveyard: false,
                    chosen: false,
                    turn: self.turn_number,
                    on_return: None,
                    host: None,
                    shelved: None,
                    lent: false,
                });
            }
        }
    }

    /// The mana of the permanents that must be tapped for it first so that
    /// `ab`, an ability of `source`, can return or untap tapped ones:
    /// `chosen` if it is untapped (`returns_tapped_for_mana`), and as many
    /// more as "untap two tapped creatures you control" lacks (CR 602.2b,
    /// 601.2g-h).
    #[cold]
    #[inline(never)]
    pub(super) fn tap_ahead_for_cost(
        &mut self,
        p: PlayerId,
        source: ObjId,
        ab: &ActivatedAbility,
        chosen: ObjId,
        req: &ManaRequirement,
        sources: &mut Sources,
    ) {
        self.tap_returned_for_mana(p, chosen, req, sources);
        let Some(SacCost::Filter(f)) = &ab.cost.sacrifice else {
            return;
        };
        let count = |s: &Self| {
            let mut c = s.sacrifice_candidates(p, f, source, None);
            c.retain(|c| *c != source || !ab.cost.untap);
            if ab.cost.chosen == crate::card::ChosenCost::Untap {
                s.retain_untappable(&mut c);
            }
            c.len()
        };
        let need = ab.cost.chosen_count();
        if need < 2 || count(self) >= need {
            return;
        }
        let mut more = self.returns_tapped_for_mana(p, f, source);
        self.retain_untappable(&mut more);
        for c in more {
            if count(self) >= need {
                break;
            }
            self.tap_returned_for_mana(p, c, req, sources);
        }
    }

    /// The creature `c` a web-slinging cost will return, if it is still
    /// untapped: tapped for mana first (CR 601.2g), of a kind that leaves
    /// `req` payable from the rest of `sources`, which lose it.
    #[cold]
    #[inline(never)]
    pub(super) fn tap_returned_for_mana(
        &mut self,
        p: PlayerId,
        c: ObjId,
        req: &ManaRequirement,
        sources: &mut Sources,
    ) {
        if !self
            .objects
            .get(c)
            .is_some_and(|o| o.zone == Zone::Battlefield && !o.tapped)
        {
            return;
        }
        let mut kinds: SmallVec<[Mana; 6]> = SmallVec::new();
        for (_, m) in self.mana_sources(p).iter().filter(|(id, _)| *id == c) {
            if *m == Mana::Any {
                kinds.extend(Color::ALL.map(Mana::Colored));
            } else {
                kinds.push(*m);
            }
        }
        // A color the cost asks for first.
        kinds.sort_by_key(|m| !matches!(m, Mana::Colored(k) if req.colored[*k as usize] > 0));
        let rest = without(sources, &[c]);
        let ps = self.player(p);
        let fits = kinds.iter().copied().find(|m| {
            let mut pool = ps.mana_pool;
            pool.add(*m);
            self.payable(p, &rest, &pool, req, ps.life, None)
        });
        if let Some(m) = fits {
            self.tap_for_plan(p, &smallvec::smallvec![(c, m)]);
            *sources = rest;
        } else if let Some((_, ability)) =
            self.settled_tappers(p).into_iter().find(|(id, _)| *id == c)
        {
            // "{T}: For each color among permanents you control, add one
            // mana of that color." (Bloom Tender): all of it, to the pool.
            let activate = Choice::Activate {
                source: c,
                ability,
                sacrifice: None,
                discard: None,
            };
            self.activate_mid_payment(p, &activate, Vec::new());
            *sources = rest;
        }
    }

    /// Tap (or, for delve, exile) the sources of a plan, adding their mana.
    #[allow(clippy::inline_always)] // measured: out of line costs 0.7% instructions/game
    #[inline(always)]
    #[allow(clippy::too_many_lines)]
    pub(super) fn tap_for_plan(&mut self, p: PlayerId, plan: &Sources) {
        let acted;
        let plan = if self.restricted_mana_sources > 0
            && plan.iter().any(|(id, _)| act_unit(*id).is_some())
        {
            acted = self.activate_units(p, plan);
            &acted
        } else {
            plan
        };
        let rest;
        let plan = if self.restricted_pool.is_empty() {
            plan
        } else {
            rest = self.take_pool_units(p, plan);
            &rest
        };
        let (boosted, for_mana) = if self.mana_trigger_sources > 0 {
            self.tapped_for_mana(p, plan)
        } else {
            (SmallVec::new(), SmallVec::new())
        };
        if self.restricted_mana_sources > 0 {
            self.note_uncounterable(plan);
        }
        // The triggered mana abilities below see the permanents that
        // sacrifice themselves for the mana (Kinnan with a Treasure; CR
        // 605.1b, 605.4a): given up once those have resolved.
        let late = self.mana_trigger_sources > 0;
        let mut given_up: SmallVec<[ObjId; 2]> = SmallVec::new();
        // What convoke and improvise tap: sources that don't make that mana
        // by an ability (CR 702.51a, 702.126a).
        let makes = self.helped.is_some().then(|| self.mana_sources(p));
        for &(id, mana) in plan {
            // Delve's cards are exiled; everything else is tapped.
            if self
                .objects
                .get(id)
                .is_some_and(|o| o.zone == Zone::Graveyard)
            {
                let new = self.move_object(id, Zone::Exile, true);
                self.delve_exiled.push(new);
                self.player_mut(p).mana_pool.add(mana);
                if let Some(h) = &mut self.helped {
                    h.add(mana);
                }
                continue;
            }
            // A creature that could tap for the same mana by an ability
            // convokes a spell that reads what did (CR 702.51a: the player's
            // choice, and better for each such card).
            let convokes = self
                .convoking
                .as_ref()
                .is_some_and(|c| c.by.contains(&(id, mana)));
            if let Some(makes) = &makes
                && (convokes && !late && !self.sacrifices_for_mana(id)
                    || !makes
                        .iter()
                        .any(|(s, m)| *s == id && (*m == mana || *m == Mana::Any)))
            {
                if convokes && let Some(c) = &mut self.convoking {
                    c.tapped.push(id);
                }
                self.tap(id);
                self.player_mut(p).mana_pool.add(mana);
                if let Some(h) = &mut self.helped {
                    h.add(mana);
                }
                continue;
            }
            self.tap(id);
            self.note_artifact_ability(p, id);
            self.player_mut(p).mana_pool.add(mana);
            if self.granted_once_sources > 0 {
                self.note_once_mana(id, mana);
            }
            if self.spending.is_some() {
                self.note_spent_source(id, 1);
                if self.is_treasure(id) {
                    self.mark_treasure_mana(p, &[(mana, 1)]);
                }
                if let Mana::Colored(c) = mana
                    && self.is_snow(id)
                    && let Some(s) = &mut self.spending
                {
                    s.snow_colors |= 1 << (c as u8);
                }
            }
            if self.sacrifices_for_mana(id) {
                if late {
                    given_up.push(id);
                } else {
                    self.sacrifice(id);
                }
            }
        }
        let mut fired: SmallVec<[ObjId; 2]> = SmallVec::new();
        for id in boosted {
            let mut made = crate::mana::ManaPool::default();
            for &(src, mana) in plan {
                if src == id {
                    made.add(mana);
                }
            }
            self.tapped_produced = made;
            let base = self.restricted_pool.len();
            let held = plan
                .iter()
                .find(|(src, _)| *src == id)
                .and_then(|&(_, mana)| self.restriction_on(id, mana));
            self.fire_mana_triggers(id, base, held.as_deref());
            let n = self.tapped_total(id);
            self.emit(Event::ManaAbilityResolved { source: id, n });
            fired.push(id);
        }
        for obj in for_mana {
            if !fired.contains(&obj) {
                let n = plan.iter().filter(|(src, _)| *src == obj).count();
                self.emit(Event::ManaAbilityResolved {
                    source: obj,
                    n: u32::try_from(n).unwrap_or(u32::MAX),
                });
            }
            self.emit(Event::TappedForMana { obj });
            self.emit(Event::PaidByManaAbility {
                player: p,
                source: obj,
            });
        }
        for id in given_up {
            self.sacrifice(id);
        }
    }

    /// Activate the restricted mana abilities whose mana `plan` spends
    /// (`act_unit_id`): each permanent is tapped and its ability resolved,
    /// the mana going into the restricted pool. The plan with those units
    /// named as pool units (`take_pool_units`); mana the plan doesn't
    /// spend stays in the pool.
    #[cold]
    #[inline(never)]
    fn activate_units(&mut self, p: PlayerId, plan: &Sources) -> Sources {
        let pool = std::sync::Arc::clone(&self.pool);
        let mut out = Sources::new();
        let mut done: SmallVec<[(ObjId, usize); 2]> = SmallVec::new();
        for &(id, mana) in plan {
            let Some((perm, j)) = act_unit(id) else {
                out.push((id, mana));
                continue;
            };
            let base = if let Some((_, b)) = done.iter().find(|(d, _)| *d == perm) {
                *b
            } else {
                let base = self.restricted_pool.len();
                done.push((perm, base));
                // The ability `restricted_sources` listed: the first one
                // not used up this turn.
                let once = self.granted_once_sources > 0;
                let found = self.characteristics(perm).and_then(|c| {
                    c.abilities.iter().find_map(|a| match pool.ability(*a) {
                        AbilityDef::Activated(ab)
                            if ab.plain_tap_restricted().is_some()
                                && !(once && self.once_used(perm, *a)) =>
                        {
                            Some((*a, ab))
                        }
                        _ => None,
                    })
                });
                if let Some((a, ab)) = found
                    && self.objects.get(perm).is_some_and(|o| !o.tapped)
                {
                    let before = self.player(p).mana_pool;
                    self.tap(perm);
                    self.note_artifact_ability(p, perm);
                    // "You may activate each of those abilities only once
                    // each turn." (Locus of Enlightenment): this was it.
                    if once && self.once_granted(perm, a) {
                        self.activated_once.push((perm, a));
                    }
                    let mut ctx = EffectCtx {
                        counts: pool.counts_owner(a),
                        lent: self.lent(perm, a),
                        ..EffectCtx::new(perm, p)
                    };
                    for e in &ab.effects {
                        self.apply_effect(&mut ctx, e);
                    }
                    // The mana's own event, whatever is being paid for.
                    self.settle_damage();
                    if self.spending.is_some() {
                        self.note_spent_source(perm, self.restricted_pool.len() - base);
                    }
                    // CR 106.11a, 605.4a: tapped for mana.
                    if self.mana_trigger_sources > 0 {
                        let after = self.player(p).mana_pool;
                        let mut made = crate::mana::ManaPool::default();
                        for c in 0..5 {
                            made.colored[c] = after.colored[c].saturating_sub(before.colored[c]);
                        }
                        made.colorless = after.colorless.saturating_sub(before.colorless);
                        for r in self.restricted_pool.iter().skip(base) {
                            made.add(r.mana);
                        }
                        self.tapped_produced = made;
                        self.fire_mana_triggers(perm, base, None);
                        let n = self.tapped_total(perm);
                        self.emit(Event::ManaAbilityResolved { source: perm, n });
                        self.emit(Event::TappedForMana { obj: perm });
                        self.emit(Event::PaidByManaAbility {
                            player: p,
                            source: perm,
                        });
                    }
                }
                base
            };
            if base + j < self.restricted_pool.len() {
                out.push((pool_unit_id(base + j), mana));
            }
        }
        out
    }

    /// "You may activate each of those abilities only once each turn."
    /// (Locus of Enlightenment): whether `ability` of `id` is one of those
    /// (`once_granted`) and was activated this turn, each instance of it.
    pub(in crate::engine) fn once_used(&self, id: ObjId, ability: crate::card::AbilityId) -> bool {
        self.uses_spent(&self.activated_once, id, ability, 1) && self.once_granted(id, ability)
    }

    /// "You may activate each of those abilities only once each turn."
    /// (Locus of Enlightenment, `CardDef::granted_once`): `id`, tapped as a
    /// plain mana source for `mana`, used the first of its crafted mana
    /// abilities making that mana not yet activated this turn, unless one
    /// of its own makes it (`mana_sources` lists the unused ones only).
    #[cold]
    #[inline(never)]
    fn note_once_mana(&mut self, id: ObjId, mana: Mana) {
        let Some(o) = self.objects.get(id) else {
            return;
        };
        if !self.flags_of(o).has_granted_once() {
            return;
        }
        let chosen = o.chosen.color();
        let Some(c) = self.characteristics(id) else {
            return;
        };
        let makes = |m: Mana| match m {
            Mana::Chosen => chosen.map(Mana::Colored) == Some(mana),
            m => m == mana,
        };
        let mut used = None;
        for a in &c.abilities {
            let m = match self.pool.ability(*a) {
                AbilityDef::TapForMana(m) => *m,
                AbilityDef::Activated(ab) => match ab.plain_tap_mana() {
                    Some(m) => m,
                    None => continue,
                },
                _ => continue,
            };
            if !makes(m) {
                continue;
            }
            if !self.once_granted(id, *a) {
                return;
            }
            if used.is_none() && !self.uses_spent(&self.activated_once, id, *a, 1) {
                used = Some(*a);
            }
        }
        if let Some(a) = used {
            self.activated_once.push((id, a));
        }
    }

    /// Whether `plan` taps a permanent for mana of a restricted mana
    /// ability whose restriction says "and that spell can't be countered"
    /// (Cavern of Souls): mana its other abilities couldn't make.
    #[cold]
    #[inline(never)]
    fn note_uncounterable(&mut self, plan: &Sources) {
        for &(id, mana) in plan {
            let Some(o) = self.objects.get(id) else {
                continue;
            };
            if o.zone != Zone::Battlefield || !self.flags_of(o).has_restricted_mana() {
                continue;
            }
            let Some(c) = self.characteristics(id) else {
                continue;
            };
            let makes = |m: Mana| match (m, mana) {
                (Mana::Any | Mana::Chosen, Mana::Colored(_)) => true,
                (a, b) => a == b,
            };
            let mut restricted = false;
            let mut unrestricted = false;
            for a in &c.abilities {
                match self.pool.ability(*a) {
                    AbilityDef::RestrictedMana {
                        mana: m,
                        restriction,
                    } if restriction.ways.has(crate::card::SpendWays::UNCOUNTERABLE)
                        && makes(*m) =>
                    {
                        restricted = true;
                    }
                    AbilityDef::TapForMana(m) if makes(*m) => unrestricted = true,
                    _ => {}
                }
            }
            if restricted && !unrestricted {
                self.spent_uncounterable = true;
            }
        }
    }

    /// The sources of `plan` tapped for mana (not tapped for convoke or
    /// improvise, CR 702.51, 702.126) whose tapping triggers mana
    /// abilities (CR 605.1b).
    #[cold]
    #[inline(never)]
    fn tapped_for_mana(
        &self,
        p: PlayerId,
        plan: &Sources,
    ) -> (SmallVec<[ObjId; 2]>, SmallVec<[ObjId; 2]>) {
        let sources = self.mana_sources(p);
        let mut out = SmallVec::new();
        let mut all: SmallVec<[ObjId; 2]> = SmallVec::new();
        for (id, _) in plan {
            let Some(o) = self.objects.get(*id) else {
                continue;
            };
            if o.zone == Zone::Battlefield
                && !all.contains(id)
                && !o.tapped
                && (sources.iter().any(|(s, _)| s == id) || self.flags_of(o).has_restricted_mana())
            {
                all.push(*id);
                if self.mana_boosted(*id) {
                    out.push(*id);
                }
            }
        }
        (out, all)
    }

    /// The effects of mana ability `a` of `id` besides its mana, applied
    /// after the mana as payment activates it ("If there are no depletion
    /// counters on this land, sacrifice it.").
    #[cold]
    #[inline(never)]
    fn mana_ability_rest(
        &mut self,
        p: PlayerId,
        id: ObjId,
        a: crate::card::AbilityId,
        made: &[(Mana, u32)],
    ) {
        let pool = std::sync::Arc::clone(&self.pool);
        let AbilityDef::Activated(ab) = pool.ability(a) else {
            return;
        };
        let mut ctx = EffectCtx {
            // "This creature becomes that color": the mana's.
            chosen: match made {
                [(Mana::Colored(c), 1)] => Chosen::Color(*c),
                _ => Chosen::None,
            },
            counts: pool.counts_owner(a),
            lent: self.lent(id, a),
            ..EffectCtx::new(id, p)
        };
        for e in ab.effects.iter().filter(|e| !e.adds_mana()) {
            self.apply_effect(&mut ctx, e);
        }
        // The mana's own event, whatever is being paid for.
        self.settle_damage();
    }

    /// Pay the "exile cards from your graveyard" cost of mana ability `a`
    /// of `id` as payment activates it: the payer chooses each (CR
    /// 601.2h); unanswered, the oldest that match, sparing what the spell
    /// or ability being paid for targets (as `pay_other_costs`).
    #[cold]
    fn exile_for_cost(&mut self, p: PlayerId, id: ObjId, a: crate::card::AbilityId) {
        let pool = std::sync::Arc::clone(&self.pool);
        let AbilityDef::Activated(ab) = pool.ability(a) else {
            return;
        };
        let Some(g) = &ab.cost.exile_cards else {
            return;
        };
        let mut cands = self.exile_candidates(p, g, id);
        if g.top {
            cands.reverse();
        }
        if let Some(top) = self.stack.last().and_then(|t| self.objects.get(*t)) {
            cands.sort_by_key(|c| top.targets.contains(&Target::Object(*c)));
        }
        for c in self.choose_cost_picks(p, cands.into_vec(), g.n as usize, None, false) {
            self.move_object(c, Zone::Exile, true);
        }
    }

    /// Sacrifice what the first of `acts`, a mana ability payment activates,
    /// gives up: the payer chooses each of `cands` (CR 601.2h) that nothing
    /// in `acts` has another use for; unanswered, the planner's, sparing
    /// what the spell or ability being paid for targets.
    #[cold]
    fn give_up_for_mana(
        &mut self,
        p: PlayerId,
        cands: &[ObjId],
        acts: &[crate::engine::ability_mana::Activation],
    ) {
        let Some((this, later)) = acts.split_first() else {
            return;
        };
        let used = |id: ObjId| {
            this.id == id && (this.tap || this.sac)
                || later.iter().any(|a| a.id == id || a.also.contains(&id))
        };
        let mut from: Vec<ObjId> = this.also.to_vec();
        from.extend(
            cands
                .iter()
                .copied()
                .filter(|c| !this.also.contains(c) && !used(*c)),
        );
        from.retain(|c| {
            self.objects
                .get(*c)
                .is_some_and(|o| o.zone == Zone::Battlefield)
        });
        if let Some(top) = self.stack.last().and_then(|t| self.objects.get(*t)) {
            from.sort_by_key(|c| top.targets.contains(&Target::Object(*c)));
        }
        for c in self.choose_cost_picks(p, from, this.also.len(), None, true) {
            self.sacrifice(c);
        }
    }

    /// Of the mana `act` added, restricted or with a rider (CR 106.6), what
    /// the payment leaves goes into the restricted pool; what it spends
    /// brings its rider along (`fire_mana_riders`).
    #[cold]
    fn set_spare_apart(&mut self, p: PlayerId, act: &crate::engine::ability_mana::Activation) {
        let pool = std::sync::Arc::clone(&self.pool);
        let AbilityDef::Activated(ab) = pool.ability(act.ability) else {
            return;
        };
        let (restriction, rider) = match ab.effects.as_slice() {
            [crate::card::Effect::SpendOnly { restriction, .. }] => {
                (Box::new(self.filled_restriction(restriction, act.id)), None)
            }
            [
                crate::card::Effect::SpendRider {
                    spells,
                    ability,
                    at_once,
                    ..
                },
            ] => {
                let (any, rider) = self.rider_mana(act.id, spells, *ability, *at_once);
                (any, Some(rider))
            }
            _ => return,
        };
        for &(mana, n) in &act.spare {
            let mut one = crate::mana::ManaPool::default();
            one.add_n(mana, n);
            let ps = self.player_mut(p);
            ps.mana_pool = less_pool(&ps.mana_pool, &one);
            for _ in 0..n {
                self.restricted_pool.push(crate::state::RestrictedMana {
                    player: p,
                    mana,
                    restriction: restriction.clone(),
                    rider: rider.clone(),
                    turn: false,
                });
            }
        }
        if let Some(r) = rider {
            let own = act.mana.iter().take(act.own).map(|(_, n)| n).sum::<u32>();
            let spare = act.spare.iter().map(|(_, n)| n).sum::<u32>();
            for _ in spare..own {
                self.spent_riders.push((p, (*r).clone()));
            }
        }
    }

    /// Whether a mana ability of a permanent of its controller's could
    /// sacrifice `id` ("{T}, Sacrifice a creature: Add {B}{B}.").
    fn altar_takes(&self, id: ObjId) -> bool {
        if !self.altars || self.activated_sources == 0 {
            return false;
        }
        let p = self.objects[id].controller;
        self.permanents_of(p).any(|altar| {
            self.flags_of(&self.objects[altar]).has_mana_ability()
                && self.characteristics(altar).is_some_and(|c| {
                    c.abilities.iter().any(|a| {
                        matches!(self.pool.ability(*a), AbilityDef::Activated(ab)
                        if ab.cost.sacrifices_chosen()
                            && ab.is_mana_ability()
                            && matches!(&ab.cost.sacrifice, Some(SacCost::Filter(f))
                                if self.sacrifice_candidates(p, f, altar, None).contains(&id)))
                    })
                })
        })
    }

    /// CR 601.2g–h with mana abilities activated along the way: tap the
    /// plain sources, activate each ability (its mana cost from the pool,
    /// then {T}, life, the mana it adds, and last its sacrifice), then pay.
    /// The plan named every color, so nothing is asked (CR 106.1b, 605.3b).
    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_lines)] // one pass over the plan, in order
    fn pay_with_abilities(&mut self, p: PlayerId, plan: &crate::engine::ability_mana::AbilityPlan) {
        self.tap_for_plan(p, &plan.taps);
        for (i, act) in plan.acts.iter().enumerate() {
            let pool = &mut self.player_mut(p).mana_pool;
            for (have, spent) in pool.colored.iter_mut().zip(act.spend.colored) {
                *have = have.saturating_sub(spent);
            }
            pool.colorless = pool.colorless.saturating_sub(act.spend.colorless);
            let ps = self.player_mut(p);
            if !ps.made_by.is_empty() {
                ps.made_by.clip(&ps.mana_pool);
            }
            ps.kept_within_pool();
            if act.tap {
                self.tap(act.id);
            }
            if let Some(cands) = &act.gives_up {
                self.give_up_for_mana(p, cands, &plan.acts[i..]);
            } else {
                for &also in &act.also {
                    self.tap(also);
                    self.note_tapped_for_cost(also);
                }
            }
            if act.life > 0 {
                self.pay_life(p, i32::try_from(act.life).unwrap_or(i32::MAX));
            }
            if act.exile {
                self.exile_for_cost(p, act.id, act.ability);
            }
            // "Exile this card from your hand" (Simian Spirit Guide).
            if self
                .objects
                .get(act.id)
                .is_some_and(|o| o.zone == Zone::Hand)
                && matches!(self.pool.ability(act.ability), AbilityDef::Activated(ab) if ab.cost.exile_hand)
            {
                self.move_object(act.id, Zone::Exile, false);
            }
            if let Some((k, n)) = act.remove {
                self.remove_counters(act.id, k, n);
            }
            if let Some((k, n)) = act.put {
                self.put_counters_as_cost(p, act.id, k, n);
            }
            let made = !act.mana.is_empty();
            // Delighted Halfling's or Cavern of Souls's mana.
            if act.ability == crate::engine::ability_mana::RESTRICTED_TAP
                && let Some((m, _)) = act.mana.first()
            {
                self.note_uncounterable(&smallvec::smallvec![(act.id, *m)]);
            }
            let before = self.player(p).mana_pool;
            let restricted = self.restricted_pool.len();
            for &(m, n) in &act.mana {
                self.player_mut(p).mana_pool.add_n(m, n);
            }
            if act.apart {
                self.set_spare_apart(p, act);
            }
            // What the payment leaves of it stays in the pool, still from
            // a Treasure.
            if made && self.is_treasure(act.id) {
                self.mark_treasure_mana(p, &act.mana[..act.own.min(act.mana.len())]);
            }
            if self.spending.is_some() {
                let n = act.mana.iter().fold(0u32, |n, m| n.saturating_add(m.1));
                self.note_spent_source(act.id, n as usize);
                if self.is_snow(act.id)
                    && let Some(s) = &mut self.spending
                {
                    for (m, _) in &act.mana {
                        if let Mana::Colored(c) = m {
                            s.snow_colors |= 1 << (*c as u8);
                        }
                    }
                }
            }
            // CR 605.1b, 605.4a: triggered mana abilities the planner
            // didn't foresee ("one mana of any type that land produced"
            // of Rakdos Carnarium's {B}{R}, under Mana Flare) resolve
            // right after it, as when it is activated by hand.
            if act.tap
                && made
                && !act.boosted
                && self.mana_trigger_sources > 0
                && self.mana_boosted(act.id)
            {
                let after = self.player(p).mana_pool;
                let mut produced = crate::mana::ManaPool::default();
                for c in 0..5 {
                    produced.colored[c] = after.colored[c].saturating_sub(before.colored[c]);
                }
                produced.colorless = after.colorless.saturating_sub(before.colorless);
                self.tapped_produced = produced;
                self.fire_mana_triggers(act.id, restricted, None);
                let n = self.tapped_total(act.id);
                self.emit(Event::ManaAbilityResolved { source: act.id, n });
            } else if self.mana_trigger_sources > 0 {
                let own = act.mana.iter().take(act.own);
                let n = own.fold(0u32, |n, m| n.saturating_add(m.1));
                self.emit_planned_mana(p, act.id, n, act.tap && act.boosted);
            }
            self.note_artifact_ability(p, act.id);
            // CR 106.11a: "Whenever you tap this creature for mana".
            if act.tap && made && self.mana_trigger_sources > 0 {
                self.emit(Event::TappedForMana { obj: act.id });
            }
            if self.mana_trigger_sources > 0 {
                self.emit(Event::PaidByManaAbility {
                    player: p,
                    source: act.id,
                });
            }
            if act.rest {
                self.mana_ability_rest(p, act.id, act.ability, &act.mana);
            }
            if act.per_turn {
                self.note_borrowed_use(act.id, act.ability, false);
                self.activated_once.push((act.id, act.ability));
            }
            if act.once_ever {
                self.note_borrowed_use(act.id, act.ability, true);
                self.activated_ever.push((act.id, act.ability));
            }
            if act.sac {
                self.sacrifice(act.id);
            }
        }
        self.finish_payment(p, &plan.req, plan.life);
    }

    /// Pay a plain `req` from the pool, which covers it, and `life` for
    /// Phyrexian symbols.
    #[allow(clippy::inline_always)] // measured: out of line costs 0.7% instructions/game
    #[inline(always)]
    fn finish_payment(&mut self, p: PlayerId, req: &ManaRequirement, life: u32) {
        let req = *req;
        let pool = self.player(p).mana_pool;
        let left = pool
            .payment_plan(&req)
            .expect("pool covers the cost after activating mana abilities");
        if let Some(s) = &mut self.spending {
            s.add_paid(&pool, &left);
            if let Some(h) = &self.helped {
                s.take_out(h);
            }
        }
        let ps = self.player_mut(p);
        ps.mana_pool = left;
        ps.kept_within_pool();
        if !self.player(p).made_by.is_empty() {
            self.spend_made_by(p, &pool, &left);
        }
        // CR 107.4f: Phyrexian symbols the mana could not cover cost 2 life.
        if life > 0 {
            self.pay_life(p, i32::try_from(life).unwrap_or(i32::MAX));
        }
        self.bump();
    }

    /// CR 601.2b, 119.4: how many of `spell`'s Phyrexian mana symbols its
    /// caster could pay with 2 life each, the rest of the cost then
    /// payable, fewest first.
    pub(in crate::engine) fn phyrexian_options(
        &self,
        spell: ObjId,
        sacrifice: Option<ObjId>,
    ) -> Vec<u32> {
        let p = self.objects[spell].controller;
        let (req, sources, activated) = match self.objects[spell].ability {
            // An activated ability's cost (CR 602.2b), as it will be paid.
            Some(sa) if self.objects[spell].kind == ObjKind::Ability => {
                let AbilityDef::Activated(ab) = self.pool.ability(sa.ability) else {
                    return Vec::new();
                };
                let targets = &self.objects[spell].targets;
                let mut req = self.activation_mana_x(sa.source, ab, self.x_of(spell), p, targets);
                if self.target_reduces(ab) {
                    self.reduce_for_targets(p, sa.source, ab, targets, &mut req);
                }
                (
                    req,
                    self.ability_sources(p, sa.source, ab),
                    Some((sa.source, ab)),
                )
            }
            _ => (
                self.cast_requirements(spell, sacrifice),
                self.spell_sources(spell),
                None,
            ),
        };
        (0..=req.phyrexian_count())
            .filter(|k| {
                let r = ManaRequirement {
                    life_symbols: Some(u8::try_from(*k).unwrap_or(u8::MAX)),
                    ..req
                };
                // With what the rest of the cost takes: life (CR 119.4), a
                // Treasure to be sacrificed for it.
                let (x, chosen) = (self.x_of(spell), (sacrifice, None));
                match activated {
                    Some((s, ab)) => self.ability_rest_payable(p, s, ab, x, chosen, &sources, &r),
                    None => self.spell_rest_payable(spell, x, chosen, &sources, &r),
                }
            })
            .collect()
    }

    /// CR 601.2b: the number of Phyrexian symbols `spell`'s cost `req`
    /// pays with life: announced (`phyrexian_life`), the only number that
    /// can be paid, or `None` while the caster has a choice to make
    /// (`Flow::ChoosingPhyrexian`).
    #[cold]
    #[inline(never)]
    pub(super) fn phyrexian_announced(
        &mut self,
        spell: ObjId,
        sacrifice: Option<ObjId>,
    ) -> Option<u8> {
        if let Some((_, k)) = self.phyrexian_life.iter().find(|(s, _)| *s == spell) {
            return Some(*k);
        }
        let options = self.phyrexian_options(spell, sacrifice);
        match options.as_slice() {
            [] => Some(u8::MAX),
            [k] => {
                let k = u8::try_from(*k).unwrap_or(u8::MAX);
                self.phyrexian_life.push((spell, k));
                Some(k)
            }
            _ => None,
        }
    }

    /// The cards `p` exiles from their graveyard to delve `spell`, whose
    /// cost is `req` (CR 702.66a): chosen one at a time, with "done" once
    /// mana alone can pay the rest. They are exiled now; the number of
    /// them, each paying for {1}. Unanswered, the first option stands:
    /// done as soon as the mana will do, else the oldest card.
    #[cold]
    #[inline(never)]
    pub(super) fn choose_delve(
        &mut self,
        spell: ObjId,
        p: PlayerId,
        req: &ManaRequirement,
        barred: Barred<'_>,
    ) -> u32 {
        let mut left = *req;
        let mut n = 0;
        while left.generic > 0 {
            // Not those the rest of the cost exiles (escape's other cards).
            let o = &self.objects[spell];
            let def = self.pool.get(o.def);
            let parts = self.grave_parts(p, spell, def, o.alt, self.x_of(spell));
            let mut cands: Vec<ObjId> = self.graveyard_no_tokens(p);
            if !parts.is_empty() {
                cands = Self::grave_spared(&parts, &cands);
            }
            if cands.is_empty() {
                break;
            }
            // What the spell targets last, as for other exile costs.
            let targets = self.objects[spell].targets.clone();
            cands.sort_by_key(|c| targets.contains(&Target::Object(*c)));
            let sources: Sources = self
                .spell_sources(spell)
                .into_iter()
                .filter(|(s, _)| {
                    self.objects
                        .get(*s)
                        .is_none_or(|o| o.zone != Zone::Graveyard)
                })
                .collect();
            let enough = self.cast_pays(spell, &left, &sources, barred);
            let mut options: Vec<Choice> = Vec::new();
            if enough {
                options.push(Choice::Done);
            }
            options.extend(cands.iter().map(|c| cost_pick_choice(*c, false)));
            let k = if options.len() == 1 {
                0
            } else {
                self.choose_mid(p, DecisionKind::ChooseCard, options)
            };
            if enough && k == 0 {
                break;
            }
            let id = cands[k - usize::from(enough)];
            let new = self.move_object(id, Zone::Exile, true);
            self.delve_exiled.push(new);
            left.generic -= 1;
            n += 1;
        }
        n
    }
}
