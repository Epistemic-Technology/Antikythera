//! Mana abilities that payment activates for the player (CR 601.2g,
//! 605.3a) when the plain sources (`mana_sources`: `{T}: Add one mana`
//! and sacrifice-for-mana abilities) can't cover a cost: abilities that
//! need no tap ("Sacrifice this creature: Add {C}", usable even by a
//! summoning-sick creature, CR 302.6 being about {T} only), that cost mana
//! (filters, "{2}, {T}, Sacrifice this artifact: Add two mana"), that are
//! granted by another permanent ("Enchanted land has '{T}: Add two mana of
//! any one color'"), or that make several mana or ask for a color.
//!
//! The planner is the slow path behind the canonical one: it runs only
//! when the plain plan fails and some permanent has an activated ability
//! (`activated_sources`; a separate count of mana abilities cost more in
//! the hot path than it saved) or abilities may be granted, and it looks
//! only at permanents flagged `DefFlags::has_mana_ability`. It tries
//! activations cheapest first and, for each, matches the cost's symbols
//! to mana (a bipartite matching, so multi-color sources are assigned
//! exactly): the abilities' own mana costs from the pool and plain
//! sources, the cost being paid from those and the abilities' mana. If
//! nothing does, it tries again with an ability's mana also paying for the
//! abilities activated after it (one filter land for another).

use smallvec::SmallVec;

use crate::card::{
    AbilityDef, AbilityId, ActivatedAbility, CountExpr, CounterKind, Effect, EffectCond, Num,
    SacCost, Who,
};
use crate::event::Event;
use crate::ids::{ObjId, PlayerId};
use crate::mana::{Color, ManaPool, ManaRequirement};
use crate::mana::{ColorSet, Mana};
use crate::state::{Chosen, GameState, Zone};

use super::casting::{Barred, EffectCtx, Sources, leaves_as_cost};

/// The kinds of mana a unit may be, as bits: one per color in `Color`
/// order, then colorless.
type Kinds = u8;
const COLORLESS: Kinds = 1 << 5;
/// An amount of mana the ability's cost sets, any number (`could_amount`).
const VARIES: u32 = u32::MAX;
/// So many mana of the same kinds.
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub(super) struct Run {
    kinds: Kinds,
    n: u32,
    /// Made by a snow source (CR 107.4h). Told apart only while a cost with
    /// `{S}` is planned (`ability_plan`).
    snow: bool,
}
/// The mana one activation adds, in runs: an ability may add any amount
/// ("add {G} for each Elf you control", three times as much under Virtue
/// of Strength), so its mana is counted, not listed.
type Outs = SmallVec<[Run; 4]>;
const ANY_COLOR: Kinds = 0b1_1111;
/// Pays generic mana and no symbol: a card exiled for delve, a permanent
/// tapped for improvise (`GameState::helper_sources`).
const GENERIC_ONLY: Kinds = 1 << 6;

/// Most activations of one ability the planner considers.
const MAX_TIMES: u8 = 3;
/// Most combinations of activations tried for one cost. Where the counts
/// have to be cut to stay within it, every activation at once is tried
/// after them (`every_activation`).
const MAX_COMBOS: usize = 256;
/// Most kinds of activation combined, and most activations of one kind:
/// few enough that the number of combinations can be computed.
const MAX_KINDS: usize = 8;
const MAX_OF_KIND: u8 = 15;
/// With more symbols than this to pay, the matching first looks for an
/// unassigned unit before moving assigned ones (`augment`).
const MANY_SYMS: usize = 32;

/// The ability of a planned tap of a plain source whose mana triggered
/// mana abilities add to (`AbilityDef::ManaTrigger`): no ability of the
/// pool.
const BOOSTED_TAP: AbilityId = AbilityId(u32::MAX);
/// The same of a source of restricted mana (CR 106.6) that the cost being
/// paid may be paid with: its own mana pays that cost and no other
/// ability's.
pub(super) const RESTRICTED_TAP: AbilityId = AbilityId(u32::MAX - 1);

/// A triggered mana ability that triggers as a permanent is tapped for
/// mana (`GameState::mana_boosts`).
#[derive(Copy, Clone, Debug)]
pub(super) struct ManaBoost {
    pub source: ObjId,
    pub ability: AbilityId,
    /// The kinds of mana the permanent must have made for it to trigger
    /// ("Whenever you tap a land for {C}"); 0 if it names the chosen color
    /// and none is chosen.
    pub made: Option<Kinds>,
}

/// The kinds `m` names, "the chosen color" being `chosen`'s.
fn chosen_kind(m: Mana, chosen: Chosen) -> Kinds {
    match m {
        Mana::Chosen => chosen.color().map_or(0, |c| 1 << (c as u8)),
        m => kinds_of(m),
    }
}

fn kinds_of(m: Mana) -> Kinds {
    match m {
        Mana::Colored(c) => 1 << (c as u8),
        Mana::Colorless => COLORLESS,
        Mana::Any => ANY_COLOR,
        // What pays generic mana only (delve, improvise): no kind of mana.
        Mana::Chosen => GENERIC_ONLY,
    }
}

fn color_kinds(cs: ColorSet) -> Kinds {
    cs.iter().fold(0, |k, c| k | (1 << (c as u8)))
}

/// One mana of the lowest kind in `k` (a color before colorless).
fn some_mana(k: Kinds) -> Mana {
    match Color::ALL.into_iter().find(|c| k & (1 << (*c as u8)) != 0) {
        Some(c) => Mana::Colored(c),
        None => Mana::Colorless,
    }
}

/// Add `n` mana of `kinds` to `out`.
fn add_run(out: &mut Outs, kinds: Kinds, n: u32) {
    add_run_from(out, kinds, n, false);
}

/// `add_run`, of a snow source's mana with `snow`.
fn add_run_from(out: &mut Outs, kinds: Kinds, n: u32, snow: bool) {
    match out.last_mut() {
        _ if n == 0 => {}
        Some(r) if r.kinds == kinds && r.snow == snow => r.n = r.n.saturating_add(n),
        _ => out.push(Run { kinds, n, snow }),
    }
}

/// How much mana `out` is.
fn amount(out: &[Run]) -> u32 {
    out.iter().fold(0, |n, r| n.saturating_add(r.n))
}

/// What `GameState::mana_made` has found so far.
struct Made {
    out: Outs,
    tie: Tie,
    rest: bool,
}

/// Whether payment may apply `e`, an effect of a mana ability besides its
/// mana, right after the mana: one that asks nothing and needs no target
/// ("you gain 1 life", "This land deals 1 damage to you", "If there are no
/// depletion counters on this land, sacrifice it", a delayed trigger).
fn rest_ok(e: &Effect) -> bool {
    match e {
        Effect::IfCondition(_, inner) => inner.iter().all(rest_ok),
        Effect::GainLife { .. }
        | Effect::LoseLife { .. }
        | Effect::Delayed { .. }
        | Effect::DealDamage { .. }
        | Effect::Sacrifice { .. }
        // "This land doesn't untap during your next untap step." (the
        // bounce-tap lands).
        | Effect::SkipNextUntap {
            to: crate::card::Recipient::Source,
            ..
        } => true,
        _ => false,
    }
}

/// "Any type (or color) that a land ... could produce" (CR 106.7), as an
/// ability of a permanent asks it (`Effect::AddManaLandCould`): whose
/// lands, from that permanent's controller.
#[derive(Copy, Clone, Debug)]
struct Ask {
    whose: Who,
    basic: bool,
    gate: bool,
    /// Colorless too ("any type"), not colors only.
    any_type: bool,
}

/// The asks one permanent's mana abilities make.
type Asks = SmallVec<[Ask; 1]>;

/// A land on the battlefield, for `GameState::lands_could_produce_chained`.
struct CouldLand {
    id: ObjId,
    controller: PlayerId,
    basic: bool,
    gate: bool,
    kinds: Kinds,
    asks: Asks,
}

impl CouldLand {
    /// Whether this is one of the lands `ask` names, asked by a permanent
    /// `p` controls.
    fn asked_by(&self, p: PlayerId, ask: Ask) -> bool {
        (match ask.whose {
            Who::You => self.controller == p,
            Who::Opponents => self.controller != p,
            Who::Any => true,
        }) && (!ask.basic || self.basic)
            && (!ask.gate || self.gate)
    }
}

/// How the mana one activation adds relates.
#[derive(Copy, Clone, Default, Eq, PartialEq, Debug)]
enum Tie {
    /// Each mana's kind is its own ("Add {B}{R}", "Add one mana of any
    /// color").
    #[default]
    Free,
    /// "Two mana of any one color": all the same color.
    Same,
    /// "Two mana of different colors".
    Different,
}

/// An activated mana ability payment may activate.
#[derive(Clone, Debug)]
#[allow(clippy::struct_excessive_bools)] // independent costs and limits
pub(super) struct AbilityMana {
    pub id: ObjId,
    pub ability: AbilityId,
    /// Its mana cost (no hybrid, Phyrexian, or X symbols).
    cost: ManaRequirement,
    life: u32,
    tap: bool,
    sac: bool,
    /// It sacrifices its source without tapping it, and tapping that source
    /// as a plain one doesn't sacrifice it: payment may do both ("{T}: Add
    /// {G}." and "Sacrifice this artifact: Add {G}.", Horn of Ramos).
    after_tap: bool,
    /// Recorded for "activate only once each turn" and friends.
    per_turn: bool,
    once_ever: bool,
    /// Counters removed from its source as a cost.
    remove: Option<(CounterKind, u32)>,
    /// Counters put on its source as a cost ("Put a -0/-1 counter on
    /// this creature: Add {G}.").
    put: Option<(CounterKind, u32)>,
    /// It does more than add mana ("If there are no depletion counters on
    /// this land, sacrifice it."): the rest is applied after the mana.
    rest: bool,
    /// It exiles cards from its controller's graveyard as a cost ("{T},
    /// Exile a card from your graveyard: Add one mana of any color."):
    /// the oldest that match, as when it is activated by hand.
    exile: bool,
    /// It taps so many untapped permanents of its controller's as a cost
    /// ("Tap three untapped Elves you control: Add {G}{G}{G}."), and those
    /// it may tap, the ones of least other use first (`tappable_for`).
    also: u8,
    may_tap: SmallVec<[ObjId; 4]>,
    /// It sacrifices those instead ("{T}, Sacrifice a creature: Add
    /// {B}{B}."): they may have been tapped for mana first (CR 605.3a), but
    /// for the ones in `whole`, whose own mana sacrifices them.
    gives_up: bool,
    whole: SmallVec<[ObjId; 2]>,
    /// Its mana is restricted to what is being paid for, or has a rider
    /// (CR 106.6): what isn't spent is kept apart in the pool
    /// (`Activation::spare`), and it pays for no other mana ability.
    apart: bool,
    /// How many times it may be activated now.
    times: u8,
    /// The mana it adds, by the kinds each may be.
    out: Outs,
    tie: Tie,
    /// `out` includes the mana of the triggered mana abilities tapping it
    /// triggers (`boost_outs`).
    boosted: bool,
    /// How many runs of `out` are its own mana, before what triggered mana
    /// abilities add.
    own: usize,
    /// Where in `out` that mana begins when the ability makes several
    /// kinds (Rakdos Carnarium's {B}{R}): if the plan spends none of it,
    /// the triggered abilities resolve as by hand instead, asking which
    /// kind ("one mana of any type that land produced").
    ask_from: Option<u8>,
    /// Preference: lower first. Tapping costs least, then sacrificing,
    /// then paying mana or life.
    weight: u32,
}

/// One activation in a plan.
#[derive(Clone, Debug)]
#[allow(clippy::struct_excessive_bools)] // independent costs and limits
pub(super) struct Activation {
    pub id: ObjId,
    pub ability: AbilityId,
    /// The mana spent from the pool on its cost.
    pub spend: ManaPool,
    pub life: u32,
    pub tap: bool,
    pub sac: bool,
    pub per_turn: bool,
    pub once_ever: bool,
    pub remove: Option<(CounterKind, u32)>,
    pub put: Option<(CounterKind, u32)>,
    pub rest: bool,
    pub exile: bool,
    /// The permanents tapped for its cost besides its source.
    pub also: SmallVec<[ObjId; 3]>,
    /// They are sacrificed, the payer choosing among these.
    pub gives_up: Option<SmallVec<[ObjId; 4]>>,
    /// The mana it adds, colors chosen (CR 106.1b) and so many of each,
    /// triggered mana abilities' included when `boosted`.
    pub mana: SmallVec<[(Mana, u32); 4]>,
    /// The planner foresaw the mana of the triggered mana abilities its
    /// tap triggers (CR 605.1b); otherwise they resolve after it, as they
    /// do when it is activated by hand (`pay_with_abilities`).
    pub boosted: bool,
    /// How many entries of `mana` are its own (`AbilityMana::own`).
    pub own: usize,
    /// Its own mana is restricted or has a rider (`AbilityMana::apart`), and
    /// this much of it isn't spent.
    pub apart: bool,
    pub spare: SmallVec<[(Mana, u32); 2]>,
}

/// A payment that activates mana abilities: tap `taps` (as in the plain
/// plan), then activate `acts` in order, then pay `req` from the pool and
/// `life` for Phyrexian symbols.
#[derive(Clone, Debug)]
pub(super) struct AbilityPlan {
    pub taps: Sources,
    pub acts: SmallVec<[Activation; 4]>,
    pub req: ManaRequirement,
    pub life: u32,
}

impl GameState {
    /// Whether payment may need to look at activated mana abilities: some
    /// permanent has a printed activated ability, or abilities may be
    /// granted. One branch on the failure path of every payability check.
    #[inline]
    pub(super) fn ability_mana_possible(&self) -> bool {
        (self.activated_sources | self.grant_sources | self.eot_grants | self.mana_trigger_sources)
            != 0
            || self.hand_mana_cards > 0
    }

    /// The permanents of `p` with a "{T}: Add ..." that payment activates
    /// rather than taps for one mana, its tap the whole cost and the mana
    /// it adds settled (Bloom Tender), each with the ability: one that is
    /// tapped first to be returned for a cost (`tap_returned_for_mana`).
    #[cold]
    pub(super) fn settled_tappers(&self, p: PlayerId) -> SmallVec<[(ObjId, AbilityId); 2]> {
        if !self.ability_mana_possible() {
            return SmallVec::new();
        }
        self.ability_mana(p, Barred::default())
            .iter()
            .filter(|a| {
                a.tap
                    && !(a.sac || a.exile)
                    && a.times > 0
                    && a.life == 0
                    && a.cost.total() == 0
                    && (a.remove, a.put) == (None, None)
                    && a.ability != BOOSTED_TAP
                    && amount(&a.out) > 0
                    && a.out.iter().all(|r| r.kinds.is_power_of_two())
            })
            .map(|a| (a.id, a.ability))
            .collect()
    }

    /// The activated mana abilities of `p`'s permanents that payment may
    /// activate now (`Barred`: not those of the source of an ability being
    /// paid for, nor those by which a permanent given up for the cost would
    /// leave).
    pub(super) fn ability_mana(&self, p: PlayerId, barred: Barred<'_>) -> Vec<AbilityMana> {
        let exclude = barred.source;
        let grants = self.grants_exist();
        let mut out = Vec::new();
        for id in self.permanents_of(p) {
            let o = &self.objects[id];
            if !grants && !self.flags_of(o).has_mana_ability() {
                continue;
            }
            let Some(c) = self.characteristics(id) else {
                continue;
            };
            // CR 602.5, 605.1a: "its activated abilities can't be
            // activated" (Stony Silence, Karn, the Great Creator) includes
            // mana abilities.
            if self.mana_abilities_barred(p, id, &c) {
                continue;
            }
            // CR 302.6: only a creature's {T} abilities need it to have
            // been controlled since the turn began.
            let sick = self.summoning_sick(o, &c);
            for (i, a) in c.abilities.iter().enumerate() {
                let AbilityDef::Activated(ab) = self.pool.ability(*a) else {
                    continue;
                };
                if ab.cost.tap && (o.tapped || sick) || ab.cost.untap || ab.from_hand {
                    continue;
                }
                // Another instance of one listed (its uses cover both).
                if c.abilities.iter().take(i).any(|x| x == a) {
                    continue;
                }
                if leaves_as_cost(ab) && self.to_leave(id, barred) {
                    continue;
                }
                // "all activated abilities of that card" (Conspicuous Snoop):
                // none of the library's top card once it is being cast.
                if let Some(top) = exclude
                    && self.is_in(top, Zone::Library)
                    && self.own_abilities(top).contains(a)
                    && !self.own_abilities(id).contains(a)
                {
                    continue;
                }
                // The source of the ability being paid for pays with no
                // ability that takes it, but may tap others (Urza, Lord
                // High Artificer's {5}).
                let others = ab.cost.taps_chosen() || ab.cost.sacrifices_chosen();
                if Some(id) == exclude && (!others || ab.cost.tap || leaves_as_cost(ab)) {
                    continue;
                }
                if let Some(mut m) = self.usable_mana_ability(p, id, *a, ab, barred) {
                    if others && !self.tappable_for(p, &mut m, ab, barred) {
                        continue;
                    }
                    let other_colors = self.devotion_colors(p, id, ab, &m);
                    if self.mana_trigger_sources > 0 {
                        self.one_kind_boosts(p, &m, &mut out);
                    }
                    out.push(m);
                    out.extend(other_colors);
                }
            }
        }
        // "Exile this card from your hand: Add {R}." (Simian Spirit Guide,
        // CR 605.1a): a mana ability of a card in the hand, not of the
        // card being paid for (`exclude`).
        if self.hand_mana_cards > 0 {
            for &id in &self.player(p).hand {
                // Nor one kept to be discarded for the cost (CR 118.3).
                if Some(id) == exclude || self.to_leave(id, barred) {
                    continue;
                }
                let def = self.pool.get(self.objects[id].def);
                for a in &def.ability_ids {
                    if let AbilityDef::Activated(ab) = self.pool.ability(*a)
                        && ab.from_hand
                        && ab.cost.exile_hand
                        && let Some(m) = self.usable_mana_ability(p, id, *a, ab, barred)
                    {
                        out.push(m);
                    }
                }
            }
        }
        if self.mana_trigger_sources > 0 {
            self.boosted_taps(p, barred, &mut out);
        }
        out
    }

    /// Fill in what `m`'s cost may tap or sacrifice besides its source ("Tap
    /// an untapped artifact you control: Add {U}."), and how often that lets it be
    /// activated; `false` if not once. CR 302.6 doesn't ask how long those
    /// have been controlled: the cost has no {T} of theirs.
    #[cold]
    #[inline(never)]
    fn tappable_for(
        &self,
        p: PlayerId,
        m: &mut AbilityMana,
        ab: &ActivatedAbility,
        barred: Barred<'_>,
    ) -> bool {
        let Some(SacCost::Filter(filter)) = &ab.cost.sacrifice else {
            return false;
        };
        let why = m.gives_up.then_some(crate::card::PaidFor::CastOrActivate);
        let mut cands = self.sacrifice_candidates(p, filter, m.id, why);
        cands.retain(|c| {
            (if m.gives_up {
                !self.to_leave(*c, barred)
            } else {
                !self.objects[*c].tapped
            }) && Some(*c) != barred.source
                && !self.to_tap(*c, barred)
                && !(m.tap && *c == m.id)
        });
        let each = ab.cost.chosen_count();
        if cands.len() < each {
            return false;
        }
        // Those that make no mana themselves first, and of those the ones
        // that couldn't attack; the ability's own source last.
        let sources = self.mana_sources(p);
        cands.sort_by_cached_key(|c| {
            let o = &self.objects[*c];
            let sick = self
                .characteristics(*c)
                .is_some_and(|ch| self.summoning_sick(o, &ch));
            (
                *c == m.id,
                // The least to lose of what is given up.
                m.gives_up && o.kind != crate::state::ObjKind::Token,
                if m.gives_up { self.mana_value(o) } else { 0 },
                sources.iter().any(|(s, _)| s == c),
                !sick && self.has_mana_ability_now(*c),
                !sick,
            )
        });
        if !m.tap {
            let most = u8::try_from(cands.len() / each).unwrap_or(u8::MAX);
            m.times = if m.per_turn || m.once_ever {
                m.times.min(most)
            } else {
                most.min(MAX_OF_KIND)
            };
        }
        m.also = u8::try_from(each).unwrap_or(u8::MAX);
        if m.gives_up {
            m.whole = cands
                .iter()
                .copied()
                .filter(|c| self.sacrifices_for_mana(*c))
                .collect();
        }
        m.may_tap = cands.into();
        true
    }

    /// "Choose a color. Add an amount of mana of that color equal to your
    /// devotion to that color." (Nykthos, Shrine to Nyx; Nyx Lotus): `m`
    /// plans the color with the most devotion (`mana_made_into`); the
    /// same activation for each other color with some devotion, so that
    /// payment may choose one of those (CR 605.3b). The planner activates
    /// only one of them, as they share a {T}.
    #[cold]
    #[inline(never)]
    fn devotion_colors(
        &self,
        p: PlayerId,
        id: ObjId,
        ab: &ActivatedAbility,
        m: &AbilityMana,
    ) -> SmallVec<[AbilityMana; 2]> {
        let mut out = SmallVec::new();
        let [
            Effect::AddManaTimes {
                mana: Mana::Any,
                count: crate::card::Num::Count(i),
            },
        ] = ab.effects.as_slice()
        else {
            return out;
        };
        if !m.tap
            || !self
                .pool
                .get(self.objects[id].def)
                .counts
                .get(*i as usize)
                .is_some_and(|c| matches!(c, crate::card::CountExpr::DevotionChosen))
        {
            return out;
        }
        let best = m.out.first().map_or(0, |r| r.kinds);
        for color in Color::ALL {
            let bit: Kinds = 1 << (color as u8);
            if best & bit != 0 {
                continue;
            }
            let devotion = self.devotion(p, ColorSet::default().with(color));
            if devotion == 0 {
                continue;
            }
            let mut made = m.clone();
            made.out = smallvec::smallvec![Run {
                kinds: bit,
                n: devotion,
                snow: false,
            }];
            made.tie = Tie::Free;
            out.push(made);
        }
        out
    }

    /// `m`, one mana of a choice of kinds that nothing `boost_outs` foresees
    /// is added to, as the same activation for each kind something is added
    /// to: under Caged Sun naming green, Karplusan Forest tapped for {G}
    /// makes {G}{G}. The planner activates only one of them, as they share a
    /// {T}.
    #[cold]
    #[inline(never)]
    fn one_kind_boosts(&self, p: PlayerId, m: &AbilityMana, out: &mut Vec<AbilityMana>) {
        let [own] = m.out.as_slice() else {
            return;
        };
        if !m.tap
            || m.boosted
            || own.n != 1
            || own.kinds.is_power_of_two()
            || !self.mana_boosted(m.id)
        {
            return;
        }
        for bit in (0..6).map(|k| 1 << k).filter(|bit| own.kinds & bit != 0) {
            let one = Run { kinds: bit, ..*own };
            let Some((extra, tie)) = self.boost_outs(p, m.id, &[one]) else {
                continue;
            };
            let mut made = m.clone();
            made.out = smallvec::smallvec![one];
            made.out.extend(extra);
            made.tie = tie;
            made.boosted = true;
            out.push(made);
        }
    }

    /// Plain sources (`mana_sources`) whose mana triggered mana abilities
    /// add to (CR 605.1b: Wild Growth's {G} as the land is tapped), as
    /// activations making both: the planner may then count a land as two
    /// mana. Tapping it as a plain source adds the extra mana too, after
    /// the plan (`tap_for_plan`).
    #[cold]
    fn boosted_taps(&self, p: PlayerId, barred: Barred<'_>, out: &mut Vec<AbilityMana>) {
        let sources = self.mana_sources(p);
        self.boosted_taps_of(p, &sources, BOOSTED_TAP, barred, out);
    }

    /// The taps of `sources`, what a cost may be paid with, that make
    /// restricted mana (CR 106.6: Delighted Halfling's "one mana of any
    /// color. Spend this mana only to cast a legendary spell") and that
    /// triggered mana abilities add to, as `boosted_taps`. What they add
    /// isn't restricted. Not under a multiplier, whose extra mana is.
    #[cold]
    fn restricted_taps(
        &self,
        p: PlayerId,
        sources: &[(ObjId, Mana)],
        barred: Barred<'_>,
        out: &mut Vec<AbilityMana>,
    ) {
        let restricted: Sources = sources
            .iter()
            .copied()
            .filter(|(id, m)| {
                self.objects
                    .get(*id)
                    .is_some_and(|o| o.zone == Zone::Battlefield)
                    && self.restriction_on(*id, *m).is_some()
                    // An entry of a creature or an artifact may be the
                    // tap of convoke or improvise, which makes no mana of
                    // any color.
                    && (*m == Mana::Any
                        || self
                            .characteristics(*id)
                            .is_some_and(|c| !c.is_creature() && !c.types.contains(crate::card::CardType::Artifact)))
                    && self.mana_boosts(*id).1 == 1
            })
            .collect();
        self.boosted_taps_of(p, &restricted, RESTRICTED_TAP, barred, out);
    }

    /// `boosted_taps` of the permanents of `sources`, as the ability `tap`.
    #[cold]
    fn boosted_taps_of(
        &self,
        p: PlayerId,
        sources: &[(ObjId, Mana)],
        tap: AbilityId,
        barred: Barred<'_>,
        out: &mut Vec<AbilityMana>,
    ) {
        let mut seen: SmallVec<[ObjId; 8]> = SmallVec::new();
        for (id, _) in sources {
            if Some(*id) == barred.source || seen.contains(id) {
                continue;
            }
            seen.push(*id);
            let sac = self.sacrifices_for_mana(*id);
            if sac && self.to_leave(*id, barred) {
                continue;
            }
            let own = sources
                .iter()
                .filter(|(s, _)| s == id)
                .fold(0, |k, (_, m)| k | kinds_of(*m));
            let own = Run {
                kinds: own,
                n: 1,
                snow: false,
            };
            let extra = self.boost_outs(p, *id, &[own]);
            let foreseen = extra.is_some();
            let (extra, tie) = extra.unwrap_or_default();
            let mut runs: Outs = smallvec::smallvec![own];
            runs.extend(extra);
            let made = AbilityMana {
                id: *id,
                ability: tap,
                cost: ManaRequirement::default(),
                life: 0,
                tap: true,
                // A Treasure's "{T}, Sacrifice this".
                sac,
                after_tap: false,
                per_turn: false,
                once_ever: false,
                remove: None,
                put: None,
                rest: false,
                exile: false,
                also: 0,
                may_tap: SmallVec::new(),
                gives_up: false,
                whole: SmallVec::new(),
                apart: false,
                times: 1,
                out: runs,
                tie,
                boosted: foreseen,
                own: 1,
                ask_from: None,
                weight: 1,
            };
            if foreseen {
                out.push(made);
            } else {
                self.one_kind_boosts(p, &made, out);
            }
        }
    }

    /// The controller and characteristics of a permanent tapped for mana: as
    /// it last existed if the mana ability's cost took it away ("{T},
    /// Sacrifice this land: Add {C}{C}" taps the land for mana: CR 106.12,
    /// 608.2h).
    pub(super) fn mana_tapped(
        &self,
        id: ObjId,
    ) -> Option<(PlayerId, crate::state::Characteristics)> {
        if let Some(o) = self.objects.get(id) {
            return Some((o.controller, self.characteristics(id)?));
        }
        let last = self.lki.get(&id)?;
        Some((last.object.controller, last.characteristics))
    }

    /// `status_ok` for a permanent tapped for mana (`mana_tapped`).
    pub(super) fn tapped_status_ok(&self, f: &crate::card::ObjFilter, id: ObjId) -> bool {
        if self.objects.contains_key(id) {
            return self.status_ok(f, id);
        }
        self.lki
            .get(&id)
            .is_some_and(|last| self.lki_status_ok(f, id, last))
    }

    /// The triggered mana abilities (`AbilityDef::ManaTrigger`) that
    /// trigger when `tapped` is tapped for mana, and by how much mana
    /// replacements (`Replaces::TappedForMana`) multiply its own mana.
    /// Each trigger comes with its source, its controller (a delayed one's,
    /// "Until end of turn, whenever a player taps an Island for mana"),
    /// and the kind of mana it needs the permanent to have made ("for
    /// {C}"; the chosen color filled in).
    pub(super) fn mana_boosts(&self, tapped: ObjId) -> (SmallVec<[ManaBoost; 2]>, u32) {
        let mut out = SmallVec::new();
        let mut times = 1u32;
        let Some((by, tc)) = self.mana_tapped(tapped) else {
            return (out, times);
        };
        for src in &self.battlefield {
            let o = &self.objects[*src];
            if !self.flags_of(o).has_mana_trigger() {
                continue;
            }
            let Some(c) = self.characteristics(*src) else {
                continue;
            };
            for a in &c.abilities {
                match self.pool.ability(*a) {
                    AbilityDef::ManaTrigger { what, form, .. } => {
                        // "Whenever a land with the same name as the
                        // exiled card is tapped for mana" (Extraplanar
                        // Lens, CR 607.2a).
                        let filled;
                        let what = if what
                            .same
                            .is_some_and(|s| matches!(s.of, crate::card::SameOf::Exiled(_)))
                        {
                            filled = self.with_same_of(what, Some(*src));
                            &filled
                        } else {
                            what
                        };
                        if (!what.enchanted || o.attached_to == Some(tapped))
                            && what.matches(tapped, by, &tc, Some(*src), Some(o.controller))
                            && self.tapped_status_ok(what, tapped)
                        {
                            let boost = ManaBoost {
                                source: *src,
                                ability: *a,
                                made: form.made.map(|m| chosen_kind(m, o.chosen)),
                            };
                            // CR 605.4: "triggers an additional time" is
                            // for triggered mana abilities too.
                            let n = self.mana_trigger_copies(*src, &c, tapped);
                            out.extend(std::iter::repeat_n(boost, n));
                        }
                    }
                    // CR 106.12, 614.1a: "it produces three times as much
                    // of that mana instead"; several multiply together.
                    AbilityDef::Replacement(r) => {
                        if let crate::card::Replaces::TappedForMana {
                            what,
                            two_or_more: false,
                        } = &r.replaces
                            && matches!(
                                r.replacement,
                                crate::card::Replacement::Double | crate::card::Replacement::Triple
                            )
                            && what.matches(tapped, by, &tc, Some(*src), Some(o.controller))
                            && self.tapped_status_ok(what, tapped)
                        {
                            times = times.saturating_mul(match r.replacement {
                                crate::card::Replacement::Triple => 3,
                                _ => 2,
                            });
                        }
                    }
                    _ => {}
                }
            }
        }
        // CR 603.7c: "Until end of turn, whenever a player taps an Island
        // for mana, that player adds an additional {U}." (High Tide), a
        // delayed triggered mana ability, its controller's.
        if self.eot_mana_triggers > 0 {
            for dt in &self.delayed_triggers {
                let AbilityDef::ManaTrigger { what, form, .. } =
                    self.pool.ability(dt.ability.ability)
                else {
                    continue;
                };
                let src = dt.ability.source;
                if what.matches(tapped, by, &tc, Some(src), Some(dt.controller))
                    && self.tapped_status_ok(what, tapped)
                {
                    out.push(ManaBoost {
                        source: src,
                        ability: dt.ability.ability,
                        made: form.made.map(|m| chosen_kind(m, Chosen::None)),
                    });
                }
            }
        }
        (out, times)
    }

    /// Whether a mana replacement makes `tapped`, if tapped for two or
    /// more mana, produce {C} instead of any other type and amount
    /// (Damping Sphere; CR 106.12, 614.1a). Only while some permanent has
    /// a mana trigger or replacement (`mana_trigger_sources`).
    #[cold]
    #[inline(never)]
    pub(super) fn mana_damped(&self, tapped: ObjId) -> bool {
        let Some((by, tc)) = self.mana_tapped(tapped) else {
            return false;
        };
        self.battlefield.iter().any(|src| {
            let o = &self.objects[*src];
            self.flags_of(o).has_mana_trigger()
                && self.characteristics(*src).is_some_and(|c| {
                    c.abilities.iter().any(|a| {
                        matches!(self.pool.ability(*a), AbilityDef::Replacement(r)
                            if r.replacement == crate::card::Replacement::ProducesColorless
                                && matches!(&r.replaces, crate::card::Replaces::TappedForMana {
                                    what,
                                    two_or_more: true,
                                } if what.matches(
                                    tapped,
                                    by,
                                    &tc,
                                    Some(*src),
                                    Some(o.controller),
                                ) && self.tapped_status_ok(what, tapped)))
                    })
                })
        })
    }

    /// What the mana replacements in force make `tapped` produce instead
    /// of any other type (`Replacement::Produces`; CR 106.12, 614.1a): the
    /// kinds its controller may choose from, and whether it is one mana
    /// ("and amount"). Each replacement applies once in an order they
    /// choose (CR 616.1), so any may be the last. `None` without any. Only
    /// while something has a mana trigger or replacement
    /// (`mana_trigger_sources`).
    #[cold]
    #[inline(never)]
    pub(super) fn mana_shift(&self, tapped: ObjId) -> Option<(Kinds, bool)> {
        use crate::card::{Replacement, Replaces, Subtype};
        let (controller, tc) = self.mana_tapped(tapped)?;
        let mut kinds: Kinds = 0;
        let mut one = false;
        let mut apply =
            |what: &crate::card::ObjFilter, by: Replacement, src: Option<ObjId>, p: PlayerId| {
                let made = match by {
                    Replacement::Produces { kinds, .. } => kinds,
                    Replacement::ProducesByType(to) => Color::ALL
                        .into_iter()
                        .zip(to)
                        .filter(|(c, _)| tc.has_subtype(Subtype::basic(*c)))
                        .filter_map(|(_, m)| m)
                        .fold(0, |k, c| k | (1 << (c as u8))),
                    _ => 0,
                };
                if made != 0
                    && what.matches(tapped, controller, &tc, src, Some(p))
                    && self.tapped_status_ok(what, tapped)
                {
                    kinds |= made;
                    one |= matches!(by, Replacement::Produces { one: true, .. });
                }
            };
        for src in &self.battlefield {
            let o = &self.objects[*src];
            if !self.flags_of(o).has_mana_trigger() {
                continue;
            }
            let Some(c) = self.characteristics(*src) else {
                continue;
            };
            for a in &c.abilities {
                if let AbilityDef::Replacement(r) = self.pool.ability(*a)
                    && let Replaces::TappedForMana {
                        what,
                        two_or_more: false,
                    } = &r.replaces
                {
                    apply(what, r.replacement, Some(*src), o.controller);
                }
            }
        }
        for (p, what, by) in &self.turn_mana_shifts {
            apply(what, *by, None, *p);
        }
        (kinds != 0).then_some((kinds, one))
    }

    /// The kinds in `kinds` as mana, all five colors as "any".
    pub(super) fn shifted_manas(kinds: Kinds) -> SmallVec<[Mana; 2]> {
        let mut out = SmallVec::new();
        if kinds & ANY_COLOR == ANY_COLOR {
            out.push(Mana::Any);
        } else {
            out.extend(
                Color::ALL
                    .into_iter()
                    .filter(|c| kinds & (1 << (*c as u8)) != 0)
                    .map(Mana::Colored),
            );
        }
        if kinds & COLORLESS != 0 {
            out.push(Mana::Colorless);
        }
        out
    }

    /// The plain sources `list` as the mana replacements in force have them
    /// (`mana_shift`): each entry of a permanent one applies to makes the
    /// kinds it gives instead.
    #[cold]
    #[inline(never)]
    pub(super) fn shift_sources(&self, list: &mut Sources) {
        let mut out = Sources::new();
        let mut done: SmallVec<[ObjId; 8]> = SmallVec::new();
        let mut any = false;
        for (id, m) in list.iter() {
            if done.contains(id) {
                continue;
            }
            if let Some((kinds, _)) = self.mana_shift(*id) {
                any = true;
                done.push(*id);
                out.extend(Self::shifted_manas(kinds).into_iter().map(|m| (*id, m)));
            } else {
                out.push((*id, *m));
            }
        }
        if any {
            *list = out;
        }
    }

    /// The mana `tapped` just made (`tapped_produced`, already in `p`'s
    /// pool) changed as the mana replacements in force have it
    /// (`mana_shift`), `p` choosing among several kinds. Mana that is
    /// already so (a payment's plan chose it) stays.
    fn shift_produced(&mut self, p: PlayerId, tapped: ObjId, restricted_base: usize) {
        let Some((kinds, one)) = self.mana_shift(tapped) else {
            return;
        };
        let made = self.tapped_produced;
        let total = made.total();
        let fits = (0..5).all(|c| made.colored[c] == 0 || kinds & (1 << c) != 0)
            && (made.colorless == 0 || kinds & COLORLESS != 0);
        // Of a choice of kinds, payment chose already if all are one kind.
        let chosen =
            (0..5).filter(|c| made.colored[*c] > 0).count() + usize::from(made.colorless > 0) == 1;
        if total == 0 || (fits && chosen && (!one || total == 1)) {
            return;
        }
        let mut choices: SmallVec<[Mana; 5]> = SmallVec::new();
        for c in Color::ALL {
            if kinds & (1 << (c as u8)) != 0 {
                choices.push(Mana::Colored(c));
            }
        }
        let to = match choices.as_slice() {
            [] => Mana::Colorless,
            [m] => *m,
            _ => {
                let options = choices
                    .iter()
                    .filter_map(|m| match m {
                        Mana::Colored(c) => Some(crate::decision::Choice::Color(*c)),
                        _ => None,
                    })
                    .collect();
                let k = self.choose_mid(p, crate::decision::DecisionKind::ChooseColor, options);
                choices[k.min(choices.len() - 1)]
            }
        };
        let base = restricted_base.min(self.restricted_pool.len());
        let plain = self.plain_produced(base);
        let restricted = self.restricted_pool.len() - base;
        if one && restricted > 0 {
            self.restricted_pool.truncate(base + 1);
        }
        for r in &mut self.restricted_pool[base..] {
            r.mana = to;
        }
        let mut now = plain.total();
        if one {
            now = u32::from(restricted == 0);
        }
        let pool = &mut self.player_mut(p).mana_pool;
        for c in 0..5 {
            pool.colored[c] = pool.colored[c].saturating_sub(plain.colored[c]);
        }
        pool.colorless = pool.colorless.saturating_sub(plain.colorless);
        for _ in 0..now {
            pool.add(to);
        }
        let mut produced = ManaPool::default();
        for _ in 0..(if one { 1 } else { total }) {
            produced.add(to);
        }
        self.tapped_produced = produced;
    }

    /// Whether tapping `tapped` for mana triggers a mana ability or has
    /// its mana multiplied.
    pub(super) fn mana_boosted(&self, tapped: ObjId) -> bool {
        let (triggers, times) = self.mana_boosts(tapped);
        !triggers.is_empty() || times > 1
    }

    /// The colors among the cards `source` exiled that are still in exile
    /// (CR 607.2a), each judged as the card is (CR 406.3: a face-down one
    /// has none).
    pub(super) fn exiled_colors(&self, ctx: &EffectCtx) -> ColorSet {
        let mut seen = ColorSet::default();
        for id in self.exiled_by(ctx.source, ctx.lent) {
            if self.objects[id].exiled_face_down() {
                continue;
            }
            for col in self.base_characteristics(&self.objects[id]).colors.iter() {
                seen = seen.with(col);
            }
        }
        seen
    }

    /// The colors among the permanents `p` controls matching `filter`
    /// ("For each color among permanents you control"), for `src`'s
    /// filter.
    pub(super) fn colors_among(
        &self,
        p: PlayerId,
        filter: &crate::card::ObjFilter,
        src: ObjId,
    ) -> crate::mana::ColorSet {
        let mut seen = crate::mana::ColorSet::default();
        for id in self.permanents_of(p) {
            if let Some(c) = self.characteristics(id)
                && filter.matches(id, p, &c, Some(src), Some(p))
                && self.status_ok(filter, id)
            {
                for col in c.colors.iter() {
                    seen = seen.with(col);
                }
            }
        }
        seen
    }

    /// The colors among the cards in `p`'s graveyard matching `filter`
    /// ("any color among legendary creature cards in your graveyard",
    /// The Grey Havens).
    pub(super) fn colors_among_graveyard(
        &self,
        p: PlayerId,
        filter: &crate::card::ObjFilter,
    ) -> crate::mana::ColorSet {
        let mut seen = crate::mana::ColorSet::default();
        for id in &self.player(p).graveyard {
            let o = &self.objects[*id];
            let c = self.base_characteristics(o);
            if filter.matches(*id, o.owner, &c, None, Some(p)) && self.status_ok(filter, *id) {
                for col in c.colors.iter() {
                    seen = seen.with(col);
                }
            }
        }
        seen
    }

    /// The colors one mana of "any color among ..." may be
    /// (`Effect::AddManaColorAmong`, `Effect::AddManaSourceColor`).
    pub(super) fn color_among_choices(
        &self,
        e: &Effect,
        p: PlayerId,
        src: ObjId,
    ) -> crate::mana::ColorSet {
        match e {
            Effect::AddManaColorAmong {
                filter,
                graveyard: true,
            } => self.colors_among_graveyard(p, filter),
            Effect::AddManaColorAmong { filter, .. } => self.colors_among(p, filter, src),
            Effect::AddManaSourceColor => self
                .characteristics(src)
                .map(|c| c.colors)
                .unwrap_or_default(),
            _ => crate::mana::ColorSet::default(),
        }
    }

    /// The kinds of the extra mana triggered mana abilities add as
    /// `tapped` is tapped for mana, making `own` (the kinds of each of its
    /// mana), and the extra mana a mana replacement makes of it; `None`
    /// without any (or with any the planner can't foresee). The tie is
    /// `Same` when the extra mana is "of any type that land produced" for
    /// a permanent making one mana of a choice of kinds (Roxanne, Starfall
    /// Savant tapping an artifact token for one mana of any color): the
    /// extra mana is of the kind chosen for its own.
    fn boost_outs(&self, p: PlayerId, tapped: ObjId, own: &[Run]) -> Option<(Outs, Tie)> {
        let mut out = Outs::new();
        let mut tie = Tie::Free;
        let all = own.iter().fold(0, |k, m| k | m.kinds);
        let (triggers, times) = self.mana_boosts(tapped);
        if times > 1 {
            // Three times as much of that mana: of a permanent making
            // mana of known kinds, as much again of the same kinds.
            // One mana of a choice of kinds: more of the kind chosen.
            if own.iter().any(|r| r.kinds.count_ones() != 1) {
                if amount(own) != 1 || !triggers.is_empty() {
                    return None;
                }
                tie = Tie::Same;
            }
            let snow = self.is_snow(tapped);
            for r in own {
                add_run_from(&mut out, r.kinds, r.n.saturating_mul(times - 1), snow);
            }
        }
        for b in triggers {
            // "Whenever you tap a land for {C}": only if it makes that
            // kind, whatever else it makes (Gruul Turf's {R}{G} for green).
            // One that may make others is planned as each of its kinds
            // (`one_kind_boosts`).
            if let Some(need) = b.made {
                if all & need == 0 {
                    continue;
                }
                if !own.iter().any(|r| r.kinds & !need == 0) {
                    return None;
                }
            }
            let effects = self.pool.ability(b.ability).effects();
            // CR 106.3: the mana's source is the ability's (Glittering
            // Frost, a snow Aura), not the permanent tapped.
            let snow = self.is_snow(b.source);
            // "One mana of any type that land produced": of a permanent
            // making one kind, that kind; of one making mana each of one
            // known kind (Rakdos Carnarium's {B}{R}), any of those kinds.
            // Sasaya's Essence: as many as the lands of that name.
            let copies = match effects {
                [Effect::AddManaProduced] => Some(1),
                [Effect::AddManaProducedNamesakes] => Some(self.other_namesake_lands(p, tapped)),
                _ => None,
            };
            if copies == Some(0) {
                continue;
            }
            if let Some(copies) = copies {
                if all.count_ones() != 1
                    && !(times == 1
                        && amount(own) > 1
                        && own.iter().all(|r| r.kinds.is_power_of_two()))
                {
                    if amount(own) != 1 || times > 1 {
                        return None;
                    }
                    tie = Tie::Same;
                }
                add_run_from(&mut out, all, copies, snow);
                continue;
            }
            let (made, made_tie, rest) = self.mana_made(p, b.source, b.ability, effects)?;
            if (made_tie != Tie::Free && amount(&made) > 1) || rest || tie == Tie::Same {
                return None;
            }
            for r in made {
                add_run_from(&mut out, r.kinds, r.n, snow);
            }
        }
        if tie == Tie::Same && out.iter().any(|r| r.kinds != own[0].kinds) {
            return None;
        }
        (!out.is_empty()).then_some((out, tie))
    }

    /// How many lands `p` controls other than `land` have its name (CR
    /// 201.2a: a land with no name shares none).
    pub(super) fn other_namesake_lands(&self, p: PlayerId, land: ObjId) -> u32 {
        let Some(name) = self.characteristics_or_lki(land).map(|c| c.name) else {
            return 0;
        };
        let n = self
            .battlefield
            .iter()
            .filter(|id| **id != land && self.objects[**id].controller == p)
            .filter(|id| {
                self.characteristics(**id)
                    .is_some_and(|c| c.is_land() && self.pool.shares_name(c.name, name))
            })
            .count();
        u32::try_from(n).unwrap_or(u32::MAX)
    }

    /// CR 605.4a: the triggered mana abilities of `tapped`, just tapped for
    /// mana, resolve at once, adding their mana for its controller; first
    /// mana replacements change what it made (`tapped_produced`; the
    /// restricted mana it made is `restricted_pool` from
    /// `restricted_base`): Damping Sphere's {C}, then the multipliers. The
    /// rest of it is held to `restriction` if given: a payment that taps
    /// the permanent spends that mana from the pool itself.
    #[cold]
    #[inline(never)]
    pub(super) fn fire_mana_triggers(
        &mut self,
        tapped: ObjId,
        restricted_base: usize,
        restriction: Option<&crate::card::ManaRestriction>,
    ) {
        let Some((p, _)) = self.mana_tapped(tapped) else {
            return;
        };
        // "If a land is tapped for two or more mana, it produces {C}
        // instead of any other type and amount." (Damping Sphere): applied
        // first, the player's choice of order (CR 616.1) that keeps the
        // most mana; a multiplier then multiplies the {C}.
        if self.tapped_produced.total() >= 2 && self.mana_damped(tapped) {
            self.damp_produced(p, restricted_base);
        }
        self.shift_produced(p, tapped, restricted_base);
        let (triggers, times) = self.mana_boosts(tapped);
        let made = self.tapped_produced;
        if times > 1 {
            // "It produces three times as much of that mana instead": the
            // same mana, so a restriction or a rider it has applies to all
            // of it (CR 106.6; the cards' rulings). What triggered mana
            // abilities add below isn't that mana.
            let base = restricted_base.min(self.restricted_pool.len());
            let plain = self.plain_produced(base);
            let more = |n: u32| n.saturating_mul(times - 1);
            let held: Vec<_> = self.restricted_pool[base..].to_vec();
            for r in held {
                for _ in 1..times {
                    self.restricted_pool.push(r.clone());
                }
            }
            let kinds = Color::ALL
                .into_iter()
                .map(|c| (Mana::Colored(c), plain.colored[c as usize]))
                .chain(std::iter::once((Mana::Colorless, plain.colorless)));
            for (mana, n) in kinds {
                let Some(r) = restriction else {
                    self.player_mut(p).mana_pool.add_n(mana, more(n));
                    continue;
                };
                for _ in 0..more(n) {
                    self.restricted_pool.push(crate::state::RestrictedMana {
                        player: p,
                        mana,
                        restriction: Box::new(r.clone()),
                        rider: None,
                        turn: false,
                    });
                }
            }
        }
        for b in triggers {
            if let Some(need) = b.made {
                let has = (0..5).any(|c| need & (1 << c) != 0 && made.colored[c] > 0)
                    || (need & COLORLESS != 0 && made.colorless > 0);
                if !has {
                    continue;
                }
            }
            let (src, a) = (b.source, b.ability);
            let pool = std::sync::Arc::clone(&self.pool);
            let mut ctx = EffectCtx {
                trigger_obj: Some(tapped),
                counts: pool.counts_owner(a),
                lent: self.lent(src, a),
                ..EffectCtx::new(src, p)
            };
            let before = self.unspent_mana(p);
            for e in pool.ability(a).effects() {
                self.apply_effect(&mut ctx, e);
            }
            self.emit(Event::ManaAbilityResolved {
                source: src,
                n: self.unspent_mana(p).saturating_sub(before),
            });
            // Its damage has had its results before whatever is being paid
            // for goes on.
            self.settle_damage();
        }
    }

    /// How much mana the permanent `tapped` made as it was just tapped for
    /// mana (`tapped_produced`, as `fire_mana_triggers` left it), the
    /// multipliers counted and what other mana abilities added not.
    pub(super) fn tapped_total(&self, tapped: ObjId) -> u32 {
        self.tapped_produced
            .total()
            .saturating_mul(self.mana_boosts(tapped).1)
    }

    /// `Event::ManaAbilityResolved` for a planned activation of `source`
    /// making `n` mana itself, and, `boosted`, for the triggered mana
    /// abilities the planner foresaw (`boost_outs`).
    #[cold]
    #[inline(never)]
    pub(super) fn emit_planned_mana(&mut self, p: PlayerId, source: ObjId, n: u32, boosted: bool) {
        if !boosted {
            self.emit(Event::ManaAbilityResolved { source, n });
            return;
        }
        let (triggers, times) = self.mana_boosts(source);
        self.emit(Event::ManaAbilityResolved {
            source,
            n: n.saturating_mul(times),
        });
        for b in triggers {
            let effects = self.pool.ability(b.ability).effects();
            let n = match effects {
                [Effect::AddManaProduced] => 1,
                [Effect::AddManaProducedNamesakes] => self.other_namesake_lands(p, source),
                _ => self
                    .mana_made(p, b.source, b.ability, effects)
                    .map_or(0, |(made, ..)| amount(&made)),
            };
            self.emit(Event::ManaAbilityResolved {
                source: b.source,
                n,
            });
        }
    }

    /// The unrestricted part of the mana a permanent just made
    /// (`tapped_produced`), its restricted mana being `restricted_pool`
    /// from `base`.
    fn plain_produced(&self, base: usize) -> ManaPool {
        let mut plain = self.tapped_produced;
        for r in &self.restricted_pool[base..] {
            let n = match r.mana {
                Mana::Colored(c) => &mut plain.colored[c as usize],
                _ => &mut plain.colorless,
            };
            *n = n.saturating_sub(1);
        }
        plain
    }

    /// Damping Sphere's replacement of the mana a permanent just made
    /// (`tapped_produced`, already in `p`'s pool; its restricted mana
    /// `restricted_pool` from `restricted_base`): one {C} instead. Mana
    /// with a restriction keeps it (CR 106.6: the replacement changes the
    /// type and amount only).
    fn damp_produced(&mut self, p: PlayerId, restricted_base: usize) {
        let base = restricted_base.min(self.restricted_pool.len());
        let plain = self.plain_produced(base);
        let restricted: Vec<_> = self.restricted_pool.drain(base..).collect();
        let pool = &mut self.player_mut(p).mana_pool;
        for c in 0..5 {
            pool.colored[c] = pool.colored[c].saturating_sub(plain.colored[c]);
        }
        pool.colorless = pool.colorless.saturating_sub(plain.colorless);
        if let Some(mut one) = restricted.into_iter().next() {
            one.mana = Mana::Colorless;
            self.restricted_pool.push(one);
        } else {
            pool.colorless = pool.colorless.saturating_add(1);
        }
        self.tapped_produced = ManaPool {
            colorless: 1,
            ..ManaPool::default()
        };
    }

    /// The kinds of mana lands (`whose`, from `p`; `basic`: basic lands
    /// only) could produce (CR 106.7): their mana abilities' mana, whatever
    /// they cost and whether or not they could be activated. A land that
    /// itself asks what lands could produce makes what those could
    /// (`lands_could_produce_chained`).
    pub(super) fn lands_could_produce(
        &self,
        p: PlayerId,
        whose: Who,
        basic: bool,
        gate: bool,
    ) -> Kinds {
        let ask = Ask {
            whose,
            basic,
            gate,
            any_type: true,
        };
        let mut kinds: Kinds = 0;
        let mut asks = Asks::new();
        for id in &self.battlefield {
            let o = &self.objects[*id];
            let theirs = match whose {
                Who::You => o.controller == p,
                Who::Opponents => o.controller != p,
                Who::Any => true,
            };
            if !theirs {
                continue;
            }
            let Some(ch) = self.characteristics(*id) else {
                continue;
            };
            if !ch.is_land()
                || (basic && !ch.supertypes.contains(crate::card::Supertype::Basic))
                || (gate && !ch.has_subtype(crate::card::Subtype::GATE))
            {
                continue;
            }
            kinds |= self.kinds_could_produce(*id, o, &ch, &mut asks);
        }
        if asks.is_empty() {
            return kinds;
        }
        self.lands_could_produce_chained()
            .iter()
            .filter(|l| l.asked_by(p, ask))
            .fold(0, |k, l| k | l.kinds)
    }

    /// What each land on the battlefield could produce when some of them
    /// ask what other lands could (Reflecting Pool, Exotic Orchard): the
    /// kinds their other abilities make, then what the asks add, until
    /// nothing more is added. Lands that only ask one another make
    /// nothing (Exotic Orchard's ruling of 2009-02-01: "Lands that produce
    /// mana based only on what other lands 'could produce' won't help each
    /// other unless some other land allows one of them to actually produce
    /// some type of mana."); an Exotic Orchard an opponent's Forest lets
    /// make {G} lets its controller's Reflecting Pool make {G} too.
    #[cold]
    #[inline(never)]
    fn lands_could_produce_chained(&self) -> Vec<CouldLand> {
        let mut lands: Vec<CouldLand> = Vec::new();
        for id in &self.battlefield {
            let o = &self.objects[*id];
            let Some(ch) = self.characteristics(*id) else {
                continue;
            };
            if !ch.is_land() {
                continue;
            }
            let mut asks = Asks::new();
            let kinds = self.kinds_could_produce(*id, o, &ch, &mut asks);
            lands.push(CouldLand {
                id: *id,
                controller: o.controller,
                basic: ch.supertypes.contains(crate::card::Supertype::Basic),
                gate: ch.has_subtype(crate::card::Subtype::GATE),
                kinds,
                asks,
            });
        }
        // Six kinds a land: this ends.
        loop {
            let mut grew = false;
            for i in 0..lands.len() {
                let mut kinds = lands[i].kinds;
                for ask in &lands[i].asks {
                    let mut k = lands
                        .iter()
                        .filter(|l| l.asked_by(lands[i].controller, *ask))
                        .fold(0, |k, l| k | l.kinds);
                    if !ask.any_type {
                        k &= ANY_COLOR;
                    }
                    kinds |= k;
                }
                if kinds != lands[i].kinds {
                    lands[i].kinds = kinds;
                    grew = true;
                }
            }
            if !grew {
                return lands;
            }
        }
    }

    /// Whether permanent `id` could produce colorless mana (CR 106.7, "a
    /// land ... that could produce {C}", `StatusQuals::could_produce_c`).
    #[cold]
    #[inline(never)]
    pub(crate) fn could_produce_colorless(&self, id: ObjId) -> bool {
        let Some(o) = self.objects.get(id) else {
            return false;
        };
        let Some(ch) = self.characteristics(id) else {
            return false;
        };
        let mut asks = Asks::new();
        let mut kinds = self.kinds_could_produce(id, o, &ch, &mut asks);
        if !asks.is_empty() {
            let lands = self.lands_could_produce_chained();
            for ask in asks.iter().filter(|a| a.any_type) {
                kinds |= lands
                    .iter()
                    .filter(|l| l.id != id && l.asked_by(o.controller, *ask))
                    .fold(0, |k, l| k | l.kinds);
            }
            // A land is among them, with what its own asks add.
            kinds |= lands.iter().find(|l| l.id == id).map_or(0, |l| l.kinds);
        }
        kinds & COLORLESS != 0
    }

    /// The kinds of mana one permanent's mana abilities could produce
    /// (`lands_could_produce`), but for what they ask of other lands,
    /// which is added to `asks`.
    fn kinds_could_produce(
        &self,
        id: ObjId,
        o: &crate::state::GameObject,
        ch: &crate::state::Characteristics,
        asks: &mut Asks,
    ) -> Kinds {
        // CR 106.7: "taking into account any applicable replacement
        // effects": Damping Sphere's {C} for two or more mana, and the
        // multipliers that make one mana two.
        let replaced = self.mana_trigger_sources > 0;
        let damped = replaced && self.mana_damped(id);
        let times = if damped { self.mana_boosts(id).1 } else { 1 };
        let mut any_damped = false;
        let mut damp = |k: Kinds, n: u32| {
            if !damped || k == 0 || n.saturating_mul(times) < 2 {
                return k;
            }
            any_damped = true;
            if n == VARIES && times < 2 {
                k | COLORLESS
            } else {
                COLORLESS
            }
        };
        let mut kinds: Kinds = 0;
        for color in ch.land_mana() {
            kinds |= damp(1 << (color as u8), 1);
        }
        let chosen = o.chosen.color().map_or(0, |c| 1 << (c as u8));
        let of = |m: Mana| {
            if m == Mana::Chosen {
                chosen
            } else {
                kinds_of(m)
            }
        };
        for a in &ch.abilities {
            match self.pool.ability(*a) {
                AbilityDef::TapForMana(mana) | AbilityDef::SacForMana(mana) => {
                    kinds |= damp(of(*mana), 1);
                }
                AbilityDef::RestrictedMana { mana, .. } => kinds |= damp(of(*mana), 1),
                AbilityDef::Activated(ab) if ab.is_mana_ability() => {
                    let ctx = EffectCtx {
                        counts: self.pool.counts_owner(*a),
                        lent: self.lent(id, *a),
                        ..EffectCtx::new(id, o.controller)
                    };
                    let chosen = if ctx.lent.is_some() { 0 } else { chosen };
                    let asked = asks.len();
                    let (mut k, n) = self.could_add(&ab.effects, &ctx, chosen, asks);
                    if ab.cost.tap {
                        // Mana of the types other lands could produce, more
                        // than one of it: {C} too.
                        if asks.len() > asked && damp(ANY_COLOR, n) == COLORLESS {
                            asks.truncate(asked);
                            k = COLORLESS;
                        }
                        k = damp(k, n);
                    }
                    kinds |= k;
                }
                _ => {}
            }
        }
        // Applied before a replacement that changes only the type, the {C}
        // is changed too; applied after it, not.
        if kinds != 0
            && replaced
            && let Some((shifted, one)) = self.mana_shift(id)
        {
            return if any_damped && (!one || times > 1) {
                shifted | COLORLESS
            } else {
                shifted
            };
        }
        kinds
    }

    /// The kinds of mana `effects`, of a mana ability of `ctx`'s source,
    /// would add if they resolved now (CR 106.7), and how much in all;
    /// what they ask of other lands is added to `asks`.
    fn could_add(
        &self,
        effects: &[Effect],
        ctx: &EffectCtx,
        chosen: Kinds,
        asks: &mut Asks,
    ) -> (Kinds, u32) {
        effects.iter().fold((0, 0), |(kinds, n), e| {
            let (k, m) = self.effect_kinds(e, ctx, chosen, asks);
            if m == 0 {
                (kinds, n)
            } else {
                (kinds | k, n.saturating_add(m))
            }
        })
    }

    /// The amount `n` as a mana ability would add it now: `VARIES` for one
    /// its cost sets ("Remove X storage counters"; CR 106.7: whether the
    /// cost could be paid doesn't matter).
    fn could_amount(&self, n: Num, ctx: &EffectCtx) -> u32 {
        fn paid(c: &CountExpr) -> bool {
            match c {
                CountExpr::X | CountExpr::MovedStat { .. } | CountExpr::ThisWay(..) => true,
                CountExpr::Times(_, c) | CountExpr::Plus(_, c) => paid(c),
                CountExpr::Sum(a, b) => paid(a) || paid(b),
                _ => false,
            }
        }
        let of_cost = match n {
            Num::N(_) => false,
            Num::Count(i) => ctx
                .counts
                .or_else(|| self.objects.get(ctx.source).map(|o| o.def))
                .and_then(|d| self.pool.get(d).counts.get(usize::from(i)))
                .is_some_and(paid),
            _ => true,
        };
        if of_cost {
            VARIES
        } else {
            self.eval_num(n, ctx)
        }
    }

    /// The kinds of mana an effect of a mana ability of `ctx`'s source
    /// would add if it resolved now, and how much of it (CR 106.7), but for
    /// what it asks of other lands, whose kinds are added to `asks`. Every
    /// effect that adds mana (`EffectFacts::ADDS_MANA`) is named, and the
    /// holders are those of `Effect::adds_mana`.
    fn effect_kinds(
        &self,
        e: &Effect,
        ctx: &EffectCtx,
        chosen: Kinds,
        asks: &mut Asks,
    ) -> (Kinds, u32) {
        let (id, p) = (ctx.source, ctx.controller);
        let of = |m: Mana| {
            if m == Mana::Chosen {
                chosen
            } else {
                kinds_of(m)
            }
        };
        let one = |k: Kinds| (k, u32::from(k != 0));
        match e {
            Effect::AddMana(ms) => ms
                .iter()
                .map(|m| of(*m))
                .filter(|k| *k != 0)
                .fold((0, 0), |(kinds, n), k| (kinds | k, n + 1)),
            Effect::AddManaOneOf(ms) => one(ms.iter().fold(0, |k, m| k | of(*m))),
            // "that color equal to your devotion to that color" (Nykthos).
            Effect::AddManaTimes {
                mana: Mana::Any,
                count,
            } if self.is_devotion_chosen(*count, ctx) => {
                let mut kinds = 0;
                let mut most = 0;
                for c in Color::ALL {
                    let n = self.devotion(p, ColorSet::default().with(c));
                    if n > 0 {
                        kinds |= 1 << (c as u8);
                        most = n.max(most);
                    }
                }
                (kinds, most)
            }
            Effect::AddManaTimes { mana, count } => (of(*mana), self.could_amount(*count, ctx)),
            Effect::AddManaCombination { colors, count, .. }
            | Effect::AddManaOneOfTimes { colors, count } => {
                (color_kinds(*colors), self.could_amount(*count, ctx))
            }
            Effect::AddManaTwoColors(n) => (ANY_COLOR, u32::from(*n)),
            // What they would find now: the colors of the cards exiled
            // with it (Pit of Offerings), among permanents or cards in a
            // graveyard (Plaza of Heroes, The Grey Havens, Tarnation
            // Vista), of the permanent itself.
            Effect::AddManaExiledColors => one(color_kinds(self.exiled_colors(ctx))),
            Effect::AddManaEachExiledColor => {
                let k = color_kinds(self.exiled_colors(ctx));
                (k, k.count_ones())
            }
            Effect::AddManaColorAmong { .. } | Effect::AddManaSourceColor => {
                one(color_kinds(self.color_among_choices(e, p, id)))
            }
            Effect::AddManaColorsAmong(f) => {
                let k = color_kinds(self.colors_among(p, f, id));
                (k, k.count_ones())
            }
            Effect::AddManaLandCould {
                whose,
                basic,
                any_type,
                gate,
                times,
            } => {
                asks.push(Ask {
                    whose: *whose,
                    basic: *basic,
                    gate: *gate,
                    any_type: *any_type,
                });
                (0, u32::from((*times).max(1)))
            }
            // "Double the amount of each type of unspent mana you have."
            // (Doubling Cube): the types in the pool.
            Effect::DoublePool => (self.pool_kinds(p), self.unspent_mana(p)),
            // CR 903.4f: no commander, no mana. "That much mana of that
            // type" is of a tap for mana, which an ability resolving on
            // its own doesn't have (CR 106.7: "no type of mana can be
            // defined this way").
            Effect::AddManaCommander { .. }
            | Effect::AddManaProduced
            | Effect::AddManaProducedNamesakes => (0, 0),
            // "Add {U}. If you played a land this turn, add {B} instead."
            // (River of Tears): the branch that would happen now.
            Effect::Instead {
                cond: EffectCond::Static(i),
                base,
                alt,
            } => {
                let holds = self.condition_for(self.pool.condition(*i), p, id, None);
                self.could_add(if holds { alt } else { base }, ctx, chosen, asks)
            }
            // A check only the resolution can make: either.
            Effect::Instead { base, alt, .. } => {
                let first = self.could_add(base, ctx, chosen, asks);
                let other = self.could_add(alt, ctx, chosen, asks);
                (first.0 | other.0, first.1.max(other.1))
            }
            // CR 106.7: what the mana may be spent on doesn't matter, nor
            // which player gets it.
            Effect::SpendOnly { effects, .. }
            | Effect::SpendRider { effects, .. }
            | Effect::PlayerDoes { effects, .. } => self.could_add(effects, ctx, chosen, asks),
            e => {
                debug_assert!(!e.adds_mana(), "a mana effect with no kinds: {e:?}");
                (0, 0)
            }
        }
    }

    /// The types of unspent mana `p` has.
    fn pool_kinds(&self, p: PlayerId) -> Kinds {
        let pool = &self.player(p).mana_pool;
        let mut kinds = if pool.colorless > 0 { COLORLESS } else { 0 };
        for (c, n) in pool.colored.iter().enumerate() {
            if *n > 0 {
                kinds |= 1 << c;
            }
        }
        self.restricted_pool
            .iter()
            .filter(|u| u.player == p)
            .fold(kinds, |k, u| k | kinds_of(u.mana))
    }

    /// `ab` as an `AbilityMana`, if it is a mana ability whose costs the
    /// planner can pay (mana, {T}, sacrificing its source, life) and that
    /// may be activated now.
    #[allow(clippy::too_many_lines)] // one check per reason a mana ability can't be planned
    fn usable_mana_ability(
        &self,
        p: PlayerId,
        id: ObjId,
        a: AbilityId,
        ab: &ActivatedAbility,
        barred: Barred<'_>,
    ) -> Option<AbilityMana> {
        let cost = &ab.cost;
        // Mana only for some things, or with a rider on what it is spent on
        // (CR 106.6). One that is listed as a plain source isn't here too.
        let (effects, apart) = match ab.effects.as_slice() {
            [
                Effect::SpendOnly {
                    effects,
                    restriction,
                },
            ] => {
                if ab.plain_tap_restricted().is_some() || !self.pays_for(id, restriction, barred) {
                    return None;
                }
                (effects, true)
            }
            [Effect::SpendRider { effects, .. }] => (effects, true),
            _ => (&ab.effects, false),
        };
        // A multiplier's extra mana is restricted as well: not planned.
        if apart && cost.tap && self.mana_trigger_sources > 0 && self.mana_boosts(id).1 != 1 {
            return None;
        }
        if !ab.is_mana_ability()
            || (ab.from_hand && !(cost.exile_hand && self.objects[id].zone == crate::state::Zone::Hand))
            || ab.from_graveyard
            || ab.from_exile
            || ab.sorcery_speed
            || ab.keyword.is_some()
            || cost.discard_self
            || cost.exile_self
            || cost.exile_this
            || cost.crew > 0
            || cost
                .remove_counters
                .is_some_and(|(k, n)| self.objects[id].counters(k) < n)
            || cost.energy > 0
            // Arena of Glory's {R}{R} for {R} and its tap is never more mana
            // than its plain {R}: only its player can want the haste.
            || cost.exert
            || cost.discard_hand
            || cost.sacrifice_all.is_some()
            || cost.life_x
            || cost.discard > 0
            || cost.discard_x
            || cost.exile_cards.as_ref().is_some_and(|g| {
                g.x || self.exile_candidates(p, g, id).len() < g.n as usize
            })
            // CR 701.61a: foraging exiles cards or sacrifices a Food, which
            // paying for a spell doesn't do on the way.
            || cost.forage
            // Sacrificing several permanents isn't planned.
            || cost.sac_also.is_some()
            || cost.return_this
            || cost.energy_x
            // Likewise blighting, collecting evidence, beholding, and
            // revealing: costs with a choice the planner doesn't make.
            || cost.blight > 0
            || cost.process > 0
            || cost.remove_from_creature
            || cost.remove_time
            || cost.remove_among.is_some()
            || cost.evidence > 0
            || cost.behold.is_some()
            || cost.reveal_hand
            || !(matches!(cost.sacrifice, None | Some(SacCost::This))
                || (cost.taps_chosen() || cost.sacrifices_chosen()) && cost.sacrifice_any == 0)
            || cost.mana.has_x()
            // Yasharn, Implacable Earth: no life paid nor nonland
            // permanent sacrificed for a mana ability either.
            || (cost.sacrifice == Some(SacCost::This)
                && !self.may_sacrifice_for(id, crate::card::PaidFor::CastOrActivate))
            // CR 119.8: nor any by a player whose life total can't change
            // (Platinum Emperion).
            || (cost.life > 0
                && self.payable_ability_life(p, ab)
                    < i32::try_from(cost.life).unwrap_or(i32::MAX))
        {
            return None;
        }
        if let Some((k, _)) = cost.put_counters
            && self.counters_denied(id, k)
        {
            return None;
        }
        let req = self.activation_mana(id, ab, p);
        // A hybrid symbol in the ability's cost ("{U/B}, {T}: Add {U}{U},
        // {U}{B}, or {B}{B}", the filter lands) is matched to mana of
        // either color; the other kinds of symbol aren't planned.
        let plain_or_hybrid = req.two_hybrid == [0; 5]
            && req.two_hybrid_life == [0; 5]
            && req.any_phyrexian == 0
            && req.phyrexian == [0; 5]
            && req.hybrid_phyrexian == [0; 10]
            && req.snow == 0;
        // Never "only as a sorcery" (left out above): the time isn't asked.
        if !plain_or_hybrid || !self.activation_permitted(p, id, a, ab, false) {
            return None;
        }
        // "You may activate each of those abilities only once each turn."
        // (Locus of Enlightenment): a crafted mana ability too.
        let once = self.granted_once_sources > 0 && self.once_granted(id, a);
        // How many uses are left, over every instance of it (CR 113.2c).
        let used = if once || ab.per_turn > 0 {
            let each = if once { 1 } else { usize::from(ab.per_turn) };
            let n = self
                .activated_once
                .iter()
                .filter(|x| **x == (id, a))
                .count()
                .saturating_sub(self.lapsed_uses(id, a, false));
            let left = (each * self.ability_instances(id, a)).saturating_sub(n);
            if left == 0 {
                return None;
            }
            u8::try_from(left).unwrap_or(MAX_TIMES)
        } else {
            MAX_TIMES
        };
        let sac = cost.sacrifice == Some(SacCost::This);
        let counters = cost.remove_counters.is_some() || cost.put_counters.is_some();
        let times = if cost.tap || sac || ab.once_ever || counters {
            1
        } else {
            used.min(MAX_TIMES)
        };
        // Each activation exiles its own cards.
        let times = match &cost.exile_cards {
            Some(g) if g.n > 0 => {
                let have = self.exile_candidates(p, g, id).len() / g.n as usize;
                times.min(u8::try_from(have).unwrap_or(u8::MAX))
            }
            _ => times,
        };
        let (mut out, mut tie, rest) = self.mana_made(p, id, a, effects)?;
        // "If a land is tapped for two or more mana, it produces {C}
        // instead" (Damping Sphere): one {C}, before any multiplier.
        if cost.tap && amount(&out) >= 2 && self.mana_trigger_sources > 0 && self.mana_damped(id) {
            out = smallvec::smallvec![Run {
                kinds: COLORLESS,
                n: 1,
                snow: false,
            }];
            tie = Tie::Free;
        }
        // "it produces {B} instead of any other type" (Infernal Darkness).
        if cost.tap
            && self.mana_trigger_sources > 0
            && let Some((kinds, one)) = self.mana_shift(id)
        {
            let n = if one { 1 } else { amount(&out) };
            out = smallvec::smallvec![Run {
                kinds,
                n,
                snow: false
            }];
            tie = if kinds.is_power_of_two() || n < 2 {
                Tie::Free
            } else {
                Tie::Same
            };
        }
        // CR 605.1b: tapping it for mana triggers mana abilities that add
        // to what it makes.
        let own = out.len();
        let mut boosted = false;
        let mut ask_from = None;
        if cost.tap
            && self.mana_trigger_sources > 0
            && let Some((extra, extra_tie)) = self.boost_outs(p, id, &out)
        {
            // One mana and more of the kind chosen for it are tied; more
            // than one can't be planned so.
            if tie != Tie::Free || (extra_tie != Tie::Free && amount(&out) != 1) {
                return None;
            }
            tie = extra_tie;
            if out.iter().fold(0, |k, m| k | m.kinds).count_ones() > 1 {
                ask_from = u8::try_from(out.len()).ok();
            }
            out.extend(extra);
            boosted = true;
        }
        let weight = 1
            + if sac || cost.exile_hand { 4 } else { 0 }
            + 3 * req.total()
            + 2 * cost.life
            + u32::from(!cost.tap && !sac && req.total() == 0)
            + 2 * u32::from(rest || counters || cost.exile_cards.is_some())
            + u32::from(cost.taps_chosen())
            + if cost.sacrifices_chosen() { 12 } else { 0 };
        Some(AbilityMana {
            id,
            ability: a,
            cost: req,
            life: cost.life,
            tap: cost.tap,
            sac,
            after_tap: sac && !cost.tap && !self.sacrifices_for_mana(id),
            per_turn: ab.per_turn > 0 || ab.counted || once,
            once_ever: ab.once_ever,
            remove: cost.remove_counters,
            put: cost.put_counters,
            rest,
            exile: cost.exile_cards.is_some(),
            also: 0,
            may_tap: SmallVec::new(),
            gives_up: cost.sacrifices_chosen(),
            apart,
            whole: SmallVec::new(),
            times,
            out,
            tie,
            boosted,
            own,
            ask_from,
            weight,
        })
    }

    /// The mana these effects add, as `apply_effect` would (by the kinds
    /// each may be), how the mana relates, and whether the
    /// effects do more than add mana (applied after, see `rest_ok`);
    /// `None` if they add none, mix ties, or do something payment can't
    /// do on the way.
    fn mana_made(
        &self,
        p: PlayerId,
        id: ObjId,
        ability: AbilityId,
        effects: &[Effect],
    ) -> Option<(Outs, Tie, bool)> {
        let ctx = EffectCtx {
            lent: self.lent(id, ability),
            ..EffectCtx::new(id, p)
        };
        let mut made = Made {
            out: Outs::new(),
            tie: Tie::Free,
            rest: false,
        };
        self.mana_made_into(&ctx, effects, &mut made)?;
        if made.out.is_empty() {
            return None;
        }
        Some((made.out, made.tie, made.rest))
    }

    #[allow(clippy::too_many_lines)] // one arm per way to add mana
    fn mana_made_into(&self, ctx: &EffectCtx, effects: &[Effect], made: &mut Made) -> Option<()> {
        let id = ctx.source;
        let chosen = self.chosen_color_of(ctx).map_or(0, |c| 1 << (c as u8));
        let set_tie = |t: Tie, tie: &mut Tie| {
            if t == Tie::Free || *tie == t {
                return true;
            }
            let ok = *tie == Tie::Free;
            *tie = t;
            ok
        };
        for e in effects {
            match e {
                Effect::AddMana(mana) => {
                    for m in mana {
                        let k = if *m == Mana::Chosen {
                            chosen
                        } else {
                            kinds_of(*m)
                        };
                        if k != 0 {
                            add_run(&mut made.out, k, 1);
                        }
                    }
                }
                Effect::AddManaOneOf(mana) => {
                    // As `apply_effect`: a choice among colors, else the
                    // first.
                    let colors: SmallVec<[Kinds; 4]> = mana
                        .iter()
                        .filter_map(|m| match m {
                            Mana::Colored(c) => Some(1 << (*c as u8)),
                            Mana::Chosen if chosen != 0 => Some(chosen),
                            _ => None,
                        })
                        .collect();
                    if colors.len() == mana.len() && !colors.is_empty() {
                        add_run(&mut made.out, colors.iter().fold(0, |a, b| a | b), 1);
                    } else {
                        let k = mana.first().map_or(COLORLESS, |m| kinds_of(*m));
                        add_run(&mut made.out, k, 1);
                    }
                }
                // "Choose a color. Add an amount of mana of that color
                // equal to your devotion to that color." (Nykthos): payment
                // foresees the color (or colors) with the most.
                Effect::AddManaTimes {
                    mana: Mana::Any,
                    count,
                } if self.is_devotion_chosen(*count, ctx) => {
                    let mut best = (0u32, 0 as Kinds);
                    for c in crate::mana::Color::ALL {
                        let d =
                            self.devotion(ctx.controller, crate::mana::ColorSet::default().with(c));
                        if d > best.0 {
                            best = (d, 1 << (c as u8));
                        } else if d == best.0 && d > 0 {
                            best.1 |= 1 << (c as u8);
                        }
                    }
                    let n = best.0;
                    if n == 0 {
                        continue;
                    }
                    if n > 1 && best.1.count_ones() > 1 && !set_tie(Tie::Same, &mut made.tie) {
                        return None;
                    }
                    add_run(&mut made.out, best.1, n);
                }
                Effect::AddManaTimes { mana, count } => {
                    let n = self.eval_num(*count, ctx);
                    let k = match *mana {
                        Mana::Chosen => chosen,
                        m => kinds_of(m),
                    };
                    if n == 0 || k == 0 {
                        continue;
                    }
                    if k == ANY_COLOR && n > 1 && !set_tie(Tie::Same, &mut made.tie) {
                        return None;
                    }
                    add_run(&mut made.out, k, n);
                }
                Effect::AddManaCombination {
                    count,
                    colors,
                    different,
                } => {
                    let k = color_kinds(*colors);
                    let count = self.eval_num(*count, ctx);
                    let n = if *different {
                        count.min(colors.count())
                    } else {
                        count
                    };
                    if *different && n > 1 && !set_tie(Tie::Different, &mut made.tie) {
                        return None;
                    }
                    add_run(&mut made.out, k, n);
                }
                Effect::AddManaLandCould {
                    whose,
                    basic,
                    any_type,
                    gate,
                    times,
                } => {
                    let mut k = self.lands_could_produce(ctx.controller, *whose, *basic, *gate);
                    // "any type": colorless is a type too (CR 106.1b), a
                    // choice beside the colors; "any color": colors only.
                    if !*any_type {
                        k &= ANY_COLOR;
                    }
                    let n = u32::from((*times).max(1));
                    if k != 0 {
                        // "three mana of that type": one kind for all.
                        if n > 1 && k.count_ones() > 1 && !set_tie(Tie::Same, &mut made.tie) {
                            return None;
                        }
                        add_run(&mut made.out, k, n);
                    }
                }
                // CR 903.4f: no commander, no mana.
                Effect::AddManaCommander { .. } => {}
                Effect::AddManaOneOfTimes { colors, count } => {
                    let n = self.eval_num(*count, ctx);
                    let k = color_kinds(*colors);
                    if n == 0 || k == 0 {
                        continue;
                    }
                    if n > 1 && k.count_ones() > 1 && !set_tie(Tie::Same, &mut made.tie) {
                        return None;
                    }
                    add_run(&mut made.out, k, n);
                }
                Effect::AddManaColorsAmong(f) => {
                    for c in self.colors_among(ctx.controller, f, id).iter() {
                        add_run(&mut made.out, 1 << (c as u8), 1);
                    }
                }
                Effect::AddManaEachExiledColor => {
                    for c in self.exiled_colors(ctx).iter() {
                        add_run(&mut made.out, 1 << (c as u8), 1);
                    }
                }
                // "one mana of any color among legendary creatures and
                // planeswalkers you control".
                Effect::AddManaColorAmong { .. } | Effect::AddManaSourceColor => {
                    let k = color_kinds(self.color_among_choices(e, ctx.controller, id));
                    if k != 0 {
                        add_run(&mut made.out, k, 1);
                    }
                }
                // "one mana of any of the exiled cards' colors".
                Effect::AddManaExiledColors => {
                    let k = color_kinds(self.exiled_colors(ctx));
                    if k != 0 {
                        add_run(&mut made.out, k, 1);
                    }
                }
                // "Add {C}. If you control an Urza's Mine and an Urza's
                // Power-Plant, add {C}{C} instead." (CR 608.2c): the branch
                // that would happen now.
                Effect::Instead {
                    cond: EffectCond::Static(i),
                    base,
                    alt,
                } if e.adds_mana() => {
                    let c = self.pool.condition(*i);
                    let branch = if self.condition_for(c, ctx.controller, id, None) {
                        alt
                    } else {
                        base
                    };
                    self.mana_made_into(ctx, branch, made)?;
                }
                e if rest_ok(e) => made.rest = true,
                _ => return None,
            }
        }
        Some(())
    }
    /// A payment of `req` from `sources`, `pool`, and `p`'s activated mana
    /// abilities (but for `barred`'s); see the module comment. `None`
    /// when there are no such abilities, so that it never disagrees with
    /// the plain plan on boards without them.
    #[cold]
    #[inline(never)]
    pub(super) fn ability_plan(
        &self,
        p: PlayerId,
        sources: &[(ObjId, Mana)],
        pool: &ManaPool,
        req: &ManaRequirement,
        life: i32,
        barred: Barred<'_>,
    ) -> Option<AbilityPlan> {
        let mut abilities = self.ability_mana(p, barred);
        if self.mana_trigger_sources > 0 && self.restricted_mana_sources > 0 {
            self.restricted_taps(p, sources, barred, &mut abilities);
        }
        let mut base = self.mana_sources(p);
        // "Spend only mana produced by creatures to cast this spell."
        if let Some(from) = barred.only {
            let whose: Sources = abilities.iter().map(|a| (a.id, Mana::Colorless)).collect();
            let whose = self.sources_only_from(p, from, &whose);
            abilities.retain(|a| whose.iter().any(|(id, _)| *id == a.id));
            base = self.sources_only_from(p, from, &base);
            // What a triggered mana ability adds (Wild Growth), another
            // permanent makes: it resolves as the land is tapped.
            for a in abilities.iter_mut().filter(|a| a.boosted) {
                a.out.truncate(a.own);
                a.boosted = false;
                a.ask_from = None;
            }
        }
        // Those tapped for the rest of the cost (CR 601.2h: "tap four
        // untapped artifacts, creatures, and/or lands") don't tap for mana.
        let taps = self.taps_for_cost(barred);
        if taps {
            abilities.retain(|a| !((a.tap || a.sac) && self.to_tap(a.id, barred)));
        }
        if abilities.is_empty() {
            return None;
        }
        if taps {
            base.retain(|(id, _)| !self.to_tap(*id, barred));
        }
        // `{S}` (CR 107.4h): which of the mana snow sources make.
        let mut snow: SmallVec<[ObjId; 8]> = SmallVec::new();
        if req.asks_snow() {
            for (id, _) in &base {
                if !snow.contains(id) && self.is_snow(*id) {
                    snow.push(*id);
                }
            }
        }
        for a in &mut abilities {
            let own = req.asks_snow() && self.is_snow(a.id);
            let from = a.own;
            for (i, r) in a.out.iter_mut().enumerate() {
                r.snow = if i < from {
                    own
                } else {
                    r.snow && req.asks_snow()
                };
            }
        }
        // Restricted mana in the pool isn't offered here: an ability's own
        // cost might be paid with it, which its restriction may not allow
        // (CR 106.6).
        if !self.restricted_pool.is_empty() {
            let plain: Sources = sources
                .iter()
                .copied()
                .filter(|(id, _)| super::casting::pool_unit_index(*id).is_none())
                .collect();
            return plan_with_abilities(&plain, &base, &snow, pool, req, life, &abilities);
        }
        plan_with_abilities(sources, &base, &snow, pool, req, life, &abilities)
    }

    /// `plan`, a payment of `req` that taps each of its permanents for one
    /// mana, paid instead with fewer of the same permanents, counting the
    /// mana triggered mana abilities and multipliers add (four Mountains
    /// under Mana Flare make eight mana: two pay {3}{R}). `sources` is
    /// what `plan` was made from. `None` if it takes them all.
    #[cold]
    #[inline(never)]
    pub(super) fn fewer_taps(
        &self,
        p: PlayerId,
        plan: &[(ObjId, Mana)],
        sources: &[(ObjId, Mana)],
        req: &ManaRequirement,
    ) -> Option<AbilityPlan> {
        let mut boosted = Vec::new();
        self.boosted_taps(p, Barred::default(), &mut boosted);
        // One whose extra mana depends on the kind it is tapped for is
        // listed once for each (`one_kind_boosts`): counted as one mana.
        let ids: SmallVec<[ObjId; 8]> = boosted.iter().map(|a| a.id).collect();
        boosted.retain(|a| {
            plan.iter().any(|(id, _)| *id == a.id)
                && ids.iter().filter(|i| **i == a.id).count() == 1
        });
        if boosted.is_empty() {
            return None;
        }
        // The last tapped (those with other uses, those sacrificed) are
        // the first spared.
        boosted.sort_by_key(|a| plan.iter().position(|(id, _)| *id == a.id));
        let mut rest: Sources = sources
            .iter()
            .copied()
            .filter(|(id, _)| {
                plan.iter().any(|(t, _)| t == id) && boosted.iter().all(|a| a.id != *id)
            })
            .collect();
        let pool = &self.player(p).mana_pool;
        let mut acts: SmallVec<[&AbilityMana; 4]> = boosted.iter().collect();
        // Permanents making one mana are spared before those making more.
        while let Some((last, _)) = rest.last().copied() {
            let fewer: Sources = rest.iter().copied().filter(|(id, _)| *id != last).collect();
            let units = plain_units(&fewer, &fewer, &[]);
            if match_payment(&units, pool, req, 0, &acts, false).is_none() {
                break;
            }
            rest = fewer;
        }
        let units = plain_units(&rest, &rest, &[]);
        acts.sort_by_key(|a| a.sac);
        let best = fewest(&units, pool, req, 0, acts)?;
        (best.taps.len() + best.acts.len() < plan.len()).then_some(best)
    }
}

/// A unit of mana the matching may assign: from the pool, a plain
/// source, or an activation's output.
#[derive(Copy, Clone, Debug)]
struct Unit {
    kinds: Kinds,
    /// The kinds it may be when spent on an ability's cost (plain
    /// sources: only their own mana, not convoke or delve help; 0 for an
    /// activation's output, unless outputs may pay the costs of later
    /// activations).
    cost_kinds: Kinds,
    /// A snow source's mana (CR 107.4h).
    snow: bool,
    from: From,
}

#[derive(Copy, Clone, Debug)]
enum From {
    Pool,
    /// Index into the plain units.
    Plain(usize),
    /// Activation, the run of its output.
    Out(usize, usize),
}

/// A symbol to pay: one kind (or any, for generic), for the cost being
/// paid (`None`) or an activation's cost.
#[derive(Copy, Clone, Debug)]
struct Sym {
    need: Option<Kinds>,
    /// `{S}`: only a snow source's mana.
    snow: bool,
    act: Option<usize>,
}

struct Plain {
    id: ObjId,
    kinds: Kinds,
    cost_kinds: Kinds,
    snow: bool,
    first: Mana,
}

/// Abilities of the same definition making the same mana, merged so that
/// combinations count activations instead of choosing objects.
struct Kind<'a> {
    rep: &'a AbilityMana,
    members: SmallVec<[&'a AbilityMana; 4]>,
    cap: u8,
}

/// `sources` as units the matching assigns, one for each permanent;
/// `base` is what each makes by its own mana abilities.
fn plain_units(
    sources: &[(ObjId, Mana)],
    base: &[(ObjId, Mana)],
    snow: &[ObjId],
) -> SmallVec<[Plain; 16]> {
    let mut plain: SmallVec<[Plain; 16]> = SmallVec::new();
    for (id, m) in sources {
        match plain.iter_mut().find(|u| u.id == *id) {
            Some(u) => u.kinds |= kinds_of(*m),
            None => plain.push(Plain {
                id: *id,
                kinds: kinds_of(*m),
                cost_kinds: 0,
                snow: snow.contains(id),
                first: *m,
            }),
        }
    }
    for (id, m) in base {
        if let Some(u) = plain.iter_mut().find(|u| u.id == *id) {
            u.cost_kinds |= kinds_of(*m);
        }
    }
    plain
}

/// A payment that starts from every activation that costs no mana and no
/// life (each permanent used once), then gives up those it can do without,
/// the dearest first. For boards with more activations than the
/// combinations cover: ten Mountains under Mana Flare beside other
/// sources of several mana.
#[cold]
fn every_activation(
    plain: &[Plain],
    pool: &ManaPool,
    expansions: &[(ManaRequirement, u32)],
    life: i32,
    abilities: &[AbilityMana],
) -> Option<AbilityPlan> {
    let mut order: Vec<&AbilityMana> = abilities
        .iter()
        .filter(|a| a.cost.total() == 0 && a.life == 0 && a.times > 0)
        .collect();
    order.sort_by_key(|a| (std::cmp::Reverse(amount(&a.out)), a.weight));
    let mut acts: SmallVec<[&AbilityMana; 4]> = SmallVec::new();
    for a in order {
        if acts.iter().any(|b| b.id == a.id) {
            continue;
        }
        for _ in 0..a.times {
            acts.push(a);
        }
    }
    acts.sort_by_key(|a| (a.sac, a.weight));
    expansions.iter().find_map(|(r, l)| {
        if i64::from(*l) > i64::from(life) {
            return None;
        }
        fewest(plain, pool, r, *l, acts.clone())
    })
}

/// The payment `acts` and `plain` make, less every activation it can do
/// without, the last first; `None` if all of them don't pay.
fn fewest(
    plain: &[Plain],
    pool: &ManaPool,
    req: &ManaRequirement,
    life: u32,
    mut acts: SmallVec<[&AbilityMana; 4]>,
) -> Option<AbilityPlan> {
    let mut best = match_payment(plain, pool, req, life, &acts, false)?;
    for i in (0..acts.len()).rev() {
        let gone = acts.remove(i);
        match match_payment(plain, pool, req, life, &acts, false) {
            Some(found) => best = found,
            None => acts.insert(i, gone),
        }
    }
    Some(best)
}

#[allow(clippy::too_many_lines)] // setup, bound, combinations, search
fn plan_with_abilities(
    sources: &[(ObjId, Mana)],
    base: &[(ObjId, Mana)],
    snow: &[ObjId],
    pool: &ManaPool,
    req: &ManaRequirement,
    life: i32,
    abilities: &[AbilityMana],
) -> Option<AbilityPlan> {
    let plain = plain_units(sources, base, snow);
    let mut kinds: Vec<Kind> = Vec::new();
    for a in abilities {
        match kinds.iter_mut().find(|k| {
            k.rep.ability == a.ability
                && k.rep.out == a.out
                && k.rep.times == a.times
                && k.rep.tap == a.tap
        }) {
            Some(k) => {
                k.members.push(a);
                k.cap = k.cap.saturating_add(a.times);
            }
            None => kinds.push(Kind {
                rep: a,
                members: smallvec::smallvec![a],
                cap: a.times,
            }),
        }
    }
    kinds.sort_by_key(|k| k.rep.weight);
    // Not enough mana even with every activation's net gain.
    let need = req.colored.iter().sum::<u32>()
        + req.colorless
        + req.generic
        + req.snow
        + req.hybrid.iter().map(|n| u32::from(*n)).sum::<u32>()
        + req.two_hybrid.iter().map(|n| u32::from(*n)).sum::<u32>();
    let need = need.saturating_sub(req.symbols_less() + req.life_off_count());
    let gain: usize = kinds
        .iter()
        .map(|k| {
            let net = amount(&k.rep.out).saturating_sub(k.rep.cost.total());
            usize::from(k.cap) * net as usize
        })
        .sum();
    if (pool.total() as usize) + plain.len() + gain < need as usize {
        return None;
    }
    let mut cut = kinds.len() > MAX_KINDS;
    kinds.truncate(MAX_KINDS);
    for k in &mut kinds {
        cut |= k.cap > MAX_OF_KIND;
        k.cap = k.cap.min(MAX_OF_KIND);
    }
    // Combinations of activation counts, cheapest first.
    let mut product: usize = kinds.iter().map(|k| usize::from(k.cap) + 1).product();
    while product > MAX_COMBOS {
        let Some(k) = kinds.iter_mut().filter(|k| k.cap > 1).max_by_key(|k| k.cap) else {
            break;
        };
        product = product / (usize::from(k.cap) + 1) * usize::from(k.cap);
        k.cap -= 1;
        cut = true;
    }
    let mut combos: Vec<SmallVec<[u8; 8]>> = vec![SmallVec::new()];
    for k in &kinds {
        let mut next = Vec::with_capacity(combos.len() * (usize::from(k.cap) + 1));
        for c in &combos {
            for n in 0..=k.cap {
                let mut c = c.clone();
                c.push(n);
                next.push(c);
            }
        }
        combos = next;
        if combos.len() > MAX_COMBOS {
            combos.truncate(MAX_COMBOS);
        }
    }
    let weight = |c: &SmallVec<[u8; 8]>| -> (u32, u32) {
        let w = c
            .iter()
            .zip(&kinds)
            .map(|(n, k)| u32::from(*n) * k.rep.weight)
            .sum();
        (w, c.iter().map(|n| u32::from(*n)).sum())
    };
    combos.sort_by_key(weight);
    let expansions = req.expansions();
    for combo in &combos {
        let Some(acts) = acts_of(combo, &kinds) else {
            continue;
        };
        let ability_life: u32 = acts.iter().map(|a| a.life).sum();
        for (r, l) in &expansions {
            if i64::from(*l) + i64::from(ability_life) > i64::from(life) {
                continue;
            }
            if let Some(plan) = match_payment(&plain, pool, r, *l, &acts, false) {
                return Some(plan);
            }
        }
    }
    // Nothing without it, and nothing with every activation where the
    // combinations left some out: one activation's mana may pay for another
    // activated after it (CR 605.3a), a Signet's or a filter land's for
    // the next one.
    if cut && let Some(plan) = every_activation(&plain, pool, &expansions, life, abilities) {
        return Some(plan);
    }
    if kinds.iter().all(|k| k.rep.cost.total() == 0) {
        return None;
    }
    for combo in &combos {
        let Some(acts) = acts_of(combo, &kinds) else {
            continue;
        };
        if acts.len() < 2 || acts.iter().all(|a| a.cost.total() == 0) {
            continue;
        }
        let ability_life: u32 = acts.iter().map(|a| a.life).sum();
        for (r, l) in &expansions {
            if i64::from(*l) + i64::from(ability_life) > i64::from(life) {
                continue;
            }
            for order in orders(&acts) {
                if let Some(plan) = match_payment(&plain, pool, r, *l, &order, true) {
                    return Some(plan);
                }
            }
        }
    }
    None
}

/// The activations a combination of counts (one for each of `kinds`)
/// makes, each on an object; `None` if one would be tapped or sacrificed
/// twice. Those that sacrifice their source come last, so that it can be
/// tapped for mana first.
fn acts_of<'a>(combo: &[u8], kinds: &[Kind<'a>]) -> Option<SmallVec<[&'a AbilityMana; 4]>> {
    let mut acts: SmallVec<[&AbilityMana; 4]> = SmallVec::new();
    for (n, k) in combo.iter().zip(kinds) {
        let mut left = *n;
        for m in &k.members {
            let t = left.min(m.times);
            for _ in 0..t {
                acts.push(m);
            }
            left -= t;
            if left == 0 {
                break;
            }
        }
    }
    // One permanent may be tapped by one ability and then sacrificed by
    // another (CR 605.3a), if the first does no more than add its mana.
    let tap_then_sac = |a: &AbilityMana, b: &AbilityMana| {
        a.tap && !a.sac && !a.rest && a.remove.is_none() && a.put.is_none() && b.sac && !b.tap
    };
    let clash = acts.iter().enumerate().any(|(i, a)| {
        acts[i + 1..].iter().any(|b| {
            a.id == b.id
                && (a.tap || a.sac || b.tap || b.sac)
                && !tap_then_sac(a, b)
                && !tap_then_sac(b, a)
        })
    });
    if clash {
        return None;
    }
    acts.sort_by_key(|a| (a.gives_up, a.sac));
    Some(acts)
}

/// The orders worth trying for activations that may pay for later ones:
/// those of the same ability (next to each other in `acts`) keep theirs.
/// Every order of up to three abilities, else as given and reversed, but
/// for those that would sacrifice a permanent before tapping it.
fn orders<'a>(acts: &[&'a AbilityMana]) -> SmallVec<[SmallVec<[&'a AbilityMana; 4]>; 6]> {
    let groups: SmallVec<[&[&AbilityMana]; 4]> = acts
        .chunk_by(|a, b| a.ability == b.ability && a.out == b.out)
        .collect();
    let perms: &[&[usize]] = match groups.len() {
        0 | 1 => &[&[0]],
        2 => &[&[0, 1], &[1, 0]],
        3 => &[
            &[0, 1, 2],
            &[0, 2, 1],
            &[1, 0, 2],
            &[1, 2, 0],
            &[2, 0, 1],
            &[2, 1, 0],
        ],
        _ => {
            return [
                acts.iter().copied().collect(),
                acts.iter().rev().copied().collect(),
            ]
            .into_iter()
            .filter(sacrificed_last)
            .collect();
        }
    };
    perms
        .iter()
        .map(|perm| {
            perm.iter()
                .flat_map(|g| groups[*g].iter().copied())
                .collect()
        })
        .filter(sacrificed_last)
        .collect()
}

/// No activation follows one that sacrificed its source.
fn sacrificed_last(acts: &SmallVec<[&AbilityMana; 4]>) -> bool {
    acts.iter()
        .enumerate()
        .all(|(i, a)| !a.sac || acts[i + 1..].iter().all(|b| b.id != a.id))
}

/// `out`, each mana of `kinds`.
fn all_of(out: &[Run], kinds: Kinds) -> Outs {
    out.iter().map(|r| Run { kinds, ..*r }).collect()
}

/// Try the choices of color for the activations that tie their mana
/// together, then match.
fn match_payment(
    plain: &[Plain],
    pool: &ManaPool,
    req: &ManaRequirement,
    life: u32,
    acts: &[&AbilityMana],
    feed: bool,
) -> Option<AbilityPlan> {
    // The colors the cost asks for, most wanted first.
    let mut wanted: SmallVec<[Color; 5]> = Color::ALL
        .into_iter()
        .filter(|c| req.colored[*c as usize] > 0)
        .collect();
    wanted.sort_by_key(|c| std::cmp::Reverse(req.colored[*c as usize]));
    // Then those the activations' costs ask for, if they may be paid so.
    if feed {
        for c in Color::ALL {
            let asked = acts.iter().any(|a| {
                a.cost.colored[c as usize] > 0
                    || crate::mana::HYBRID_PAIRS
                        .iter()
                        .zip(a.cost.hybrid)
                        .any(|((x, y), n)| n > 0 && (*x == c || *y == c))
            });
            if asked && !wanted.contains(&c) {
                wanted.push(c);
            }
        }
    }
    // Per activation, the candidate assignments of its outputs.
    let mut choices: SmallVec<[SmallVec<[Outs; 5]>; 4]> = SmallVec::new();
    for a in acts {
        let mut opts: SmallVec<[Outs; 5]> = SmallVec::new();
        match a.tie {
            Tie::Free => opts.push(a.out.clone()),
            Tie::Same => {
                let k = a.out.iter().fold(ANY_COLOR, |x, y| x & y.kinds);
                for c in wanted.iter().filter(|c| k & (1 << (**c as u8)) != 0) {
                    opts.push(all_of(&a.out, 1 << (*c as u8)));
                }
                if opts.is_empty() {
                    // Only generic to pay: any of its colors will do.
                    let one = k & k.wrapping_neg();
                    opts.push(all_of(&a.out, one));
                }
            }
            Tie::Different => {
                let k = a.out.iter().fold(ANY_COLOR, |x, y| x & y.kinds);
                let mut order: SmallVec<[Color; 5]> = wanted
                    .iter()
                    .copied()
                    .filter(|c| k & (1 << (*c as u8)) != 0)
                    .collect();
                for c in Color::ALL {
                    if k & (1 << (c as u8)) != 0 && !order.contains(&c) {
                        order.push(c);
                    }
                }
                opts.push(
                    order
                        .iter()
                        .take(amount(&a.out) as usize)
                        .map(|c| Run {
                            kinds: 1 << (*c as u8),
                            n: 1,
                            snow: a.out.iter().all(|r| r.snow),
                        })
                        .collect(),
                );
            }
        }
        choices.push(opts);
    }
    let mut pick: SmallVec<[usize; 4]> = smallvec::smallvec![0; acts.len()];
    loop {
        let outs: SmallVec<[&[Run]; 4]> = choices
            .iter()
            .zip(&pick)
            .map(|(o, i)| o[*i].as_slice())
            .collect();
        if let Some(plan) = matching(plain, pool, req, life, acts, &outs, feed) {
            return Some(plan);
        }
        // Next assignment (odometer).
        let mut i = 0;
        loop {
            if i == pick.len() {
                return None;
            }
            pick[i] += 1;
            if pick[i] < choices[i].len() {
                break;
            }
            pick[i] = 0;
            i += 1;
        }
    }
}

/// The permanents each of `acts` taps for its cost besides its source
/// (`AbilityMana::may_tap`), none of them used twice; nothing if none of
/// them taps any. `None` if there aren't enough.
fn also_tapped(acts: &[&AbilityMana]) -> Option<SmallVec<[SmallVec<[ObjId; 3]>; 4]>> {
    let mut out: SmallVec<[SmallVec<[ObjId; 3]>; 4]> = SmallVec::new();
    if acts.iter().all(|a| a.also == 0) {
        return Some(out);
    }
    let mut used: SmallVec<[ObjId; 8]> = acts
        .iter()
        .filter(|a| a.tap || a.sac)
        .map(|a| a.id)
        .collect();
    for a in acts {
        let picks: SmallVec<[ObjId; 3]> = a
            .may_tap
            .iter()
            .copied()
            .filter(|c| !used.contains(c))
            .take(usize::from(a.also))
            .collect();
        if picks.len() < usize::from(a.also) {
            return None;
        }
        used.extend(picks.iter().copied());
        out.push(picks);
    }
    Some(out)
}

/// Match every symbol of `req` and of the activations' costs to a unit
/// of mana (Kuhn's augmenting paths); build the plan if all are matched.
/// With `feed`, an activation's mana may pay the cost of a later one.
#[allow(clippy::too_many_lines)] // units, symbols, matching, plan
fn matching(
    plain: &[Plain],
    pool: &ManaPool,
    req: &ManaRequirement,
    life: u32,
    acts: &[&AbilityMana],
    outs: &[&[Run]],
    feed: bool,
) -> Option<AbilityPlan> {
    // The plain sources the activations use up, and those they sacrifice
    // only after they were tapped for mana (CR 605.3a), which can't be
    // tapped for convoke or the like later (CR 601.2h).
    let also = also_tapped(acts)?;
    let mut consumed: SmallVec<[ObjId; 4]> = SmallVec::new();
    let mut mana_only: SmallVec<[ObjId; 4]> = SmallVec::new();
    for (a, ids) in acts.iter().zip(&also) {
        for id in ids {
            if a.gives_up && !a.whole.contains(id) {
                mana_only.push(*id);
            } else {
                consumed.push(*id);
            }
        }
    }
    for a in acts {
        if a.after_tap {
            mana_only.push(a.id);
        } else if a.tap || a.sac {
            consumed.push(a.id);
        }
    }
    // Symbols: the activations' costs, then the cost being paid; specific
    // kinds before generic.
    let mut syms: SmallVec<[Sym; 16]> = SmallVec::new();
    let push = |r: &ManaRequirement, act: Option<usize>, syms: &mut SmallVec<[Sym; 16]>| {
        for c in Color::ALL {
            for _ in 0..r.colored[c as usize] {
                syms.push(Sym {
                    need: Some(1 << (c as u8)),
                    snow: false,
                    act,
                });
            }
        }
        for _ in 0..r.colorless {
            syms.push(Sym {
                need: Some(COLORLESS),
                snow: false,
                act,
            });
        }
        for (i, (a, b)) in crate::mana::HYBRID_PAIRS.iter().enumerate() {
            for _ in 0..r.hybrid[i] {
                syms.push(Sym {
                    need: Some((1 << (*a as u8)) | (1 << (*b as u8))),
                    snow: false,
                    act,
                });
            }
        }
    };
    for (i, a) in acts.iter().enumerate() {
        push(&a.cost, Some(i), &mut syms);
    }
    push(req, None, &mut syms);
    for _ in 0..req.snow {
        syms.push(Sym {
            need: None,
            snow: true,
            act: None,
        });
    }
    for (i, a) in acts.iter().enumerate() {
        for _ in 0..a.cost.generic {
            syms.push(Sym {
                need: None,
                snow: false,
                act: Some(i),
            });
        }
    }
    for _ in 0..req.generic {
        syms.push(Sym {
            need: None,
            snow: false,
            act: None,
        });
    }
    // Units: activations' mana first (it is made anyway), then the pool,
    // then plain sources in their canonical order. No more of an
    // activation's equal mana than there are symbols to pay.
    let mut units: SmallVec<[Unit; 24]> = SmallVec::new();
    for (ai, out) in outs.iter().enumerate() {
        for (k, run) in out.iter().enumerate() {
            for _ in 0..(run.n as usize).min(syms.len()) {
                units.push(Unit {
                    kinds: run.kinds,
                    cost_kinds: if feed
                        && !(k == 0 && acts[ai].ability == RESTRICTED_TAP)
                        && !(acts[ai].apart && k < acts[ai].own)
                    {
                        run.kinds
                    } else {
                        0
                    },
                    snow: run.snow,
                    from: From::Out(ai, k),
                });
            }
        }
    }
    for c in Color::ALL {
        for _ in 0..pool.colored[c as usize] {
            let k = 1 << (c as u8);
            units.push(Unit {
                kinds: k,
                cost_kinds: k,
                snow: false,
                from: From::Pool,
            });
        }
    }
    for _ in 0..pool.colorless {
        units.push(Unit {
            kinds: COLORLESS,
            cost_kinds: COLORLESS,
            snow: false,
            from: From::Pool,
        });
    }
    for (i, u) in plain.iter().enumerate() {
        if consumed.contains(&u.id) {
            continue;
        }
        units.push(Unit {
            kinds: if mana_only.contains(&u.id) {
                u.cost_kinds
            } else {
                u.kinds
            },
            cost_kinds: u.cost_kinds,
            snow: u.snow,
            from: From::Plain(i),
        });
    }
    if syms.len() > units.len() {
        return None;
    }
    let fits = |s: &Sym, u: &Unit| -> bool {
        if let (Some(act), From::Out(ai, _)) = (s.act, u.from)
            && ai >= act
        {
            return false;
        }
        if s.snow && !u.snow {
            return false;
        }
        let k = if s.act.is_some() {
            u.cost_kinds
        } else {
            u.kinds
        };
        match s.need {
            Some(n) => k & n != 0,
            None => k != 0,
        }
    };
    let mut owner: SmallVec<[Option<usize>; 24]> = smallvec::smallvec![None; units.len()];
    for s in 0..syms.len() {
        let mut seen: SmallVec<[bool; 24]> = smallvec::smallvec![false; units.len()];
        // Long chains of moves are slow: with many symbols, a free unit is
        // taken where there is one.
        if syms.len() > MANY_SYMS
            && let Some(u) =
                (0..units.len()).find(|u| owner[*u].is_none() && fits(&syms[s], &units[*u]))
        {
            owner[u] = Some(s);
            continue;
        }
        if !augment(s, &syms, &units, &fits, &mut seen, &mut owner) {
            return None;
        }
    }
    // The mana each matched unit makes.
    let made = |u: &Unit, s: &Sym| -> Mana {
        match s.need {
            Some(COLORLESS) => Mana::Colorless,
            // A hybrid symbol: the color the unit makes.
            Some(n) => {
                let k = if s.act.is_some() {
                    u.cost_kinds
                } else {
                    u.kinds
                };
                some_mana(if k & n != 0 { k & n } else { n })
            }
            None => match u.from {
                From::Plain(i) => super::casting::generic_mana(plain[i].first),
                _ => some_mana(u.kinds),
            },
        }
    };
    let mut taps = Sources::new();
    let mut plan_acts: SmallVec<[Activation; 4]> = acts
        .iter()
        .enumerate()
        .map(|(i, a)| Activation {
            id: a.id,
            ability: a.ability,
            spend: ManaPool::default(),
            life: a.life,
            tap: a.tap,
            sac: a.sac,
            per_turn: a.per_turn,
            once_ever: a.once_ever,
            remove: a.remove,
            put: a.put,
            rest: a.rest,
            exile: a.exile,
            also: also.get(i).cloned().unwrap_or_default(),
            gives_up: a.gives_up.then(|| a.may_tap.clone()),
            mana: SmallVec::new(),
            boosted: a.boosted,
            own: 0,
            apart: a.apart,
            spare: SmallVec::new(),
        })
        .collect();
    // The mana the plan spends of each activation's, by its run.
    let mut spent: SmallVec<[(usize, usize, Mana); 24]> = SmallVec::new();
    // The activations whose triggered abilities' mana the plan spends.
    let mut spent_boost: SmallVec<[bool; 4]> = smallvec::smallvec![false; plan_acts.len()];
    for (ui, u) in units.iter().enumerate() {
        let Some(si) = owner[ui] else {
            continue;
        };
        let s = &syms[si];
        let m = made(u, s);
        match u.from {
            From::Plain(i) => taps.push((plain[i].id, m)),
            From::Out(ai, k) => {
                spent.push((ai, k, m));
                if acts[ai].ask_from.is_some_and(|f| k >= usize::from(f)) {
                    spent_boost[ai] = true;
                }
            }
            From::Pool => {}
        }
        if let Some(ai) = s.act {
            plan_acts[ai].spend.add(m);
        }
    }
    // Restricted mana isn't left in the pool, to be spent on anything.
    let left = |(ai, a): (usize, &&AbilityMana)| {
        a.ability == RESTRICTED_TAP && !spent.iter().any(|(i, k, _)| (*i, *k) == (ai, 0))
    };
    if acts.iter().enumerate().any(left) {
        return None;
    }
    for (ai, act) in plan_acts.iter_mut().enumerate() {
        let mut runs = outs[ai].len();
        // Unspent, that mana is left to the triggered abilities, which ask
        // its kind as they resolve (`pay_with_abilities`).
        if let Some(f) = acts[ai].ask_from
            && !spent_boost[ai]
        {
            runs = usize::from(f);
            act.boosted = false;
        }
        for (k, run) in outs[ai].iter().enumerate().take(runs) {
            if k == acts[ai].own {
                act.own = act.mana.len();
            }
            let from = act.mana.len();
            let mut left = run.n;
            for (.., m) in spent.iter().filter(|(a, r, _)| (*a, *r) == (ai, k)) {
                left -= 1;
                match act.mana[from..].iter_mut().find(|(x, _)| x == m) {
                    Some((_, n)) => *n += 1,
                    None => act.mana.push((*m, 1)),
                }
            }
            if left > 0 {
                let m = some_mana(run.kinds);
                act.mana.push((m, left));
                if act.apart && k < acts[ai].own {
                    act.spare.push((m, left));
                }
            }
        }
        if runs <= acts[ai].own {
            act.own = act.mana.len();
        }
    }
    // Plain sources in their canonical order.
    taps.sort_by_key(|(id, _)| plain.iter().position(|p| p.id == *id));
    // `{S}` is generic mana to the pool, which the snow sources' mana is in.
    let mut req = *req;
    req.generic += std::mem::take(&mut req.snow);
    Some(AbilityPlan {
        taps,
        acts: plan_acts,
        req,
        life,
    })
}

fn augment(
    s: usize,
    syms: &[Sym],
    units: &[Unit],
    fits: &dyn Fn(&Sym, &Unit) -> bool,
    seen: &mut [bool],
    owner: &mut [Option<usize>],
) -> bool {
    for u in 0..units.len() {
        if seen[u] || !fits(&syms[s], &units[u]) {
            continue;
        }
        seen[u] = true;
        if owner[u].is_none_or(|t| augment(t, syms, units, fits, seen, owner)) {
            owner[u] = Some(s);
            return true;
        }
    }
    false
}
