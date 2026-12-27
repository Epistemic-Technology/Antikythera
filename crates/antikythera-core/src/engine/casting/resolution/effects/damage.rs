//! Damage dealt as an effect resolves (CR 120): by the source, by one
//! permanent to another (fight, bite), divided among targets or shared evenly.

use super::on_battlefield;
use crate::card::{Effect, Num, Recipient};
use crate::engine::casting::EffectCtx;
use crate::event::Event;
use crate::ids::ObjId;
use crate::state::{DamageAssignment, GameState, Target, Zone};
use smallvec::SmallVec;

impl GameState {
    /// `Effect::DealDamage`.
    pub(in crate::engine::casting) fn deal_damage_effect(
        &mut self,
        ctx: &EffectCtx,
        amount: Num,
        to: Recipient,
    ) {
        let excess_away = self
            .this_way
            .as_ref()
            .is_some_and(|l| l.excess_to_controller);
        let recipients = self.damage_recipients(ctx, to);
        for t in recipients {
            let n = self.damage_amount(ctx, amount, t);
            // CR 120.4a: "Excess damage is dealt to that
            // creature's controller instead"; from a source with
            // deathtouch (Pestilent Spirit's spells) all but 1.
            if excess_away
                && let Target::Object(id) = t
                && let Some(c) = self.characteristics(id)
                && c.is_creature()
                && self
                    .objects
                    .get(id)
                    .is_some_and(|o| o.zone == Zone::Battlefield)
            {
                let deathtouch = self
                    .characteristics_or_lki(ctx.source)
                    .is_some_and(|s| s.has(crate::card::Keyword::Deathtouch))
                    || (((self.pool.stack_grants && self.cost_change_sources > 0)
                        || !self.spell_gains.is_empty())
                        && self
                            .stack_spell_keywords(ctx.source)
                            .contains(crate::card::Keyword::Deathtouch));
                let lethal = self.lethal_left(id, &c, deathtouch);
                let ctl = self.objects[id].controller;
                self.deal_damage(ctx.source, t, n.min(lethal), false);
                if n > lethal {
                    self.deal_damage(ctx.source, Target::Player(ctl), n - lethal, false);
                }
                continue;
            }
            self.deal_damage(ctx.source, t, n, false);
        }
    }

    /// What an `Effect::DealDamage` or `Effect::DamageFrom` to `to` deals
    /// damage to.
    fn damage_recipients(&mut self, ctx: &EffectCtx, to: Recipient) -> SmallVec<[Target; 2]> {
        // Damage "to defending player" is printed today as "to the
        // player or planeswalker that creature is attacking" (Raid
        // Bombardment).
        if to == Recipient::DefendingPlayer
            && let Some(at) = ctx.trigger_obj.and_then(|a| self.attacked_by(a))
        {
            return at;
        }
        self.recipients(ctx, to)
    }

    /// How much an `Effect::DealDamage` of `amount` deals to `t`: "deals
    /// damage to each player equal to the number of nonbasic lands that
    /// player controls" is read for each player.
    fn damage_amount(&mut self, ctx: &EffectCtx, amount: Num, t: Target) -> u32 {
        let Target::Player(p) = t else {
            return self.eval_num(amount, ctx);
        };
        let was = self.acting();
        self.set_acting(Some(p));
        let n = self.eval_num(amount, ctx);
        self.set_acting(was);
        n
    }

    /// Lists the damage the instructions `run` deal at once
    /// (`GameState::damage_ahead`), for a shield whose player chooses which
    /// of it is prevented or redirected (CR 615.7). Damage to a recipient
    /// picked at random or as it is dealt isn't known yet, and is left out.
    #[cold]
    #[inline(never)]
    pub(in crate::engine::casting) fn announce_damage(&mut self, ctx: &EffectCtx, run: &[Effect]) {
        // Asking who is damaged isn't the instruction itself: "them" stays
        // what it was.
        let group = self.this_way.as_ref().map(|l| l.group.clone());
        let mut ahead: Vec<(Target, u32)> = Vec::new();
        for e in run {
            match e {
                Effect::DealDamage {
                    to:
                        Recipient::BatchOne { .. }
                        | Recipient::RandomTarget(..)
                        | Recipient::RandomOf(_),
                    ..
                } => {}
                Effect::DealDamage { amount, to } => {
                    for t in self.damage_recipients(ctx, *to) {
                        let n = self.damage_amount(ctx, *amount, t);
                        ahead.push((t, n));
                    }
                }
                Effect::DealDamageDivided { to, .. } => ahead.extend(Self::divided(ctx, *to)),
                Effect::DealDamageEvenly { amount, to } => {
                    let ts = self.recipients(ctx, *to);
                    let n = u32::try_from(ts.len()).unwrap_or(u32::MAX);
                    if let Some(each) = self.eval_num(*amount, ctx).checked_div(n) {
                        ahead.extend(ts.into_iter().map(|t| (t, each)));
                    }
                }
                _ => {}
            }
        }
        if let (Some(log), Some(group)) = (&mut self.this_way, group) {
            log.group = group;
        }
        self.damage_ahead = ahead
            .into_iter()
            .filter(|(_, n)| *n > 0)
            .map(|(target, amount)| DamageAssignment {
                source: ctx.source,
                target,
                amount,
            })
            .collect();
    }

    /// "The player or planeswalker it's attacking" for the attacker `id`:
    /// empty where there is none, `None` for a creature that hasn't
    /// attacked this combat. One that left the battlefield was attacking
    /// what it last attacked (CR 608.2h); one that left combat but not the
    /// battlefield attacks nothing (Fathom Fleet Swordjack's ruling). A
    /// battle is neither (Raid Bombardment's), nor is a planeswalker that
    /// has left the battlefield or stopped being one.
    fn attacked_by(&self, id: ObjId) -> Option<SmallVec<[Target; 2]>> {
        let combat = self.combat.as_ref()?;
        let at = if let Some(a) = combat.attacker(id) {
            a.attacking
        } else {
            let a = combat.left_attackers.iter().rfind(|a| a.id == id)?;
            if combat.gone.iter().all(|g| g.id != id) {
                return Some(SmallVec::new());
            }
            a.attacking
        };
        let there = match at {
            Target::Player(_) => true,
            Target::Object(pw) => {
                on_battlefield(self, at).is_some()
                    && self
                        .characteristics(pw)
                        .is_some_and(|c| c.is_planeswalker())
            }
        };
        Some(there.then_some(at).into_iter().collect())
    }

    /// `Effect::DealDamageEvenly`.
    pub(in crate::engine::casting) fn deal_damage_evenly_effect(
        &mut self,
        ctx: &EffectCtx,
        amount: Num,
        to: Recipient,
    ) {
        // Fireball: only the targets still legal share it.
        let ts = self.recipients(ctx, to);
        let n = u32::try_from(ts.len()).unwrap_or(u32::MAX);
        if let Some(each) = self.eval_num(amount, ctx).checked_div(n)
            && each > 0
        {
            for t in ts {
                self.deal_damage(ctx.source, t, each, false);
            }
        }
    }

    /// `Effect::Fight`.
    pub(in crate::engine::casting) fn fight_effect(
        &mut self,
        ctx: &EffectCtx,
        a: Recipient,
        b: Recipient,
    ) {
        // "Create a Monster Role token attached to target creature
        // you control. When you do, that creature fights ..."
        // (Curse of the Werefox): the creature the Role just
        // created is on. Only a creature fights (CR 701.14a).
        let host = |st: &GameState, t: Option<Target>| match t {
            Some(Target::Object(id))
                if st.characteristics(id).is_some_and(|c| !c.is_creature()) =>
            {
                st.objects
                    .get(id)
                    .and_then(|o| o.attached_to)
                    .map(Target::Object)
                    .or(t)
            }
            _ => t,
        };
        let x = self.recipients(ctx, a).first().copied();
        let x = host(self, x);
        let y = self.recipients(ctx, b).first().copied();
        if let (Some(x), Some(y)) = (
            x.and_then(|t| on_battlefield(self, t)),
            y.and_then(|t| on_battlefield(self, t)),
        ) {
            self.fight(x, y);
        }
    }

    /// CR 701.14a: the creatures `x` and `y` fight each other. If either is
    /// no longer a creature, neither does (CR 701.14b).
    pub(in crate::engine::casting) fn fight(&mut self, x: ObjId, y: ObjId) {
        let power = |st: &GameState, id| {
            st.characteristics(id)
                .filter(crate::state::Characteristics::is_creature)
                .map(|c| u32::try_from(c.power).unwrap_or(0))
        };
        let (Some(px), Some(py)) = (power(self, x), power(self, y)) else {
            return;
        };
        if x == y {
            // CR 701.14c: twice its power, dealt at once.
            self.deal_damage(x, Target::Object(x), px.saturating_mul(2), false);
        } else {
            self.deal_damage(x, Target::Object(y), px, false);
            self.deal_damage(y, Target::Object(x), py, false);
        }
        // "Whenever a creature you control fights" (CR 701.14).
        for id in [x, y].into_iter().take(if x == y { 1 } else { 2 }) {
            if let Some(player) = self.objects.get(id).map(|o| o.controller) {
                self.emit(Event::Acted {
                    player,
                    obj: Some(id),
                    action: crate::card::KeywordAction::Fights,
                    n: 1,
                });
            }
        }
    }

    /// `Effect::ToughnessEachOther`.
    pub(in crate::engine::casting) fn toughness_each_other_effect(
        &mut self,
        ctx: &EffectCtx,
        a: Recipient,
        b: Recipient,
    ) {
        let x = self.recipients(ctx, a).first().copied();
        let y = self.recipients(ctx, b).first().copied();
        if let (Some(x), Some(y)) = (
            x.and_then(|t| on_battlefield(self, t)),
            y.and_then(|t| on_battlefield(self, t)),
        ) && x != y
        {
            let tx = self.characteristics(x).map_or(0, |c| c.toughness.max(0));
            let ty = self.characteristics(y).map_or(0, |c| c.toughness.max(0));
            self.deal_damage(x, Target::Object(y), u32::try_from(tx).unwrap_or(0), false);
            self.deal_damage(y, Target::Object(x), u32::try_from(ty).unwrap_or(0), false);
        }
    }

    /// `Effect::Bite` whose source is its recipient.
    pub(in crate::engine::casting) fn bite_self_effect(
        &mut self,
        ctx: &EffectCtx,
        source: Recipient,
        twice: bool,
    ) {
        // "Each creature deals damage to itself equal to its power"
        // (Solar Blaze): each one its own recipient.
        let sources: SmallVec<[ObjId; 2]> = self
            .recipients(ctx, source)
            .into_iter()
            .filter_map(|t| on_battlefield(self, t))
            .collect();
        for x in sources {
            let p = self.characteristics(x).map_or(0, |c| c.power.max(0));
            let p = u32::try_from(p).unwrap_or(0);
            let p = if twice { p.saturating_mul(2) } else { p };
            self.deal_damage(x, Target::Object(x), p, false);
        }
    }

    /// `Effect::Bite`.
    pub(in crate::engine::casting) fn bite_effect(
        &mut self,
        ctx: &EffectCtx,
        source: Recipient,
        to: Recipient,
        twice: bool,
    ) {
        // CR 608.2b: an illegal target is unaffected. If the
        // creature is no longer a legal target it deals no damage;
        // if the recipient is illegal there is nothing to damage.
        let to_all = self.recipients(ctx, to);
        if to_all.is_empty() {
            return;
        }
        // "Target creature you control deals damage equal to its
        // power to each other creature": "other" is other than the
        // creature dealing the damage.
        let other = matches!(to, Recipient::Group(n)
            if self.pool.filter(n).relation == crate::card::Relation::Other);
        // CR 608.2h: the ability's source (or the triggering object)
        // that has left the battlefield still deals the damage, its
        // power as it last existed ("When this creature dies, it
        // deals damage equal to its power to any target").
        let mut sources: SmallVec<[ObjId; 2]> = self
            .recipients(ctx, source)
            .into_iter()
            .filter_map(|t| on_battlefield(self, t))
            .collect();
        if sources.is_empty() {
            let left = match source {
                Recipient::Source => Some(ctx.source),
                Recipient::TriggeringObject | Recipient::SameObject => ctx.trigger_obj,
                Recipient::Granter => self.this_way.as_ref().and_then(|l| l.granter),
                // "If the enchanted creature leaves the battlefield before
                // [the] ability resolves, use its power as it last existed"
                // (Pain for All's ruling).
                Recipient::Attached => self.attached_or_was(ctx.source),
                _ => None,
            };
            sources.extend(left.filter(|o| {
                self.lki.contains_key(o)
                    && self
                        .objects
                        .get(*o)
                        .is_none_or(|x| x.zone != Zone::Battlefield)
            }));
        }
        // "Exile target creature card from a graveyard. That card deals
        // damage equal to its power" (Selfless Exorcist): the card where it
        // now is, a source as any object is (CR 120.1).
        if sources.is_empty()
            && let Recipient::Target(n) = source
            && ctx.legal.get(n).copied().unwrap_or(false)
            && let Some(Target::Object(id)) = ctx.targets.get(n)
            && self
                .lki
                .get(id)
                .is_some_and(|l| l.object.zone == Zone::Graveyard)
        {
            sources.extend(
                self.current_object(*id)
                    .filter(|o| self.objects[*o].zone == Zone::Exile),
            );
        }
        // "If the creature you control has trample, excess damage is
        // dealt to that creature's controller instead." (Ram
        // Through, CR 120.4a).
        let excess_away = self
            .this_way
            .as_ref()
            .is_some_and(|l| l.excess_to_controller);
        // Dealt at once: each one's power before any of it is dealt.
        let dealers: SmallVec<[(ObjId, u32); 2]> = sources
            .into_iter()
            .map(|x| (x, self.stat_value(x, crate::card::Stat::Power)))
            .collect();
        for (x, p) in dealers {
            let p = if twice { p.saturating_mul(2) } else { p };
            for &y in &to_all {
                if other && y == Target::Object(x) {
                    continue;
                }
                if excess_away
                    && let Target::Object(id) = y
                    && let Some(c) = self.characteristics(id)
                    && c.is_creature()
                    && self
                        .objects
                        .get(id)
                        .is_some_and(|o| o.zone == Zone::Battlefield)
                {
                    let deathtouch = self
                        .characteristics_or_lki(x)
                        .is_some_and(|s| s.has(crate::card::Keyword::Deathtouch));
                    let lethal = self.lethal_left(id, &c, deathtouch);
                    let ctl = self.objects[id].controller;
                    self.deal_damage(x, y, p.min(lethal), false);
                    if p > lethal {
                        self.deal_damage(x, Target::Player(ctl), p - lethal, false);
                    }
                    continue;
                }
                self.deal_damage(x, y, p, false);
            }
        }
    }

    /// `Effect::DamageFrom`.
    pub(in crate::engine::casting) fn damage_from_effect(
        &mut self,
        ctx: &EffectCtx,
        source: Recipient,
        amount: Num,
        to: Recipient,
    ) {
        // CR 608.2h: a source that has left the battlefield still
        // deals the damage, as it last existed there ("When this
        // creature dies, it deals 1 damage to target player").
        // "Sacrifice Blazing Torch: Blazing Torch deals 2 damage
        // to any target": the sacrificed Equipment.
        let left = match source {
            // "Whenever that creature is dealt damage this turn, it deals that
            // much damage to ..." (Arcbond): dealt lethal damage, it has died.
            Recipient::TriggeringObject | Recipient::SameObject => ctx.trigger_obj,
            Recipient::Granter => self.this_way.as_ref().and_then(|l| l.granter),
            // "Damage is dealt even if that creature is also not on
            // the battlefield" (Bind the Monster's ruling).
            Recipient::Attached => self.attached_or_was(ctx.source),
            _ => None,
        };
        // "Each creature you control deals 1 damage to that
        // creature" (Case of the Gateway Express): every object of
        // a group is a source of its own damage (CR 120.3).
        let mut sources: SmallVec<[ObjId; 2]> = self
            .recipients(ctx, source)
            .into_iter()
            .filter_map(|t| on_battlefield(self, t))
            .collect();
        if !matches!(
            source,
            // "Create an X/X black Nightmare Horror creature token. It deals
            // X damage to you." (Chainer's Torment): with a token doubler,
            // each token created is a source (its ruling).
            Recipient::Group(_) | Recipient::EachCreatureYouControl | Recipient::CreatedObject
        ) {
            sources.truncate(1);
        }
        // "that spell deals damage to each opponent" (Sorcerer
        // Class): the triggering spell, still on the stack, is the
        // source; once countered, as it last existed (the card's
        // ruling).
        if sources.is_empty()
            && source == Recipient::TriggeringObject
            && let Some(o) = ctx.trigger_obj
            && self.objects.get(o).is_some_and(|x| x.zone == Zone::Stack)
        {
            sources.push(o);
        }
        if sources.is_empty() {
            sources.extend(left.filter(|o| {
                self.lki.contains_key(o)
                    && self
                        .objects
                        .get(*o)
                        .is_none_or(|x| x.zone != Zone::Battlefield)
            }));
        }
        if sources.is_empty() {
            return;
        }
        let n = self.eval_num(amount, ctx);
        let to_all = self.damage_recipients(ctx, to);
        for x in sources {
            for &y in &to_all {
                self.deal_damage(x, y, n, false);
            }
        }
    }

    /// `Effect::DamageFromEachToOwn`.
    pub(in crate::engine::casting) fn damage_from_each_to_own_effect(
        &mut self,
        ctx: &EffectCtx,
        source: Recipient,
        amount: Num,
        attached: bool,
    ) {
        // "Each creature deals 1 damage to its controller" (Rakdos
        // Charm), "each Aura attached to a creature deals 2 damage to
        // the creature it's attached to" (Aura Barbs): every object its
        // own source (CR 120.3), the recipient fixed before any damage.
        let n = self.eval_num(amount, ctx);
        let pairs: Vec<(ObjId, Target)> = self
            .recipients(ctx, source)
            .into_iter()
            .filter_map(|t| on_battlefield(self, t))
            .filter_map(|x| {
                let o = self.objects.get(x)?;
                if attached {
                    let to = o.attached_to?;
                    self.objects
                        .get(to)
                        .is_some_and(|t| t.zone == Zone::Battlefield)
                        .then_some((x, Target::Object(to)))
                } else {
                    Some((x, Target::Player(o.controller)))
                }
            })
            .collect();
        for (x, y) in pairs {
            self.deal_damage(x, y, n, false);
        }
    }
}
