//! What a spell costs (CR 601.2f), computed once for both the offer and
//! the payment: the offer describes the card it would cast where it is,
//! the payment the spell on the stack, and both read `cost_of`.

use super::{Barred, Sources, Spend, adjust_generic};
use crate::card::{AbilityDef, CardDef, Cost, Keyword, SacCost, TargetSpec};
use crate::ids::{ObjId, PlayerId};
use crate::mana::ManaRequirement;
use crate::state::{AltCast, CastInfo, GameState};

/// What a spell's total cost is computed from (CR 601.2f): the way it is
/// cast and what has been chosen so far. Built from the card for an offer
/// (`offer_basis`: nothing chosen yet) and from the spell on the stack
/// for payment (`spell_basis`).
#[derive(Clone, Copy)]
#[allow(clippy::struct_excessive_bools)] // one per fact payment reads
pub(in crate::engine) struct CostBasis<'a> {
    /// The caster.
    pub p: PlayerId,
    /// The card to be cast, or the spell being cast.
    pub id: ObjId,
    /// The spell's characteristics: the card's, or the face it is cast as.
    pub def: &'a CardDef,
    /// The alternative used (`AltCast`).
    pub alt: AltCast,
    /// Cast for its evoke cost (CR 702.74a).
    pub evoked: bool,
    /// Cast with flashback, or otherwise exiled as it leaves the stack.
    pub flashback: bool,
    /// Cast face down (CR 702.37c).
    pub face_down: bool,
    /// X (CR 107.3), 0 until chosen.
    pub x: u32,
    /// Paying the second of two additional costs (CR 601.2b).
    pub other: bool,
    /// The mode chosen; `None` before (no mode's cost is added).
    pub mode: Option<u8>,
    /// The optional costs chosen so far (kicker, buyback, offspring,
    /// replicate); none before the cast begins.
    pub cast: CastInfo,
    /// The spell is on the stack: its splices, targets, and entwine
    /// count.
    pub stack: bool,
    /// The targets a cost change that looks at them is judged by.
    pub targets: CostTargets<'a>,
    /// Generic mana the creature tapped for harmonize takes off, its
    /// power (CR 702.180a).
    pub less: u32,
    /// The permanent sacrificed for emerge or offering, which makes it
    /// cheaper (CR 702.119a, 702.48c), once known.
    pub given: Option<ObjId>,
    /// What the permission it is cast by adds (`CastRider`: "mana of any
    /// type can be spent to cast that spell").
    pub rider: crate::card::CastRider,
    /// What the spell would cost with one more choice made.
    pub weighed: Weighed,
}

/// The targets that cost changes looking at targets ("Spells you cast that
/// target a creature cost {2} less") are judged by. The total cost is
/// worked out once, with the targets chosen (CR 601.2f), but what a caster
/// can pay is asked before that.
#[derive(Clone, Copy)]
pub(in crate::engine) enum CostTargets<'a> {
    /// Not chosen yet: those the spell could have. A reduction counts if
    /// one could bring it (the targets are then held to what's payable,
    /// `target_payable`), an increase if every one would.
    Open,
    /// Those the spell on the stack has.
    Chosen,
    /// Those it has and `target` (`Target::none()` for one declined, or
    /// none), with the specs in `later` still to be chosen: a reduction
    /// they could bring counts. The first of those may be a variable group
    /// with `begun` targets already, `target` among them.
    Next {
        target: crate::state::Target,
        later: &'a [TargetSpec],
        begun: usize,
    },
}

/// A choice weighed for a spell being cast before it is made: its cost is
/// an additional cost, added before any reduction (CR 601.2f).
#[derive(Clone, Copy, Eq, PartialEq)]
pub(in crate::engine) enum Weighed {
    Nothing,
    /// This card spliced onto it too (CR 702.47a).
    Splice(crate::card::CardRef),
    /// One more target, for strive.
    Target,
    /// A permanent sacrificed for its offering (CR 702.48a).
    Offering,
    /// This instance of its replicate paid this many times (CR 702.56b).
    Replicate(u8, u32),
}

impl GameState {
    /// The basis of the spell `spell` as it is being cast, with X, the
    /// additional cost, and the mode fixed.
    pub(in crate::engine) fn spell_basis(
        &self,
        spell: ObjId,
        x: u32,
        other: bool,
        mode: u8,
    ) -> CostBasis<'_> {
        let o = &self.objects[spell];
        CostBasis {
            p: o.controller,
            id: spell,
            def: self.pool.get(o.def),
            alt: o.alt,
            evoked: o.cast.evoked(),
            flashback: o.cast.flashback(),
            face_down: self.pool.is_face_down(o.def),
            x,
            other,
            mode: Some(mode),
            cast: o.cast,
            stack: true,
            targets: CostTargets::Chosen,
            less: if o.alt.kept() == AltCast::Harmonize {
                self.harmonized
                    .iter()
                    .find(|(s, ..)| *s == spell)
                    .map_or(0, |h| h.2)
            } else {
                0
            } + self.hand_exile_less(spell),
            given: None,
            rider: match &self.exile_casts {
                Some(e) if e.riders => e
                    .rider_spells
                    .iter()
                    .find(|(s, _)| *s == spell)
                    .map_or_else(crate::card::CastRider::default, |r| r.1),
                _ => crate::card::CastRider::default(),
            },
            weighed: Weighed::Nothing,
        }
    }

    /// "This spell costs {2} less to cast for each card exiled this way"
    /// (`CardDef::hand_exile_less`): the generic mana the cards chosen so
    /// far take off.
    fn hand_exile_less(&self, spell: ObjId) -> u32 {
        if self.hand_exile_picks.is_empty() {
            return 0;
        }
        let Some(h) = self
            .pool
            .get(self.objects[spell].def)
            .hand_exile_less
            .as_deref()
        else {
            return 0;
        };
        let n = self
            .hand_exile_picks
            .iter()
            .filter(|(s, _)| *s == spell)
            .count();
        u32::try_from(n).unwrap_or(u32::MAX) * u32::from(h.1)
    }

    /// `hand_exile_less` for the card `id` if `p`, casting it, exiled every
    /// card they could.
    #[cold]
    #[inline(never)]
    fn hand_exile_most(&self, p: PlayerId, id: ObjId) -> u32 {
        let Some(h) = self
            .pool
            .get(self.objects[id].def)
            .hand_exile_less
            .as_deref()
        else {
            return 0;
        };
        let n = self.hand_exile_candidates(p, id).len();
        u32::try_from(n)
            .unwrap_or(u32::MAX)
            .saturating_mul(u32::from(h.1))
    }

    /// The rider of a permission `p` has to play the card `id` (CR
    /// 601.3), the most generous of several; none without one.
    #[cold]
    #[inline(never)]
    pub(in crate::engine) fn permission_rider(
        &self,
        p: PlayerId,
        id: ObjId,
    ) -> crate::card::CastRider {
        let Some(e) = &self.exile_casts else {
            return crate::card::CastRider::default();
        };
        let mut rider = e
            .playable
            .iter()
            .filter(|pe| pe.card == id && pe.player == p)
            .map(|pe| pe.rider)
            .chain(
                e.effect_riders
                    .iter()
                    .filter(|r| r.0 == p && r.1 == id)
                    .map(|r| r.2),
            )
            .reduce(|a, b| crate::card::CastRider {
                spend: a.spend.or(b.spend),
                more: a.more.min(b.more),
                exile: a.exile && b.exile,
                life: a.life && b.life,
                bottom: a.bottom && b.bottom,
                land_tapped: a.land_tapped && b.land_tapped,
                waterbend: a.waterbend && b.waterbend,
                your_turn: a.your_turn && b.your_turn,
                free_equipment: a.free_equipment || b.free_equipment,
                tapped: a.tapped && b.tapped,
                unless_own_creature: a.unless_own_creature.min(b.unless_own_creature),
                less: a.less.max(b.less),
            })
            .unwrap_or_default();
        // "Mana of any type can be spent to cast those spells." (a
        // permanent's permission to cast the cards exiled with it).
        let more = self.linked_permission(p, id);
        rider.spend = rider.spend.or(more.spend);
        // "you may spend mana as though it were mana of any color to cast
        // spells this way" (Xanathar, Guild Kingpin).
        if self.shared_top(p, id) {
            rider.spend = rider.spend.or(crate::card::SpendAs::AnyColor);
        }
        rider
    }

    /// The riders of the permissions permanents `p` controls give to cast
    /// `id`, a card exiled with them (`AbilityDef::PlayExiled`, CR 607.2a),
    /// combined.
    #[cold]
    #[inline(never)]
    pub(in crate::engine) fn linked_permission(
        &self,
        p: PlayerId,
        id: ObjId,
    ) -> crate::card::PlayExiledMore {
        let mut out = crate::card::PlayExiledMore::default();
        for l in self.linked_exiles.iter().filter(|l| l.card == id) {
            for a in &self.linked_play_abilities(p, l) {
                if let AbilityDef::PlayExiled { more, .. } = self.pool.ability(*a) {
                    out.spend = out.spend.or(more.spend);
                    out.finality |= more.finality;
                    out.flash |= more.flash;
                    out.life |= more.life;
                    out.free |= more.free;
                    out.once |= more.once;
                    out.remove = out.remove.max(more.remove);
                }
            }
        }
        if self.counter_play_sources > 0 {
            self.counter_permission_more(p, id, &mut out);
        }
        out
    }

    /// The abilities that let `p` play the cards exiled with `source`: its
    /// own while `p` controls it (CR 607.2a), and those of the emblems of
    /// `p`'s it made that name it ("You may play cards exiled with Tibalt,
    /// Cosmic Impostor", even once it has left).
    #[inline]
    pub(super) fn linked_play_abilities(
        &self,
        p: PlayerId,
        link: &crate::state::LinkedExile,
    ) -> smallvec::SmallVec<[crate::card::AbilityId; 4]> {
        let source = link.source;
        let mut out: smallvec::SmallVec<[crate::card::AbilityId; 4]> = smallvec::SmallVec::new();
        if self
            .objects
            .get(source)
            .is_some_and(|s| s.zone == crate::state::Zone::Battlefield && s.controller == p)
        {
            out.extend(self.printed_in_force(source).iter().copied());
        } else if !self.exiled_by.is_empty() && self.is_in(source, crate::state::Zone::Battlefield)
        {
            // "Each player may play ... cards they exiled with this
            // artifact": another player's permanent.
            out.extend(self.printed_in_force(source).iter().copied().filter(|a| {
                matches!(self.pool.ability(*a), AbilityDef::PlayExiled { more, .. }
                    if more.each_player)
            }));
        }
        // Of the cards that player exiled only.
        out.retain(|a| {
            !matches!(self.pool.ability(*a), AbilityDef::PlayExiled { more, .. }
                if more.each_player && !self.exiled_by.contains(&(link.card, p)))
        });
        for (emblem, maker) in &self.play_emblems {
            if *maker == source && self.objects[*emblem].controller == p {
                let def = self.objects[*emblem].def;
                out.extend(self.pool.get(def).ability_ids.iter().copied());
            }
        }
        out
    }

    /// The once-each-turn permission (its source and ability) that casting
    /// the exiled card `id` uses up, if only such a permission lets `p`
    /// cast it ("Once each turn, you may cast a spell ... from among cards
    /// exiled with Maralen this turn").
    pub(in crate::engine) fn linked_once_use(
        &self,
        p: PlayerId,
        id: ObjId,
    ) -> Option<(ObjId, crate::card::AbilityId)> {
        let mut once = None;
        for (src, a, more, _, spells) in self.counter_plays(p, id) {
            if spells {
                if !more.once {
                    return None;
                }
                once = once.or(Some((src, a)));
            }
        }
        for l in self.linked_exiles.iter().filter(|l| l.card == id) {
            for a in &self.linked_play_abilities(p, l) {
                // A lands-only permission ("You may play lands from among
                // cards exiled with this enchantment.", Hedonist's Trove)
                // casts nothing.
                if let AbilityDef::PlayExiled {
                    spells: Some(_),
                    more,
                    ..
                } = self.pool.ability(*a)
                {
                    if !more.once {
                        return None;
                    }
                    once = once.or(Some((l.source, *a)));
                }
            }
        }
        once
    }

    /// The once-each-turn permission that playing the exiled land `id`
    /// uses up, if only such a permission lets `p` play it ("Once during
    /// each of your turns, you may play a land or cast a spell from among
    /// the cards exiled with this permanent", Hauken's Insight).
    pub(in crate::engine) fn linked_land_once_use(
        &self,
        p: PlayerId,
        id: ObjId,
    ) -> Option<(ObjId, crate::card::AbilityId)> {
        let mut once = None;
        for (src, a, more, lands, _) in self.counter_plays(p, id) {
            if lands {
                if !more.once {
                    return None;
                }
                once = once.or(Some((src, a)));
            }
        }
        for l in self.linked_exiles.iter().filter(|l| l.card == id) {
            for a in &self.linked_play_abilities(p, l) {
                if let AbilityDef::PlayExiled {
                    lands: true, more, ..
                } = self.pool.ability(*a)
                {
                    if !more.once {
                        return None;
                    }
                    once = once.or(Some((l.source, *a)));
                }
            }
        }
        once
    }

    /// CR 609.4b: how a static ability lets `b`'s caster spend mana on
    /// it ("You may spend mana as though it were mana of any color to cast
    /// planeswalker spells"; a `SpellGrant` of `changers`).
    #[cold]
    #[inline(never)]
    fn granted_spend(&self, b: &CostBasis, changers: &[ObjId]) -> crate::card::SpendAs {
        let mut spend = crate::card::SpendAs::Normal;
        for src in changers {
            for a in self.own_abilities(*src) {
                if let AbilityDef::CostChange(cc) = self.pool.ability(*a)
                    && let Some(g) = &cc.grant
                    && g.spend != crate::card::SpendAs::Normal
                    && !g.abilities_only
                    && self.cost_change_applies(cc, b.p, b.def, b.id, *src)
                {
                    spend = spend.or(g.spend);
                }
            }
        }
        spend
    }

    /// The basis of `p` casting the card `id` as `def` (the card's own
    /// definition or one of its faces) `alt`'s way, nothing chosen yet.
    #[allow(clippy::inline_always)] // measured: the priority listing's hot path
    #[inline(always)]
    pub(in crate::engine) fn offer_basis<'a>(
        &'a self,
        p: PlayerId,
        id: ObjId,
        def: &'a CardDef,
        alt: AltCast,
    ) -> CostBasis<'a> {
        CostBasis {
            p,
            id,
            def,
            alt,
            evoked: false,
            flashback: false,
            // The face-down 2/2's own definition as a card (random decks
            // hold it) costs {3} too, as payment charges it.
            face_down: def.mana_cost.is_empty()
                && def
                    .printed
                    .as_ref()
                    .is_some_and(|c| self.pool.is_face_down(c.def)),
            x: 0,
            other: false,
            mode: None,
            cast: CastInfo::default(),
            stack: false,
            targets: CostTargets::Open,
            // Cards exiled from the hand to make it cheaper (CR 601.2f),
            // as many as could be: chosen as it is cast.
            less: if def.hand_exile_less.is_some() {
                self.hand_exile_most(p, id)
            } else {
                0
            },
            given: None,
            rider: match &self.exile_casts {
                Some(e) if e.riders => self.permission_rider(p, id),
                _ => crate::card::CastRider::default(),
            },
            weighed: Weighed::Nothing,
        }
    }

    /// CR 601.2f: the total mana cost of casting `b`'s way: the mana cost
    /// or the alternative cost that replaces it, the additional costs'
    /// mana, the optional costs and modes chosen, then cost increases and
    /// reductions (`changers`: `cost_changers`), a target's cost change,
    /// and harmonize's tapped creature. Offer and payment both use it.
    #[allow(clippy::inline_always)] // measured: the priority listing's hot path
    #[inline(always)]
    #[allow(clippy::too_many_lines)] // one block per cost part
    pub(in crate::engine) fn cost_of(&self, b: &CostBasis, changers: &[ObjId]) -> ManaRequirement {
        let def = b.def;
        let mut req = self.base_cost(b);
        // "A spell cast this way costs {2} more to cast."
        if b.rider.more > 0 || b.rider.unless_own_creature > 0 {
            req.generic += self.rider_more(b);
        }
        // What a plain cast from the hand doesn't have, out of line.
        if b.x > 0
            || b.stack
            || b.mode.is_some()
            || b.other
            || b.cast.kicked()
            || !def.additional.mana.is_empty()
        {
            self.add_chosen_costs(b, &mut req);
        }
        // "This spell costs {3} more to cast if it targets a nonland
        // permanent.": an increase before every reduction (CR 601.2f).
        let own_target = def
            .target_cost
            .as_deref()
            .filter(|tc| self.own_target_cost(b, tc));
        if let Some(tc) = own_target.filter(|tc| tc.0 > 0) {
            adjust_generic(&mut req, tc.0);
        }
        let before = req.generic;
        if def.self_cost.is_some()
            || def.grave_more.is_some()
            || def.cond_cost.is_some()
            || def.cond_cost2.is_some()
            || !changers.is_empty()
            || self.next_spell_less[b.p.index().min(3)] > 0
            || !self.turn_spell_changes.is_empty()
        {
            // "This spell costs {1} less to cast for each creature tapped
            // this way": X, the number tapped (CR 601.2b); an offer counts
            // every permanent that could be but a mana source, whose mana
            // would pay as much of the generic cost as tapping it saves
            // (six Birds of Paradise can't cast Explosive Singularity).
            let x = match &def.additional.sacrifice {
                Some(SacCost::Filter(f)) if def.additional.sacrifice_any > 0 && !b.stack => {
                    let sources = self.mana_sources(b.p);
                    let n = self
                        .sacrifice_candidates(
                            b.p,
                            f,
                            b.id,
                            def.additional
                                .sacrifices_for(crate::card::PaidFor::CastOrActivate),
                        )
                        .iter()
                        // A creature may make its mana and then be
                        // sacrificed (Torgaar with Birds of Paradise),
                        // unless that mana takes it too.
                        .filter(|c| {
                            if def.additional.gives_up_chosen() {
                                !self.leaves_for_mana(**c)
                            } else {
                                !sources.iter().any(|(s, _)| s == *c)
                            }
                        })
                        .count();
                    u32::try_from(n).unwrap_or(0)
                }
                _ => b.x,
            };
            adjust_generic(&mut req, self.cost_delta(b, changers, x));
            // The changers' colored part: "Black spells you cast cost {B}
            // more to cast." (Derelor) before any reduction (CR 601.2f).
            let (less, only, more) = if changers.is_empty() {
                ([0; 5], [0; 5], [0; 5])
            } else {
                self.changer_less_colors(b.p, def, b.id, changers, b.x)
            };
            for (c, n) in more.into_iter().enumerate() {
                req.colored[c] += n;
            }
            // "This effect reduces only the amount of colored mana you
            // pay." (Morophon, the Boundless). First, as the player would
            // (CR 601.2f): what else reduces a color can go on to generic.
            for (c, n) in only.into_iter().enumerate() {
                if n > 0 {
                    req.reduce_color(c, n, true);
                }
            }
            // "This spell costs {2}{U} less to cast if ...": the colored
            // part, generic mana where the cost has too little of a color
            // (CR 601.2f).
            if def.less_colors != [0; 5] {
                let less = self.less_colors(b.p, def, b.id, x);
                for (c, n) in less.into_iter().enumerate() {
                    if n > 0 {
                        req.reduce_color(c, n, false);
                    }
                }
            }
            // "Spells you cast cost {W}{U}{B}{R}{G} less to cast." (Aang,
            // Master of Elements): a static's colored part likewise.
            for (c, n) in less.into_iter().enumerate() {
                if n > 0 {
                    req.reduce_color(c, n, false);
                }
            }
        }
        if b.rider.less > 0 {
            adjust_generic(&mut req, -i32::from(b.rider.less));
        }
        if let Some(tc) = own_target {
            adjust_generic(&mut req, tc.0.min(0));
            reduce_colors(&mut req, def.target_cost_colors);
        }
        // "As an additional cost to cast white permanent spells, you may
        // pay 2 life. Those spells cost {W} less ..." (Defiler of Faith):
        // that symbol may be paid with life, as a Phyrexian one.
        if self.pool.life_for_mana && !changers.is_empty() {
            self.changer_pay_life(b.p, def, b.id, changers, b.x, &mut req);
        }
        // CR 702.180a: reduced by the tapped creature's power.
        if b.less > 0 {
            adjust_generic(&mut req, -i32::try_from(b.less).unwrap_or(i32::MAX));
        }
        if let Some(c) = b.given {
            if b.weighed == Weighed::Offering || self.offered.contains(&b.id) {
                self.reduce_for_offering(&mut req, c);
            } else {
                self.reduce_for_emerge(&mut req, c);
            }
        }
        if b.x > 0 {
            self.color_x(def, b.x, before, &mut req);
        }
        // CR 601.2f: "each spell that would cost less than three mana to
        // cast costs three mana to cast", after every other change.
        let floor = if self.pool.cost_floors && !changers.is_empty() {
            self.cost_floor(b.p, def, b.id, changers, b.x)
        } else {
            0
        };
        // CR 609.4b: the total cost is paid with mana spent as though it
        // were of any color or type (after the cost is determined).
        let spend = if self.pool.spend_grants && !changers.is_empty() {
            b.rider.spend.or(self.granted_spend(b, changers))
        } else {
            b.rider.spend
        };
        spend.apply(&mut req);
        if floor > 0 {
            req.at_least(floor);
        }
        req
    }

    /// CR 107.3: "Spend only black mana on X." X is paid as that many
    /// symbols of the color, but it is generic mana until the total cost is
    /// determined (CR 601.2f; the rulings of the Familiars): what reductions
    /// took off the generic part, `before` them, came off X first, as the
    /// player would have it. `def` is the card with the ability.
    #[inline(never)]
    pub(in crate::engine) fn color_x(
        &self,
        def: &crate::card::CardDef,
        x: u32,
        before: u32,
        req: &mut ManaRequirement,
    ) {
        let color = def
            .ability_ids
            .iter()
            .find_map(|a| match self.pool.ability(*a) {
                AbilityDef::XManaColor(c) => Some(*c),
                _ => None,
            });
        if let Some(color) = color {
            let left = x
                .saturating_sub(before.saturating_sub(req.generic))
                .min(req.generic);
            req.generic -= left;
            req.colored[color as usize] += left;
        }
    }

    /// `cost_of`'s parts before the cost changes: the optional costs
    /// chosen, the mode's, and the additional costs' mana.
    #[inline(never)]
    fn add_chosen_costs(&self, b: &CostBasis, req: &mut ManaRequirement) {
        let def = b.def;
        // Nothing is chosen, spliced, targeted, or replicated before the
        // cast, but a kicker may be weighed (`kicker_payable_as`).
        if b.stack || b.cast.kicked() {
            self.add_optional_costs(b, req);
        }
        if let Some(mode) = b.mode {
            // CR 702.42a: every mode, for the entwine cost on top.
            if let Some(e) = &def.entwine
                && b.stack
                && self.is_entwined_mode(b.id, mode)
            {
                req.add(&e.requirements(0));
            }
            // CR 702.120a: escalate, once for each mode beyond the first.
            if let Some(e) = &def.escalate {
                for _ in 1..(u32::from(mode) + 1).count_ones() {
                    req.add(&e.requirements(0));
                }
            }
            // CR 702.183a: the chosen tiered mode's cost.
            if let Some(c) = def.tiered.get(usize::from(mode)) {
                req.add(&c.requirements(0));
            }
            // CR 702.172a: the chosen spree modes' costs.
            if !def.spree.is_empty() {
                let bits = u32::from(mode) + 1;
                for (i, c) in def.spree.iter().enumerate() {
                    if bits & (1 << i) != 0 {
                        req.add(&c.requirements(0));
                    }
                }
            }
        }
        // "As an additional cost to cast this spell, sacrifice a creature
        // or pay {3}".
        if let Some(c) = def.additional_or.as_deref().filter(|_| b.other)
            && !c.mana.is_empty()
        {
            req.add(&c.mana.requirements(0));
        } else if !b.other && !def.additional.mana.is_empty() {
            // "waterbend {X}": the spell's X (CR 107.3).
            req.add(&def.additional.mana.requirements(b.x));
        }
    }

    /// The optional costs the spell being cast has chosen (kicker,
    /// multikicker, buyback, offspring, CR 702.33, 702.27, 702.175), the
    /// splice costs, strive's, and replicate's (`add_splice_and_strive`).
    fn add_optional_costs(&self, b: &CostBasis, req: &mut ManaRequirement) {
        let def = b.def;
        // "Kicker {X}" (Verdeloth the Ancient): X is the spell's (CR
        // 107.3, 601.2b).
        // "Kicker {R} and/or {W}" (CR 702.33f): the kick count says which.
        let two = def.kicker2.is_some();
        if b.cast.kicked()
            && (!two || b.cast.kicks() & 1 != 0)
            && let Some(k) = &def.kicker
        {
            req.add(&k.requirements(b.x));
        }
        if b.cast.kicks() & 2 != 0
            && let Some(k) = &def.kicker2
        {
            req.add(&k.requirements(0));
        }
        // CR 702.33c: the multikicker cost, once for each time it was paid.
        if let Some(k) = &def.multikicker {
            for _ in 0..b.cast.kicks() {
                req.add(&k.requirements(0));
            }
        }
        if b.cast.bought_back()
            && let Some(c) = &def.buyback
        {
            req.add(&c.requirements(0));
        }
        if b.cast.offspring()
            && let Some(c) = &def.offspring
        {
            req.add(&c.requirements(0));
        }
        // "As an additional cost to cast this spell, you may waterbend
        // {4}": its mana, when paid (CR 601.2b, 701.67a).
        if b.cast.optional_paid()
            && let Some(c) = def.optional_cost.as_deref()
            && !c.mana.is_empty()
        {
            req.add(&c.mana.requirements(0));
        }
        if let Weighed::Splice(d) = b.weighed
            && let Some(c) = &self.pool.get(d).splice
        {
            req.add(&c.mana.requirements(0));
        }
        let targets = self.objects[b.id].targets.len() + usize::from(b.weighed == Weighed::Target);
        self.add_splice_and_strive(b.id, def, targets, b.cast.replicated(), b.x, req);
        if let Weighed::Replicate(instance, n) = b.weighed {
            self.add_replicate(b.id, instance, n, b.x, req);
        }
    }

    /// The definition of `b`'s card (`GameObject::card`), not the face
    /// it is cast as.
    fn card_def(&self, b: &CostBasis) -> &CardDef {
        self.pool.get(self.objects[b.id].card)
    }

    /// Whether `b`'s spell is changed by its own target cost
    /// (`CardDef::target_cost`), as `CostTargets` judges it (Vanish into
    /// Eternity with only creatures to target is offered for {3} more).
    /// "If it targets" is any of the spell's targets (Titanic Brawl's
    /// creature you control is its first, Thing Swing's Hero too, but
    /// either may be the one).
    fn own_target_cost(&self, b: &CostBasis, tc: &(i32, crate::card::ObjFilter)) -> bool {
        self.target_times(b, tc.0, 1, |t| self.target_fits(&tc.1, t, b.p, b.id)) > 0
    }

    /// What the permission `b`'s spell is cast by adds to its cost: "A spell
    /// cast this way costs {2} more to cast."; "If that spell doesn't target a creature you control, it costs {8}
    /// more to cast this way." (Mavinda): less than nothing asks
    /// `target_times` whether an open target could be one.
    #[cold]
    #[inline(never)]
    fn rider_more(&self, b: &CostBasis) -> u32 {
        let own = |t| {
            matches!(t, crate::state::Target::Object(id)
                if self.objects.get(id).is_some_and(|o| {
                    o.zone == crate::state::Zone::Battlefield && o.controller == b.p
                }) && self.is_creature_on_battlefield(id))
        };
        let mut more = u32::from(b.rider.more);
        if b.rider.unless_own_creature > 0 && self.target_times(b, -1, 1, own) == 0 {
            more += u32::from(b.rider.unless_own_creature);
        }
        more
    }

    /// How many of the targets `b.targets` names `fits` holds for, each
    /// object or player once and no more than `most`, for a cost change of
    /// `generic` more or, below zero, less. Of targets still to be chosen,
    /// a reduction counts as many as could fit, and an increase, asked
    /// before any is chosen, as many as must.
    #[cold]
    #[inline(never)]
    pub(in crate::engine) fn target_times(
        &self,
        b: &CostBasis,
        generic: i32,
        most: usize,
        fits: impl Fn(crate::state::Target) -> bool,
    ) -> usize {
        use crate::state::Target;
        let ts = &self.objects[b.id].targets;
        let chosen = || {
            ts.iter()
                .enumerate()
                .filter(|(i, t)| !ts[..*i].contains(t) && fits(**t))
                .count()
        };
        let less = generic < 0;
        let (sure, next, later, begun) = match b.targets {
            CostTargets::Chosen => return chosen().min(most),
            CostTargets::Next {
                target,
                later,
                begun,
            } => (
                chosen() + usize::from(!ts.contains(&target) && fits(target)),
                target,
                later,
                begun,
            ),
            CostTargets::Open => (0, Target::none(), self.open_specs(b), 0),
        };
        if !less {
            let open = matches!(b.targets, CostTargets::Open);
            let forced = if open {
                self.fewest_fitting(b, later, fits)
            } else {
                0
            };
            return (sure + forced).min(most);
        }
        // The fitting targets of all the specs: one that two of them could
        // name counts once.
        let mut could: Vec<Target> = Vec::new();
        let mut n = 0usize;
        for (i, spec) in later.iter().enumerate() {
            if sure + n.min(could.len()) >= most {
                break;
            }
            let begun = if i == 0 { begun } else { 0 };
            let (_, max) = self.open_bounds(b, *spec, begun);
            let legal = if max > begun {
                self.open_targets(b, *spec)
            } else {
                Vec::new()
            };
            let known = could.len();
            let mut fitting = 0usize;
            for t in legal {
                if t != next && !ts.contains(&t) && fits(t) {
                    if most == 1 {
                        return 1;
                    }
                    fitting += 1;
                    if !could[..known].contains(&t) {
                        could.push(t);
                    }
                }
            }
            n = n.saturating_add(fitting.min(max - begun));
        }
        (sure + n.min(could.len())).min(most)
    }

    /// The fewest different objects and players `fits` holds for that
    /// `b`'s spell could target, no target being chosen yet. One may be the
    /// target of several specs, unless a later one is "another target ...".
    /// A target new to a spec is the one most of the later specs could name
    /// again.
    fn fewest_fitting(
        &self,
        b: &CostBasis,
        specs: &[TargetSpec],
        fits: impl Fn(crate::state::Target) -> bool,
    ) -> usize {
        // Each spec that must take some: which, how many, and whether they
        // are other than the targets before.
        let mut forced: Vec<(Vec<crate::state::Target>, usize, bool)> = Vec::new();
        for spec in specs {
            let (min, _) = self.open_bounds(b, *spec, 0);
            if min == 0 {
                continue;
            }
            let mut legal = self.open_targets(b, *spec);
            let of = legal.len();
            legal.retain(|t| fits(*t));
            let need = min.saturating_sub(of - legal.len()).min(legal.len());
            if need > 0 {
                let base = self.pool.base_spec(*spec);
                let apart = base == TargetSpec::OtherPlayer || self.other_than_targets(base);
                forced.push((legal, need, apart));
            }
        }
        if let [(_, need, _)] = forced.as_slice() {
            return *need;
        }
        let mut taken: Vec<crate::state::Target> = Vec::new();
        for (i, (legal, need, apart)) in forced.iter().enumerate() {
            let again = if *apart {
                0
            } else {
                legal.iter().filter(|t| taken.contains(t)).count()
            };
            let mut new: Vec<_> = legal.iter().filter(|t| !taken.contains(t)).collect();
            new.sort_by_key(|t| {
                let later = forced[i + 1..].iter();
                std::cmp::Reverse(later.filter(|(l, _, o)| !o && l.contains(t)).count())
            });
            taken.extend(new.into_iter().take(need.saturating_sub(again)));
        }
        taken.len()
    }

    /// The fewest and the most targets `b`'s spell takes for `spec`,
    /// `begun` of them chosen (CR 601.2c, 601.2d). A maximum that may
    /// depend on an X not chosen yet leaves room for one.
    fn open_bounds(&self, b: &CostBasis, spec: TargetSpec, begun: usize) -> (usize, usize) {
        let TargetSpec::Many(i) = spec else {
            return (usize::from(!matches!(spec, TargetSpec::UpTo(_))), 1);
        };
        let effects = match b.def.modes() {
            Some(modes) => modes
                .get(usize::from(b.mode.unwrap_or(0)))
                .map_or(&[][..], |m| &m.effects),
            None => b.def.spell_ability().map_or(&[][..], |(_, e)| e),
        };
        let (min, mut max) = self.many_bounds_of(b.id, i, effects, b.x);
        if !b.stack {
            max = max.max(1);
        }
        // Strive: each target beyond the first has a cost of its own, so
        // only the next one is foreseen.
        if b.def.strive.is_some() {
            max = max.min(begun + 1);
        }
        (min, max)
    }

    /// What `b`'s spell targets, none of it chosen yet.
    fn open_specs<'b>(&'b self, b: &CostBasis<'b>) -> &'b [TargetSpec] {
        if !b.stack {
            return b.def.cast_targets();
        }
        match (b.def.modes(), b.mode) {
            (Some(modes), Some(m)) => modes.get(usize::from(m)).map_or(&[], |m| &m.targets),
            _ if b.cast.kicked() => b.def.kicked_cast_targets(),
            _ => self.targets_of(b.id),
        }
    }

    /// The legal targets of `spec` for `b`'s spell. On the stack with X
    /// being chosen, "with mana value X" is judged with `b.x`.
    fn open_targets(&self, b: &CostBasis, spec: TargetSpec) -> Vec<crate::state::Target> {
        use crate::state::Target;
        if !b.stack || b.x == 0 || self.x_chosen(b.id).is_some() {
            return self.as_spell(Some(b.id), || self.legal_targets(b.p, spec, Some(b.id)));
        }
        self.battlefield
            .iter()
            .chain(self.stack.iter().filter(|s| **s != b.id))
            .map(|id| Target::Object(*id))
            .chain(self.players_in_game().map(Target::Player))
            .filter(|t| self.is_legal_target_x(b.p, spec, *t, Some(b.id), Some(b.x)))
            .collect()
    }

    /// The cost `b`'s way pays instead of or as the mana cost (CR 118.9),
    /// with X: a flashback cost, nothing for a spell cast without paying
    /// its mana cost, an alternative cost, or {3} face down.
    #[allow(clippy::inline_always)] // measured: the priority listing's hot path
    #[inline(always)]
    fn base_cost(&self, b: &CostBasis) -> ManaRequirement {
        let (def, x, alt) = (b.def, b.x, b.alt);
        let reqs = |c: &crate::mana::ManaCost| c.requirements(x);
        // Most casts: the mana cost (the last arm), at a glance.
        if matches!(alt, AltCast::None | AltCast::Hand) && !b.flashback && !b.evoked && !b.face_down
        {
            // With X at 0 (every offer), the requirement worked out once.
            return if x == 0 {
                def.mana_req
            } else {
                reqs(&def.mana_cost)
            };
        }
        self.alt_base_cost(b)
    }

    /// The {X} and {C} among the symbols of what casting `b`'s way costs:
    /// the mana cost or alternative cost and every additional cost chosen
    /// ("costs that contain {X}"; CR 601.2f). An increase or a reduction
    /// changes neither.
    #[cold]
    #[inline(never)]
    pub(in crate::engine) fn basis_cost_ways(&self, b: &CostBasis) -> crate::card::SpendWays {
        let mut req = self.base_cost(b);
        self.add_chosen_costs(b, &mut req);
        crate::card::SpendWays::of_requirement(&req)
    }

    /// Whether `b`'s spell, which can't be paid for as it is, can be with
    /// its kicker: mana that only the kicked spell's cost may be paid with
    /// ("costs that contain {X}" for "Kicker {X}", "only to cast kicked
    /// spells"). It must then be kicked (CR 601.2b, 601.2h).
    #[cold]
    #[inline(never)]
    fn payable_kicked(&self, b: &CostBasis) -> bool {
        b.def.kicker.is_some()
            && self.targets_available(b.p, b.def.kicked_cast_targets(), Some(b.id))
            && self.kicker_payable_as(b)
    }

    /// How much less generic mana `p`'s dash costs are by the permanents
    /// they control ("Dash costs you pay cost {2} less", Warbringer).
    fn dash_less(&self, p: PlayerId) -> i32 {
        let less: u32 = self
            .permanents_of(p)
            .flat_map(|id| self.printed_in_force(id).iter())
            .map(|a| match self.pool.ability(*a) {
                AbilityDef::DashLess(n) => *n,
                _ => 0,
            })
            .sum();
        i32::try_from(less).unwrap_or(i32::MAX)
    }

    /// `base_cost` of a way that isn't the plain mana cost.
    #[inline(never)]
    #[allow(clippy::too_many_lines)] // one arm per way
    fn alt_base_cost(&self, b: &CostBasis) -> ManaRequirement {
        let (def, x, alt) = (b.def, b.x, b.alt);
        let card = || self.card_def(b);
        let reqs = |c: &crate::mana::ManaCost| c.requirements(x);
        // CR 113.6b: a cost a permanent gives the card ("Each Lesson card
        // in your graveyard has flashback {1}.").
        if self.pool.card_grants
            && let Some(c) = self.granted_way_cost(b)
        {
            return reqs(c);
        }
        // CR 118.9: an alternative cost a permanent gives the spell; X is
        // 0 (CR 107.3b).
        if alt == AltCast::Granted {
            // A granted emerge's cost is the spell's mana cost.
            if self.granted_emerge(b.id) {
                return reqs(&def.mana_cost);
            }
            // "You may pay {X} rather than pay the mana cost for Samurai
            // spells you cast, where X is that spell's mana value."
            // (Kentaro, the Smiling Cat): an {X} in a granted cost is the
            // spell's mana value.
            return self
                .granted_alt(b.p, def, b.id, &self.cost_changers(), b.stack)
                .map_or_else(
                    || reqs(&def.mana_cost),
                    |g| {
                        let x = if g.2.mana.has_x() {
                            def.mana_cost.mana_value()
                        } else {
                            0
                        };
                        g.2.mana.requirements(x)
                    },
                );
        }
        match (&def.flashback, b.flashback) {
            // Its own flashback cost, not one given to it (CR 702.34a).
            (Some(fb), true) if !matches!(alt, AltCast::Flashback | AltCast::Free) => {
                reqs(&fb.mana)
            }
            // "by paying {1} rather than paying its mana cost" (Jadzi).
            _ if alt == AltCast::PayOne => ManaRequirement {
                generic: 1,
                ..ManaRequirement::default()
            },
            // Cast without paying its mana cost: X is 0 (CR 107.3b).
            _ if matches!(
                alt,
                AltCast::Free
                    | AltCast::Suspend
                    | AltCast::FreeExile
                    | AltCast::PayLife
                    | AltCast::PayEnergy
                    | AltCast::DiscardCost
            ) =>
            {
                ManaRequirement::default()
            }
            (_, false) if alt == AltCast::Madness && def.madness.is_some() => {
                reqs(def.madness.as_ref().expect("checked"))
            }
            (_, false) if alt == AltCast::Miracle && def.miracle.is_some() => {
                reqs(def.miracle.as_ref().expect("checked"))
            }
            (_, false) if alt == AltCast::Foretell && def.foretell.is_some() => {
                reqs(def.foretell.as_ref().expect("checked"))
            }
            // Foretold by a grant (Dream Devourer): "its mana cost reduced
            // by {2}" (generic mana only).
            (_, false) if alt == AltCast::Foretell => {
                let mut r = reqs(&def.mana_cost);
                adjust_generic(&mut r, -2);
                r
            }
            (_, false) if alt == AltCast::Escape && def.escape.is_some() => {
                reqs(&def.escape.as_ref().expect("checked").0)
            }
            (_, false) if alt == AltCast::Mayhem && def.mayhem.is_some() => {
                reqs(def.mayhem.as_ref().expect("checked"))
            }
            (_, false) if alt == AltCast::Bestow && def.bestow.is_some() => {
                reqs(def.bestow.as_ref().expect("checked"))
            }
            (_, false) if alt == AltCast::Mutate && def.mutate.is_some() => {
                reqs(def.mutate.as_ref().expect("checked"))
            }
            (_, false) if alt == AltCast::Dash && def.dash.is_some() => {
                let mut req = reqs(def.dash.as_ref().expect("checked"));
                // "Dash costs you pay cost {2} less" (Warbringer).
                if self.pool.dash_discounts {
                    super::adjust_generic(&mut req, -self.dash_less(b.p));
                }
                req
            }
            (_, false) if alt == AltCast::Warp && def.warp.is_some() => {
                reqs(def.warp.as_ref().expect("checked"))
            }
            // CR 118.9, 701.67a: "waterbending {X} rather than paying its
            // mana cost, where X is its mana value" (X is 0).
            (_, false) if alt == AltCast::Waterbend => ManaRequirement {
                has_x: true,
                generic: def.mana_cost.mana_value(),
                ..ManaRequirement::default()
            },
            // CR 701.65a: {2} rather than its mana cost (X is 0).
            (_, false) if alt == AltCast::Airbend => ManaRequirement {
                generic: 2,
                ..ManaRequirement::default()
            },
            (_, false) if alt == AltCast::Sneak && def.sneak.is_some() => {
                reqs(def.sneak.as_ref().expect("checked"))
            }
            (_, false) if alt == AltCast::Impending && def.impending.is_some() => {
                reqs(&def.impending.as_ref().expect("checked").1)
            }
            (_, false) if alt == AltCast::WebSlinging && def.web_slinging.is_some() => {
                reqs(def.web_slinging.as_ref().expect("checked"))
            }
            // CR 702.180a: cast from the graveyard (as with flashback, the
            // spell is exiled as it leaves the stack).
            _ if alt == AltCast::Harmonize => {
                reqs(def.harmonize.as_deref().unwrap_or(&def.mana_cost))
            }
            (_, false) if alt == AltCast::Overload && def.overload.is_some() => {
                reqs(def.overload.as_ref().expect("checked"))
            }
            // The face has no awaken of its own: the card's cost.
            (_, false) if alt == AltCast::Awaken && card().awaken.is_some() => {
                reqs(&card().awaken.as_ref().expect("checked").1)
            }
            // The back face has no disturb of its own: the card's cost.
            (_, false) if alt == AltCast::Disturb && card().disturb.is_some() => {
                reqs(card().disturb.as_ref().expect("checked"))
            }
            // The card's: a cleaved spell's face has no alternative cost of
            // its own (CR 702.148a), a prototyped one's is its mana cost.
            (_, false) if alt == AltCast::AltCost && card().alt_cost.is_some() => {
                reqs(&card().alt_cost.as_ref().expect("checked").cost.mana)
            }
            (_, false) if b.evoked && def.evoke.is_some() => {
                reqs(def.evoke.as_ref().expect("checked"))
            }
            // CR 702.37c: a face-down spell costs {3}.
            _ if b.face_down => self.face_down_cost(b.p),
            _ => reqs(&def.mana_cost),
        }
    }

    /// `basis_payable` for `p` casting the card `id` as `def` (the card's
    /// own definition or a face) `alt`'s way, nothing chosen yet.
    pub(in crate::engine) fn alt_payable(
        &self,
        p: PlayerId,
        id: ObjId,
        def: &CardDef,
        alt: AltCast,
        sources: &Sources,
        changers: &[ObjId],
    ) -> bool {
        self.basis_payable(&self.offer_basis(p, id, def, alt), sources, changers)
    }

    /// The sources payment would spend for `b`'s spell (`spell_sources`):
    /// restricted mana it may spend first (CR 106.6), then `sources`, then
    /// what convoke, improvise, delve, or an additional waterbend cost
    /// lets pay. `None`: just `sources`.
    #[allow(clippy::inline_always)] // measured: the priority listing's hot path
    #[inline(always)]
    pub(in crate::engine) fn basis_sources(
        &self,
        b: &CostBasis,
        sources: &Sources,
    ) -> Option<Sources> {
        let (p, def) = (b.p, b.def);
        let keywords = self.spell_keywords(p, def, b.id).0;
        let bend = Self::bend_cap(def, b.cast, b.x, b.alt);
        let helped = Keyword::helps_pay(keywords) || bend > 0;
        let restricted = match (self.restricted_mana_possible(), def.printed_elsewhere()) {
            (false, _) | (_, None) => None,
            // "Spend this mana only to cast Dragon spells" with Leyline of
            // Transformation: the type the spell has.
            (true, Some(c)) => {
                let mut c = c.into_owned();
                self.add_zone_types_for(p, &mut c);
                self.with_restricted(p, sources, Spend::Spell(&c, b.id, self.basis_cost_ways(b)))
            }
        };
        if !helped && restricted.is_none() {
            return None;
        }
        let mut all = restricted.unwrap_or_else(|| sources.clone());
        if helped {
            all.extend(self.helper_sources(p, keywords, bend));
            // CR 601.2a: a card cast from the graveyard is on the stack
            // by the time costs are paid, so it can't be exiled for its
            // own delve (Dig Through Time under Lier, Disciple of the
            // Drowned).
            all.retain(|(id, _)| *id != b.id);
            if keywords.contains(Keyword::Delve) {
                self.spare_from_delve(&mut all, p, b.id, def, b.alt, b.x);
            }
        }
        Some(all)
    }

    /// The permanents an emerge cost of `b`'s way, or its offering,
    /// sacrifices from: the card's own (`AltCast::AltCost`), or a granted
    /// emerge's (Herigast, Erupting Nullkite: `AltCast::Granted`).
    fn emerge_filter(&self, b: &CostBasis, def: &CardDef) -> Option<crate::card::ObjFilter> {
        if b.weighed == Weighed::Offering {
            return match &def.offering.as_deref()?.sacrifice {
                Some(SacCost::Filter(f)) => Some(f.clone()),
                _ => None,
            };
        }
        if b.alt == AltCast::AltCost && def.emerge {
            let alt = self.card_def(b).alt_cost.as_deref()?;
            let Some(SacCost::Filter(f)) = &alt.cost.sacrifice else {
                return None;
            };
            return Some(f.clone());
        }
        (b.alt == AltCast::Granted && self.granted_emerge(b.id))
            .then(crate::card::ObjFilter::creatures)
    }

    /// Whether `b`'s spell could be paid for with an X greater than 0 where
    /// 0 can't be: mana only for spells with a great mana value pays then
    /// (`at_each_x`, CR 202.3e).
    #[cold]
    #[inline(never)]
    fn some_x_payable(&self, b: &CostBasis, sources: &Sources, changers: &[ObjId]) -> bool {
        self.at_each_x(b.id, b.p, |s, x| {
            let b = CostBasis { x, ..*b };
            let all = s.basis_sources(&b, sources);
            let srcs = all.as_ref().unwrap_or(sources);
            let ps = s.player(b.p);
            let req = s.cost_of(&b, changers);
            s.payable(b.p, srcs, &ps.mana_pool, &req, ps.life, Some(b.id))
        })
        .contains(&true)
    }

    /// Whether `b`'s spell, with an additional "waterbend {X}", could be
    /// paid for with an X greater than 0 where 0 can't be: artifacts and
    /// creatures pay the waterbend cost's mana but not what Trinisphere
    /// adds to a cheaper total (CR 601.2f, 701.67b).
    #[cold]
    #[inline(never)]
    fn some_bend_payable(&self, b: &CostBasis, sources: &Sources, changers: &[ObjId]) -> bool {
        let floor = self.cost_floor(b.p, b.def, b.id, changers, b.x);
        b.def.additional.mana.has_x()
            && (1..=floor).any(|x| {
                let b = CostBasis { x, ..*b };
                let all = self.basis_sources(&b, sources);
                let srcs = all.as_ref().unwrap_or(sources);
                let ps = self.player(b.p);
                let req = self.cost_of(&b, changers);
                self.payable(b.p, srcs, &ps.mana_pool, &req, ps.life, Some(b.id))
            })
    }

    /// CR 601.2f-h: whether `p` could pay for casting `b`'s way now, from
    /// `sources` (`mana_sources`) as payment would: its total cost
    /// (`cost_of`) with either of two additional costs ("sacrifice a
    /// creature or pay {3}") or one that taps permanents the mana might
    /// need, the rest of its additional costs, an emerge sacrifice (CR
    /// 702.119a), and a spree or tiered spell's mode: one with its targets
    /// whose cost can be paid (CR 702.172a, 702.183a). The one check every
    /// way to cast a spell is offered by.
    #[allow(clippy::inline_always)] // measured: the priority listing's hot path
    #[inline(always)]
    #[allow(clippy::too_many_lines)] // one check per cost kind
    pub(in crate::engine) fn basis_payable(
        &self,
        b: &CostBasis,
        sources: &Sources,
        changers: &[ObjId],
    ) -> bool {
        let (p, def, id) = (b.p, b.def, b.id);
        // "X can't be 0." (Mind Grind): no way to cast it that makes X 0,
        // and the least it costs is for X of 1 (CR 601.2b).
        let nonzero;
        let b = if def.x_nonzero {
            if b.alt.x_is_zero() {
                return false;
            }
            nonzero = CostBasis {
                x: b.x.max(1),
                ..*b
            };
            &nonzero
        } else {
            b
        };
        let all = self.basis_sources(b, sources);
        let srcs = all.as_ref().unwrap_or(sources);
        let ps = self.player(p);
        let req = self.cost_of(b, changers);
        let life = self.way_life(b, changers);
        // A card is exiled from the graveyard for one part of the cost.
        if matches!(b.alt, AltCast::Escape | AltCast::GrantedEscape)
            && def.additional.exile_cards.is_some()
            && Self::grave_kept(&self.grave_parts(p, id, def, b.alt, b.x), &[]).is_none()
        {
            return false;
        }
        // CR 106.6: "Spend only mana produced by basic lands to cast this
        // spell." Only those sources, and none of the pool.
        if let Some((from, this_way)) = &def.spend_from
            && (!*this_way || b.alt == AltCast::AltCost)
        {
            return self.payable_only_from(p, from, srcs, &req)
                && self.additional_payable(p, &def.additional, id);
        }
        // CR 118.9, 601.2h: an alternative cost that taps permanents
        // ("{3}{U}, Tap an untapped artifact you control", Zahid) leaves
        // enough of the mana untapped, as payment's choice of them
        // (`tap_first_options`) requires.
        if b.alt == AltCast::AltCost
            && let Some(alt) = self.card_def(b).alt_cost.as_deref()
            && alt.cost.taps_chosen()
            && !self.cost_option_payable(p, &alt.whole_cost(), id, srcs, req, def.additional.life)
        {
            return false;
        }
        // CR 702.119a: emerge, reduced by the mana value of the creature
        // sacrificed: some creature must leave the rest payable.
        if let Some(f) = self.emerge_filter(b, def)
            && let Some(printed) = def.printed_elsewhere()
        {
            let pays = |b: &CostBasis, c: &Cost| {
                !self
                    .emerge_options(
                        b,
                        changers,
                        &f,
                        srcs,
                        Spend::Spell(&printed, id, crate::card::SpendWays::default()),
                        life + c.life,
                    )
                    .is_empty()
                    && self.additional_payable(p, c, id)
            };
            return pays(b, &def.additional)
                || def
                    .additional_or
                    .as_deref()
                    .is_some_and(|c| pays(&CostBasis { other: true, ..*b }, c));
        }
        if def.additional_or.is_some() || def.additional.taps_chosen() {
            let option = |other: bool, c: &Cost| {
                let r = if other == b.other {
                    req
                } else {
                    self.cost_of(&CostBasis { other, ..*b }, changers)
                };
                self.cost_option_payable(p, c, id, srcs, r, life)
            };
            if !(option(false, &def.additional)
                || def
                    .additional_or
                    .as_deref()
                    .is_some_and(|c| option(true, c)))
            {
                return false;
            }
        } else if !(self.payable_barred(
            p,
            srcs,
            &ps.mana_pool,
            &req,
            ps.life,
            Barred {
                source: Some(id),
                life: life + def.additional.life,
                ..Barred::default()
            },
        ) || self.restricted_mana_possible()
            && (self.some_x_payable(b, sources, changers) || self.payable_kicked(b))
            || self.pool.cost_floors
                && def.additional.waterbend
                && self.some_bend_payable(b, sources, changers))
            || !self.additional_payable(p, &def.additional, id)
            || !self.chosen_cost_leaves_mana(p, &def.additional, id, srcs, &req, None, life)
        {
            return false;
        }
        if b.mode.is_none()
            && (!def.spree.is_empty() || !def.tiered.is_empty())
            && let Some(modes) = def.modes()
        {
            let spree = !def.spree.is_empty();
            let n = if spree {
                def.spree.len()
            } else {
                def.tiered.len()
            };
            return (0..n).any(|i| {
                let mode = if spree { (1usize << i) - 1 } else { i };
                let Ok(m) = u8::try_from(mode) else {
                    return false;
                };
                modes
                    .get(mode)
                    .is_some_and(|md| self.targets_available(p, &md.targets, Some(id)))
                    && self.payable(
                        p,
                        srcs,
                        &ps.mana_pool,
                        &self.cost_of(
                            &CostBasis {
                                mode: Some(m),
                                ..*b
                            },
                            changers,
                        ),
                        ps.life,
                        None,
                    )
            });
        }
        true
    }
}

/// CR 118.7b, 118.7c: one mana of each of `colors` off `req`
/// (`ManaRequirement::reduce_color`).
pub(in crate::engine) fn reduce_colors(
    req: &mut crate::mana::ManaRequirement,
    colors: crate::mana::ColorSet,
) {
    for c in colors.iter() {
        req.reduce_color(c as usize, 1, false);
    }
}
