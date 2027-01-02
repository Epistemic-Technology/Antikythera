//! What effects are worth, and to whom: the rules of thumb behind
//! [`GreedyAgent`](crate::GreedyAgent)'s targets, activations and costs.
//! They read a card's compiled effects and never its name.

use antikythera_core::card::{
    AbilityDef, AbilityId, ActivatedAbility, CardDef, ChosenCost, CounterKind, Effect, Keyword,
    Modification, PAY_ANY_ENERGY, Recipient, SacCost, SearchTo, TargetSpec,
};
use antikythera_core::decision::Choice;
use antikythera_core::ids::{ObjId, PlayerId};
use antikythera_core::mana::{Mana, ManaCost};
use antikythera_core::state::{Characteristics, GameState, Target, Zone};

/// A choice no one would make unless made to.
pub(crate) const NEVER: i32 = i32::MIN / 2;

/// The worth of a card in hand, in points: what an untargeted ability
/// gains and costs is counted in these.
const CARD: i32 = 10;

fn int(n: u32) -> i32 {
    i32::try_from(n).unwrap_or(i32::MAX / 64).min(1_000)
}

/// Rough worth of a creature for trade decisions.
pub(crate) fn value(c: &Characteristics) -> i32 {
    c.power() + c.toughness() + i32::try_from(c.keywords.iter().count()).unwrap_or(0)
}

/// What an effect does to the object or player it acts on.
#[derive(Copy, Clone)]
enum Touch {
    /// Good (or, below zero, bad) for a player, in points.
    Player(i32),
    /// Good or bad for a permanent, for good or for the turn.
    Help,
    Harm,
    /// +1/+1 counters and the like: good, and they stay.
    Grow(u32),
    Damage(u32),
    /// The damage is the energy paid just before.
    DamagePaid,
    /// Toughness lost.
    Shrink(u32),
    Remove,
    /// To its owner's hand: a loss from the battlefield, a gain from a
    /// graveyard.
    ToHand,
    ToBattlefield,
    Tap,
    Untap,
}

/// Whom `e` acts on and what it does to them; `None` when it isn't one of
/// the plain effects judged here.
fn touch(e: &Effect) -> Option<(Recipient, Touch)> {
    use Touch as T;
    let of_size = |power: i32, toughness: i32| {
        if toughness < 0 {
            T::Shrink(toughness.unsigned_abs())
        } else if power + toughness < 0 {
            T::Harm
        } else {
            T::Help
        }
    };
    let counters = |kind: CounterKind, n: u32| match kind {
        CounterKind::MinusOneMinusOne => T::Shrink(n),
        CounterKind::Stun => T::Harm,
        _ => T::Grow(n),
    };
    Some(match e {
        Effect::Pump {
            power,
            toughness,
            to,
        } => (*to, of_size(*power, *toughness)),
        Effect::PumpVar {
            power,
            toughness,
            times,
            to,
        } => {
            let n = int(times.hint());
            (*to, of_size(power * n, toughness * n))
        }
        Effect::AddCounters { kind, count, to }
        | Effect::DistributeCounters { kind, count, to } => (*to, counters(*kind, count.hint())),
        Effect::Grant { keywords, to } => {
            let bad = [
                Keyword::CantAttack,
                Keyword::CantBlock,
                Keyword::DoesntUntap,
                Keyword::Defender,
            ];
            let harm = bad.into_iter().any(|k| keywords.contains(k));
            (*to, if harm { T::Harm } else { T::Help })
        }
        Effect::Regenerate { to } | Effect::Attach { to, .. } | Effect::DoublePt { to, .. } => {
            (*to, T::Help)
        }
        Effect::Untap { to } => (*to, T::Untap),
        Effect::Tap { to } => (*to, T::Tap),
        Effect::DealDamage { amount, to }
        | Effect::DealDamageDivided { amount, to }
        | Effect::DealDamageEvenly { amount, to }
        | Effect::DamageFrom { amount, to, .. } => (
            *to,
            if matches!(amount, antikythera_core::card::Num::ThatMuch) {
                T::DamagePaid
            } else {
                T::Damage(amount.hint())
            },
        ),
        Effect::Fight { b, .. } => (*b, T::Damage(3)),
        Effect::Destroy { to }
        | Effect::DestroyNoRegen { to }
        | Effect::GainControl { of: to, .. }
        | Effect::Counter { to, .. }
        | Effect::CounterUnlessPays { to, .. }
        | Effect::Exile { what: to }
        | Effect::ExileLinked { what: to, .. }
        | Effect::ExileUntilHost { what: to, .. }
        | Effect::PutInLibrary { what: to, .. }
        | Effect::PutInGraveyard { what: to } => (*to, T::Remove),
        Effect::ReturnToHand { what } => (*what, T::ToHand),
        Effect::ReturnToBattlefield { what, .. } => (*what, T::ToBattlefield),
        Effect::DrawCards { count, who } => (*who, T::Player(CARD * int(count.hint()))),
        Effect::CreateToken { count, who, .. } => (*who, T::Player(8 * int(count.hint()))),
        Effect::GainLife { amount, who } => (*who, T::Player(int(amount.hint()))),
        Effect::AddEnergy { count, who } | Effect::Scry { count, who } => {
            (*who, T::Player(2 * int(count.hint())))
        }
        Effect::Surveil { count } => (Recipient::You, T::Player(2 * int(count.hint()))),
        Effect::ExtraTurns { who, .. } => (*who, T::Player(4 * CARD)),
        // Their turn, played against them.
        Effect::ControlPlayer { who, .. } => (*who, T::Player(-4 * CARD)),
        Effect::LoseLife { amount, who } => (*who, T::Player(-2 * int(amount.hint()))),
        Effect::LoseHalfLife { who } => (*who, T::Player(-2 * CARD)),
        Effect::LoseGame { who } => (*who, T::Player(-1_000)),
        Effect::Mill { who, .. } | Effect::RevealHand { who } => (*who, T::Player(-1)),
        Effect::Discard { count, who } | Effect::DiscardRandom { count, who } => {
            (*who, T::Player(-8 * int(count.hint())))
        }
        Effect::DiscardChosen { who, .. } | Effect::SacrificeChosen { who, .. } => {
            (*who, T::Player(-8))
        }
        Effect::AddPoison { count, who, .. } => (*who, T::Player(-4 * int(count.hint()))),
        Effect::ExileGraveyard { who, .. } => (*who, T::Player(-2)),
        _ => return None,
    })
}

/// Whether `to` is, or includes, target `i`.
fn names_target(to: Recipient, i: usize) -> bool {
    match to {
        Recipient::Target(n) | Recipient::YouAndTarget(n) | Recipient::SourceAndTarget(n) => n == i,
        Recipient::Targets(first, count) | Recipient::RandomTarget(first, count) => {
            let first = usize::from(first);
            i >= first && (count == u8::MAX || i < first + usize::from(count))
        }
        Recipient::TargetsWhere(first, _) => i >= usize::from(first),
        _ => false,
    }
}

/// Whether `to` is any target at all.
fn is_target(to: Recipient) -> bool {
    matches!(
        to,
        Recipient::Target(_)
            | Recipient::YouAndTarget(_)
            | Recipient::SourceAndTarget(_)
            | Recipient::Targets(..)
            | Recipient::RandomTarget(..)
            | Recipient::TargetsWhere(..)
    )
}

/// What a spell or ability does to one of its targets, all its effects
/// together.
#[derive(Copy, Clone, Default)]
#[allow(clippy::struct_excessive_bools)] // independent things done to it
pub(crate) struct Impact {
    /// Some effect judged here acts on the target.
    known: bool,
    points: i32,
    helps: bool,
    harms: bool,
    damage: u32,
    /// The damage is the energy paid (and so a choice).
    paid: bool,
    shrink: u32,
    removes: bool,
    to_hand: bool,
    returns: bool,
    taps: bool,
    untaps: bool,
    /// Energy the same effects give first.
    energy: u32,
    pays_energy: bool,
}

impl Impact {
    /// The impact on target `index`. `splits` says where each part of a
    /// set of modes starts (`GameState::mode_splits_of`): every part
    /// numbers its own targets from 0.
    pub(crate) fn on(effects: &[Effect], splits: &[(usize, usize)], index: usize) -> Impact {
        let mut out = Impact::default();
        out.collect(effects, splits, Some(index));
        if !out.known {
            // No effect names the target by its number: take what is done
            // to any target.
            out.collect(effects, splits, None);
        }
        out
    }

    fn collect(&mut self, effects: &[Effect], splits: &[(usize, usize)], index: Option<usize>) {
        for (k, e) in effects.iter().enumerate() {
            let first = splits
                .iter()
                .rev()
                .find(|(from, _)| *from <= k)
                .map_or(0, |(_, target)| *target);
            e.visit(&mut |e| {
                match e {
                    Effect::PayEnergy(PAY_ANY_ENERGY) => self.pays_energy = true,
                    Effect::AddEnergy {
                        count,
                        who: Recipient::You,
                    } => self.energy = count.hint(),
                    _ => {}
                }
                let hit = |to| {
                    index.map_or_else(
                        || is_target(to),
                        |i| i >= first && names_target(to, i - first),
                    )
                };
                // The one fighting is on our side, the one fought is not.
                if let Effect::Fight { a, .. } = e
                    && index.is_some()
                    && hit(*a)
                {
                    self.add(Touch::Help);
                }
                if let Some((to, what)) = touch(e)
                    && hit(to)
                {
                    self.add(what);
                }
            });
        }
    }

    fn add(&mut self, what: Touch) {
        self.known = true;
        match what {
            Touch::Player(n) => self.points += n,
            Touch::Help | Touch::Grow(_) => self.helps = true,
            Touch::Harm => self.harms = true,
            Touch::Damage(n) => self.damage += n,
            Touch::DamagePaid => self.paid = true,
            Touch::Shrink(n) => self.shrink += n,
            Touch::Remove => self.removes = true,
            Touch::ToHand => self.to_hand = true,
            Touch::ToBattlefield => self.returns = true,
            Touch::Tap => self.taps = true,
            Touch::Untap => self.untaps = true,
        }
    }

    /// The damage it deals, as far as `me` can tell ahead.
    fn damage_by(&self, state: &GameState, me: PlayerId) -> u32 {
        if !self.paid {
            self.damage
        } else if self.pays_energy {
            self.damage + self.energy + state.player(me).energy
        } else {
            self.damage + 3
        }
    }

    /// Worth of `t` as the target, to `me`: above 0 is worth doing, and
    /// [`NEVER`] is harm to one's own side.
    pub(crate) fn score(&self, state: &GameState, me: PlayerId, t: Target) -> i32 {
        match t {
            Target::Player(p) => self.player_score(state, me, p),
            Target::Object(id) => self.object_score(state, me, id),
        }
    }

    fn player_score(&self, state: &GameState, me: PlayerId, p: PlayerId) -> i32 {
        let damage = self.damage_by(state, me);
        let mine = p == me;
        if !mine && damage > 0 && int(damage) >= state.player(p).life {
            return 1_000;
        }
        if damage > 0 || !self.known || (self.points == 0 && !self.helps) {
            // Face damage: modest unless it ends the game.
            return if mine { NEVER } else { 1 };
        }
        if self.helps && self.points <= 0 {
            return if mine { 1 } else { NEVER };
        }
        // A card is about three points of a creature's value.
        let worth = (self.points.abs() + 2) / 3;
        if (self.points > 0) == mine {
            worth
        } else {
            NEVER
        }
    }

    fn object_score(&self, state: &GameState, me: PlayerId, id: ObjId) -> i32 {
        let Some(o) = state.objects.get(id) else {
            return 0;
        };
        let mine = o.controller == me;
        let mana_value = || int(state.mana_value(o));
        match o.zone {
            Zone::Stack => {
                // A spell already being dealt with needs no second answer.
                let answered = || {
                    state.stack.iter().any(|s| {
                        let other = &state.objects[*s];
                        *s != id
                            && other.controller == me
                            && other.targets.contains(&Target::Object(id))
                    })
                };
                return if !(self.removes || self.to_hand) {
                    if mine { -1 } else { 0 }
                } else if mine {
                    NEVER
                } else if answered() {
                    0
                } else {
                    mana_value() + 2
                };
            }
            Zone::Graveyard => {
                return match (self.returns || self.to_hand, mine) {
                    (true, true) => mana_value() + 2,
                    (true, false) | (false, true) => NEVER,
                    (false, false) => 1,
                };
            }
            _ => {}
        }
        if !self.known {
            return if mine { -1 } else { 0 };
        }
        if self.removes && self.returns {
            // Exiled and returned.
            return if mine { 0 } else { -1 };
        }
        let c = state
            .characteristics(id)
            .expect("a target that exists has characteristics");
        let worth = if c.is_creature() {
            value(&c)
        } else {
            mana_value().max(1)
        };
        let loss = self.loss(state, me, id, &c);
        if self.hurts() {
            return match (mine, loss) {
                (true, _) => NEVER,
                (false, Loss::Gone) => worth + 2,
                (false, Loss::Tapped) => worth / 2 + 1,
                // Damage that does not kill: nearly worthless.
                (false, Loss::Little) => 0,
            };
        }
        if !mine {
            return NEVER;
        }
        if self.untaps && !self.helps {
            return if o.tapped { worth } else { 0 };
        }
        // Prefer a creature currently in combat.
        let in_combat = state.combat.as_ref().is_some_and(|cb| cb.is_in_combat(id));
        worth.max(1) + if in_combat { 10 } else { 0 }
    }

    fn hurts(&self) -> bool {
        self.removes
            || self.to_hand
            || self.harms
            || self.taps
            || self.paid
            || self.damage > 0
            || self.shrink > 0
    }

    fn loss(&self, state: &GameState, me: PlayerId, id: ObjId, c: &Characteristics) -> Loss {
        let o = &state.objects[id];
        if self.removes || self.to_hand {
            return Loss::Gone;
        }
        let damage = self.damage_by(state, me);
        if c.is_creature() {
            let left = c.toughness() - int(o.damage) - int(self.shrink);
            if c.toughness() <= int(self.shrink)
                || ((damage > 0 || self.shrink > 0)
                    && !c.has(Keyword::Indestructible)
                    && int(damage) >= left)
            {
                return Loss::Gone;
            }
        } else if c.is_planeswalker() && damage > 0 && damage >= o.counters(CounterKind::Loyalty) {
            return Loss::Gone;
        }
        if self.taps && !o.tapped {
            return Loss::Tapped;
        }
        Loss::Little
    }
}

enum Loss {
    Gone,
    Tapped,
    Little,
}

/// An Aura, judged by the sign of its P/T change (or a granted keyword;
/// taking control counts as removal).
pub(crate) fn aura_impact(def: &CardDef) -> Impact {
    let delta: i32 = def
        .abilities
        .iter()
        .filter_map(|a| match a {
            AbilityDef::Static(sa) => Some(sa),
            _ => None,
        })
        .flat_map(|sa| sa.parts.iter())
        .map(|m| match m {
            Modification::ModifyPt { power, toughness } => power + toughness,
            Modification::AddKeywords(_) => 1,
            Modification::RemoveAllAbilities | Modification::Control => -1,
            _ => 0,
        })
        .sum();
    Impact {
        known: delta != 0,
        helps: delta > 0,
        removes: delta < 0,
        ..Impact::default()
    }
}

/// A spell or ability with targets yet to be chosen.
pub(crate) struct Aimed<'a> {
    /// The permanent whose ability it is ("another target creature").
    pub source: Option<ObjId>,
    pub specs: &'a [TargetSpec],
    pub effects: &'a [Effect],
    pub splits: &'a [(usize, usize)],
    /// An Aura spell's effect on what it enchants.
    pub aura: Option<Impact>,
    /// What is sacrificed to pay for it, and so no target.
    pub gone: Option<ObjId>,
}

impl Aimed<'_> {
    /// What its best targets are worth to `me`, chosen by `actor`: 0 if
    /// none is worth it, `None` if a target it must have does `me` harm. With `quick`, any worthwhile target of each
    /// kind will do.
    pub(crate) fn worth(
        &self,
        state: &GameState,
        me: PlayerId,
        actor: PlayerId,
        quick: bool,
    ) -> Option<i32> {
        let mut total = 0;
        for (i, spec) in self.specs.iter().enumerate() {
            let base = state.pool.base_spec(*spec);
            let optional = matches!(spec, TargetSpec::UpTo(_) | TargetSpec::Many(_));
            let impact = self
                .aura
                .unwrap_or_else(|| Impact::on(self.effects, self.splits, i));
            let mut best = None;
            let either = matches!(
                base,
                TargetSpec::SpellOr(_) | TargetSpec::SpellNonlandOrGraveyard
            );
            let stack: &[ObjId] = if either || base.is_spell() {
                &state.stack
            } else {
                &[]
            };
            let board: &[ObjId] = if base.is_spell() || base.is_graveyard() {
                &[]
            } else {
                &state.battlefield
            };
            let graves = state
                .players_in_game()
                .filter(|_| base.is_graveyard())
                .flat_map(|p| state.player(p).graveyard.iter());
            let candidates = board
                .iter()
                .chain(stack)
                .chain(graves)
                .map(|o| Target::Object(*o))
                .chain(
                    state
                        .players_in_game()
                        .filter(|_| !base.is_spell())
                        .map(Target::Player),
                );
            for t in candidates {
                if self.gone.is_some_and(|id| t == Target::Object(id)) {
                    continue;
                }
                if !state.is_legal_target_for(actor, *spec, t, self.source) {
                    continue;
                }
                let s = impact.score(state, me, t);
                if best.is_none_or(|b| s > b) {
                    best = Some(s);
                }
                if quick && s > 0 {
                    break;
                }
            }
            match best {
                Some(s) if s > 0 => total += s,
                Some(s) if s < -1 && !optional => return None,
                _ => {}
            }
        }
        Some(total)
    }
}

/// The mana a player's permanents make in a turn, as far as a glance tells.
#[derive(Default)]
pub(crate) struct Sources {
    pub total: u32,
    /// Permanents that make each color.
    of: [u32; 5],
}

impl Sources {
    pub(crate) fn of(state: &GameState, p: PlayerId) -> Sources {
        Sources::among(state, p, |_| true)
    }

    /// Those that could still be tapped now.
    fn untapped(state: &GameState, p: PlayerId) -> Sources {
        Sources::among(state, p, |id| !state.objects[id].tapped)
    }

    fn among(state: &GameState, p: PlayerId, which: impl Fn(ObjId) -> bool) -> Sources {
        let mut out = Sources::default();
        for id in state.permanents_of(p).filter(|id| which(*id)) {
            let Some(c) = state.characteristics(id) else {
                continue;
            };
            let mut makes = [false; 5];
            let mut amount = 0;
            for color in c.land_mana() {
                makes[color as usize] = true;
                amount = 1;
            }
            for ability in &c.abilities {
                let a = match state.pool.ability(*ability) {
                    AbilityDef::Activated(a) => a,
                    AbilityDef::TapForMana(mana) => {
                        amount = amount.max(1);
                        match mana {
                            Mana::Colored(color) => makes[*color as usize] = true,
                            Mana::Colorless => {}
                            Mana::Any | Mana::Chosen => makes = [true; 5],
                        }
                        continue;
                    }
                    _ => continue,
                };
                // A Treasure's mana is there once.
                if !a.is_mana_ability() || a.cost.sacrifice.is_some() || !a.cost.mana.is_empty() {
                    continue;
                }
                for e in a.effects.iter().filter(|e| e.adds_mana()) {
                    let list: &[Mana] = match e {
                        Effect::AddMana(list) => {
                            amount = amount.max(u32::try_from(list.len()).unwrap_or(1));
                            list
                        }
                        Effect::AddManaOneOf(list) => list,
                        _ => &[Mana::Any],
                    };
                    amount = amount.max(1);
                    for mana in list {
                        match mana {
                            Mana::Colored(color) => makes[*color as usize] = true,
                            Mana::Colorless => {}
                            Mana::Any | Mana::Chosen => makes = [true; 5],
                        }
                    }
                }
            }
            out.total += amount;
            for (n, made) in out.of.iter_mut().zip(makes) {
                *n += u32::from(made);
            }
        }
        out
    }
}

/// Whether `p` has mana for an X of at least 1 in `cost`.
pub(crate) fn affords_x(state: &GameState, p: PlayerId, cost: &ManaCost) -> bool {
    let have = Sources::untapped(state, p).total + state.unspent_mana(p);
    have >= cost.mana_value_x(1)
}

/// The mana an ability makes its controller pay or lose the game: the
/// delayed trigger of a Pact.
fn pay_or_lose(state: &GameState, ability: AbilityId) -> Option<&ManaCost> {
    let mut cost = None;
    let mut loses = false;
    state.pool.ability(ability).visit(&mut |e| match e {
        Effect::Pay { mana, .. } | Effect::UnlessPays { mana, .. } => cost = Some(mana),
        Effect::LoseGame {
            who: Recipient::You,
        } => loses = true,
        _ => {}
    });
    cost.filter(|_| loses)
}

/// The mana `effects` will make their controller pay later or lose the
/// game.
pub(crate) fn debt<'a>(state: &'a GameState, effects: &[Effect]) -> Option<&'a ManaCost> {
    effects.iter().find_map(|e| match e {
        Effect::Delayed { ability, .. } => pay_or_lose(state, *ability),
        _ => None,
    })
}

/// Whether `p` could pay `new` at their next upkeep along with what they
/// owe then already.
pub(crate) fn can_owe(state: &GameState, p: PlayerId, new: &ManaCost) -> bool {
    let sources = Sources::of(state, p);
    let mut total = 0;
    let mut colored = [0; 5];
    let owed = state
        .delayed_triggers
        .iter()
        .filter(|t| t.controller == p)
        .filter_map(|t| pay_or_lose(state, t.ability.ability))
        .chain(
            // A Pact cast and yet to resolve.
            state
                .stack
                .iter()
                .filter(|id| state.objects[**id].controller == p)
                .filter_map(|id| debt(state, state.effects_of(*id))),
        );
    for cost in owed.chain([new]) {
        total += cost.mana_value();
        for (sum, n) in colored.iter_mut().zip(cost.requirements(0).colored) {
            *sum += n;
        }
    }
    sources.total >= total && colored.iter().zip(sources.of).all(|(n, have)| *n <= have)
}

/// Whether `c` casts a spell that will lose `p` the game for want of mana
/// at their next upkeep.
pub(crate) fn ruinous(state: &GameState, p: PlayerId, c: &Choice) -> bool {
    c.card()
        .and_then(|id| state.def_of(id))
        .and_then(|def| def.spell_ability())
        .and_then(|(_, effects)| debt(state, effects))
        .is_some_and(|cost| !can_owe(state, p, cost))
}

/// Whether it is `p`'s upkeep and they have yet to pay such a debt: their
/// mana is spoken for.
pub(crate) fn owes_now(state: &GameState, p: PlayerId) -> bool {
    state.active_player == p
        && state.step == antikythera_core::turn::Step::Upkeep
        && (state
            .delayed_triggers
            .iter()
            .any(|t| t.controller == p && pay_or_lose(state, t.ability.ability).is_some())
            || state.stack.iter().any(|id| {
                let o = &state.objects[*id];
                o.controller == p
                    && o.ability
                        .is_some_and(|a| pay_or_lose(state, a.ability).is_some())
            }))
}

/// What it costs `p` to lose permanent `id`, in points.
fn permanent_cost(state: &GameState, p: PlayerId, id: ObjId) -> i32 {
    let Some(c) = state.characteristics(id) else {
        return 0;
    };
    if c.is_land() {
        return 15;
    }
    if c.is_creature() {
        return (3 * value(&c)).max(4);
    }
    let makes_mana = state
        .objects
        .get(id)
        .is_some_and(|o| state.flags_of(o).has_mana_ability());
    if makes_mana && Sources::of(state, p).total < 7 {
        12
    } else {
        5
    }
}

/// What `p` gives up, mana aside, to activate `a` of `source`, in points:
/// `Ok` the cost, `Err` the part of it that could be judged when some
/// other part could not.
pub(crate) fn activation_cost(
    state: &GameState,
    p: PlayerId,
    source: ObjId,
    a: &ActivatedAbility,
    sacrifice: Option<ObjId>,
) -> Result<i32, i32> {
    let cost = &a.cost;
    let mut points = 0;
    let unknown = cost.crew > 0
        || cost.tap_power
        || cost.exile_cards.is_some()
        || cost.exile_pips.is_some()
        || cost.exile_hand
        || cost.discard_hand
        || cost.discard_x
        || cost.sacrifice_all.is_some()
        || cost.blight > 0
        || cost.behold.is_some()
        || cost.evidence > 0
        || cost.forage
        || cost.craft.is_some();
    if cost.life > 0 {
        let left = state.player(p).life - int(cost.life);
        let each = match left {
            10.. => 2,
            5.. => 4,
            2.. => 6,
            // Never the last of it.
            _ => 1_000_000,
        };
        points += each * int(cost.life);
    }
    let lost = match &cost.sacrifice {
        Some(SacCost::This) => Some(source),
        Some(_) => sacrifice,
        None => None,
    };
    if cost.sacrifice.is_some() {
        points += match cost.chosen {
            ChosenCost::Sacrifice | ChosenCost::Exile => {
                // Not yet chosen: something small.
                lost.map_or(6, |id| permanent_cost(state, p, id)) * int(cost.count.max(1))
            }
            ChosenCost::Return => 4,
            ChosenCost::Tap | ChosenCost::Unattach | ChosenCost::Untap => 0,
        };
    }
    if cost.exile_this {
        points += permanent_cost(state, p, source);
    }
    points += 8 * int(cost.discard) + int(cost.energy);
    if let Some((_, n)) = cost.remove_counters {
        points += 2 * int(n);
    }
    if cost.discard_self || (a.from_hand && cost.exile_self) {
        // The card itself (cycling, channel): kept while it can be used
        // soon.
        let have = Sources::of(state, p).total;
        let useful = state.def_of(source).is_none_or(|d| {
            if d.is_land() {
                have < 5
            } else {
                d.mana_cost.mana_value() <= have + 1
            }
        });
        points += if useful { 2 * CARD } else { 2 };
    }
    if unknown { Err(points) } else { Ok(points) }
}

/// Whether `p`'s library holds a card `filter` finds.
fn in_library(state: &GameState, p: PlayerId, filter: &antikythera_core::card::ObjFilter) -> bool {
    state.player(p).library.iter().any(|id| {
        let o = &state.objects[*id];
        filter.matches_characteristics(&state.zone_characteristics(*id, o))
    })
}

/// What an untargeted ability gains its controller, in points, and
/// whether it puts a land onto the battlefield.
pub(crate) fn untargeted_gain(state: &GameState, p: PlayerId, effects: &[Effect]) -> (i32, bool) {
    let mut gain = 0;
    let mut ramps = false;
    let me = state.player(p);
    let foe = state.player(state.opponent(p));
    for top in effects {
        top.visit(&mut |e| {
            if let Effect::Search {
                filter,
                to,
                who: Recipient::You,
                name,
                ..
            } = e
            {
                if name.is_none() && !in_library(state, p, filter) {
                    return;
                }
                gain += match to {
                    SearchTo::Battlefield { .. } | SearchTo::BattlefieldAndHand => {
                        ramps = true;
                        3 * CARD
                    }
                    SearchTo::Hand | SearchTo::HandOrBattlefield | SearchTo::HandOrGraveyard => {
                        2 * CARD
                    }
                    _ => CARD / 2,
                };
                return;
            }
            let Some((to, what)) = touch(e) else {
                return;
            };
            gain += match (to, what) {
                (Recipient::You, Touch::Player(n)) => match e {
                    Effect::GainLife { .. } if me.life < 10 => 2 * n,
                    // Not the last cards of the library.
                    Effect::DrawCards { count, .. }
                        if me.library.len() < 10 + count.hint() as usize =>
                    {
                        -1_000
                    }
                    Effect::Mill { .. } => 0,
                    _ => n,
                },
                (Recipient::EachOpponent, Touch::Player(n)) => -n,
                (Recipient::EachOpponent, Touch::Damage(n)) => {
                    if int(n) >= foe.life {
                        1_000
                    } else {
                        2 * int(n)
                    }
                }
                (Recipient::You, Touch::Damage(n)) => -2 * int(n),
                (
                    Recipient::Source
                    | Recipient::EachCreatureYouControl
                    | Recipient::EachPermanentYouControl,
                    Touch::Grow(n),
                ) => 4 * int(n),
                (Recipient::Source, Touch::Remove | Touch::ToHand) => -CARD,
                _ => 0,
            };
        });
    }
    (gain, ramps)
}
