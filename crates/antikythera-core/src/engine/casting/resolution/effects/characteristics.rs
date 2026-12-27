//! Continuous effects created as an effect resolves (CR 611) that change
//! what an object is: power and toughness, abilities, types, colors, and
//! protection from a choice.

use super::on_battlefield;
use crate::card::{
    AbilityDef, AbilityId, CardType, ChoiceKind, Effect, Keyword, KeywordSet, Lasting,
    Modification, Num, ObjFilter, PtValue, Recipient, Relation, Subtype, Supertype, TargetBan,
    TypeSet, Who,
};
use crate::decision::{Choice, DecisionKind};
use crate::engine::casting::EffectCtx;
use crate::ids::{ObjId, PlayerId};
use crate::mana::{Color, ColorSet};
use crate::state::{
    Affected, Chosen, ContinuousEffect, Duration, GameState, ObjKind, SpellColor, Target, Zone,
};
use smallvec::SmallVec;

impl GameState {
    /// `Effect::Pump`.
    pub(in crate::engine::casting) fn pump_effect(
        &mut self,
        ctx: &EffectCtx,
        power: i32,
        toughness: i32,
        to: Recipient,
    ) {
        for t in self.recipients(ctx, to) {
            let Some(id) = on_battlefield(self, t) else {
                continue;
            };
            self.effect_until_end_of_turn(
                ctx,
                id,
                smallvec::smallvec![Modification::ModifyPt { power, toughness }],
            );
        }
    }

    /// `Effect::Grant`.
    pub(in crate::engine::casting) fn grant_effect(
        &mut self,
        ctx: &EffectCtx,
        keywords: KeywordSet,
        to: Recipient,
    ) {
        // Asked for even if nothing is granted to them one by one: "they"
        // later in the resolution are these.
        let recipients = self.recipients(ctx, to);
        // "Creatures you control gain hexproof until end of turn and can't
        // be blocked this turn." (Glaring Spotlight): the set for each part
        // is determined independently (CR 611.2c).
        let rules = keywords.intersection(KeywordSet::RULES);
        let keywords = if !rules.is_empty()
            && self.rule_over_group(ctx, Modification::AddKeywords(rules), to)
        {
            keywords.difference(rules)
        } else {
            keywords
        };
        if keywords.is_empty() {
            return;
        }
        for t in recipients {
            // "You gain shroud until end of turn" (CR 702.18c,
            // 702.11c, 702.16).
            if let Target::Player(p) = t {
                self.grant_player(ctx, p, keywords, None);
                continue;
            }
            if let Some(id) = on_battlefield(self, t) {
                self.effect_until_end_of_turn(
                    ctx,
                    id,
                    smallvec::smallvec![Modification::AddKeywords(keywords)],
                );
            } else if let Target::Object(id) = t
                && self.objects.get(id).is_some_and(|o| o.zone == Zone::Stack)
            {
                // "If that mana is spent on a creature spell, it
                // gains haste until end of turn." (Generator
                // Servant): the permanent the spell becomes has it.
                self.spell_grants
                    .push((id, keywords, ctx.source, ctx.controller, false, None));
            }
        }
    }

    /// "Creatures without flying can't block this turn.": `rule`
    /// (of `KeywordSet::RULES`, or a blocking rule) over a group. It changes no characteristics, so
    /// it modifies the rules of the game and applies to each creature that
    /// fits at the time, one that enters later too (CR 611.2c). False if the
    /// group can only be told now, and is to be locked in.
    fn rule_over_group(&mut self, ctx: &EffectCtx, rule: Modification, to: Recipient) -> bool {
        // Durations that are about each object by itself.
        if matches!(
            self.lasting,
            Some(
                Lasting::WhileTapped
                    | Lasting::WhileCounter(_)
                    | Lasting::WhileAttached
                    | Lasting::WhileEnchanted
            )
        ) {
            return false;
        }
        let Some(filter) = self.lasting_group(ctx, to) else {
            return false;
        };
        let parts: SmallVec<[Modification; 2]> = smallvec::smallvec![rule];
        let duration = self.lasting_or(Duration::UntilEndOfTurn, ctx, ObjId::default());
        self.note_grants(&parts, duration);
        let timestamp = self.tick();
        self.effects.push(ContinuousEffect {
            source: Some(ctx.source),
            controller: ctx.controller,
            timestamp,
            duration,
            affected: Affected::Filter {
                filter,
                controller: ctx.controller,
            },
            parts,
        });
        self.cbump();
        true
    }

    /// The filter a group recipient stands for, with what this resolution
    /// knows (its targets, choices and counts) filled in, to be judged again
    /// as the layers apply. None for a group the layers can't judge.
    pub(super) fn lasting_group(&self, ctx: &EffectCtx, to: Recipient) -> Option<ObjFilter> {
        let f = match to {
            Recipient::EachCreature => {
                return Some(ObjFilter {
                    types: TypeSet::of([CardType::Creature]),
                    ..ObjFilter::default()
                });
            }
            Recipient::EachCreatureYouControl => {
                return Some(ObjFilter {
                    who: Some(Who::You),
                    types: TypeSet::of([CardType::Creature]),
                    ..ObjFilter::default()
                });
            }
            Recipient::EachPermanentYouControl => {
                return Some(ObjFilter::default().who(Who::You));
            }
            Recipient::Group(f) => self.pool.filter(f),
            _ => return None,
        };
        let mut g = self.chosen_filter_chain(f, ctx);
        // "Creatures target player controls".
        if g.that_player.is_some() {
            if g.status.that_owns || g.or.is_some() || g.controlled_by.is_some() {
                return None;
            }
            g.controlled_by = self.that_player_in(&g, ctx)?;
            g.that_player = None;
        }
        // "Other creatures" than a spell's targets, or than the ones chosen
        // ("Target opponent chooses a creature they control. Other creatures
        // they control can't block this turn.", Goblin War Cry).
        let mut but: SmallVec<[ObjId; 2]> = SmallVec::new();
        if g.relation == Relation::Other {
            if self
                .objects
                .get(ctx.source)
                .is_some_and(|o| o.zone == Zone::Stack)
            {
                but.extend(ctx.targets.iter().filter_map(|t| match t {
                    Target::Object(id) => Some(*id),
                    Target::Player(_) => None,
                }));
                but.extend(ctx.created_tokens.iter().copied());
                g.relation = Relation::Any;
            } else if !self.is_creature_on_battlefield(ctx.source) {
                return None;
            }
        }
        if g.status.unchosen {
            if let Some(l) = &self.this_way {
                but.extend(l.chosen.iter().map(|(_, id)| *id));
            }
            g.status.unchosen = false;
        }
        match but.as_slice() {
            [] => {}
            [id] if g.not_obj.is_none() => g.not_obj = Some(*id),
            _ => return None,
        }
        // What only an effect's group can judge (`group_into`).
        if g.attached_to.is_some()
            || g.combat_with.is_some()
            || g.blocked_with.is_some()
            || g.same.is_some()
            || g.enchanted
            || g.status.protector.is_some()
            || g.status.shares_chosen.is_some()
            || g.status.tapped_this_way
            || g.status.player_quals()
        {
            return None;
        }
        Some(g)
    }

    /// `Effect::GrantShared`.
    pub(in crate::engine::casting) fn grant_shared_effect(
        &mut self,
        ctx: &EffectCtx,
        keywords: KeywordSet,
        holders: &ObjFilter,
        graveyard: bool,
        to: Recipient,
    ) {
        let you = ctx.controller;
        let chars: Vec<crate::state::Characteristics> = if graveyard {
            self.player(you)
                .graveyard
                .iter()
                .filter_map(|id| {
                    let c = self.base_characteristics(&self.objects[*id]);
                    holders.matches(*id, you, &c, None, Some(you)).then_some(c)
                })
                .collect()
        } else {
            self.permanents_of(you)
                .filter_map(|id| {
                    self.characteristics(id).filter(|c| {
                        holders.matches(id, you, c, Some(ctx.source), Some(you))
                            && self.status_ok(holders, id)
                    })
                })
                .collect()
        };
        let (ks, abilities) = self.shared_keywords_of(keywords, chars.into_iter());
        for t in self.recipients(ctx, to) {
            if let Some(id) = on_battlefield(self, t) {
                let mut parts: SmallVec<[Modification; 2]> =
                    smallvec::smallvec![Modification::AddKeywords(ks)];
                parts.extend(abilities.iter().map(|a| Modification::AddAbility(*a)));
                self.effect_until_end_of_turn(ctx, id, parts);
            }
        }
    }

    /// `Effect::PumpVar`.
    pub(in crate::engine::casting) fn pump_var_effect(
        &mut self,
        ctx: &mut EffectCtx,
        power: i32,
        toughness: i32,
        times: Num,
        to: Recipient,
    ) {
        let n = i32::try_from(self.eval_num(times, ctx)).unwrap_or(i32::MAX);
        let (p, t) = (power.saturating_mul(n), toughness.saturating_mul(n));
        // "for each other ...": judged from each recipient, all
        // before any is pumped (CR 608.2h).
        let other = self.other_relative_count(times, ctx);
        let recips = self.recipients(ctx, to);
        let per: Option<Vec<i32>> = other.map(|def| {
            let (src, counts) = (ctx.source, ctx.counts);
            ctx.counts = Some(def);
            let v = recips
                .iter()
                .map(|r| {
                    on_battlefield(self, *r).map_or(n, |id| {
                        ctx.source = id;
                        i32::try_from(self.eval_num(times, ctx)).unwrap_or(i32::MAX)
                    })
                })
                .collect();
            (ctx.source, ctx.counts) = (src, counts);
            v
        });
        for (i, r) in recips.into_iter().enumerate() {
            let (p, t) = match per.as_ref().and_then(|v| v.get(i)) {
                Some(&k) => (power.saturating_mul(k), toughness.saturating_mul(k)),
                None => (p, t),
            };
            if let Some(id) = on_battlefield(self, r) {
                self.effect_until_end_of_turn(
                    ctx,
                    id,
                    smallvec::smallvec![Modification::ModifyPt {
                        power: p,
                        toughness: t
                    }],
                );
            }
        }
    }

    /// `Effect::GrantAbility`.
    pub(in crate::engine::casting) fn grant_ability_effect(
        &mut self,
        ctx: &EffectCtx,
        ability: AbilityId,
        to: Recipient,
        rule: bool,
    ) {
        // Asked for even if locked in to none of them, as in `grant_effect`.
        let recipients = self.recipients(ctx, to);
        if rule && self.rule_over_group(ctx, Modification::AddAbility(ability), to) {
            return;
        }
        for t in recipients {
            // "You gain protection from everything until your
            // next turn" (CR 702.16).
            if let Target::Player(p) = t {
                if matches!(self.pool.ability(ability), AbilityDef::Protection(_)) {
                    self.grant_player(ctx, p, KeywordSet::NONE, Some(ability));
                }
                // "You ... gain hexproof from blue and from black
                // until end of turn." (Veil of Summer, CR 702.11d).
                if matches!(self.pool.ability(ability), AbilityDef::HexproofFrom(_)) {
                    self.grant_player(ctx, p, KeywordSet::NONE, None);
                    if let Some(g) = self.player_grants.last_mut() {
                        g.hexproof_from = Some(ability);
                    }
                }
                // "You may cast spells this turn as though they had
                // flash." (Alchemist's Refuge, CR 702.8): every
                // spell the player casts, for the duration.
                if let AbilityDef::CostChange(cc) = self.pool.ability(ability)
                    && cc.generic == 0
                    && cc.spells == crate::card::ObjFilter::default()
                    && cc.from == crate::card::SpellFrom::default()
                    && cc.cond.is_none()
                    && cc
                        .grant
                        .as_ref()
                        .is_some_and(|g| g.keywords == KeywordSet::of([Keyword::Flash]))
                {
                    self.grant_player(ctx, p, KeywordSet::of([Keyword::Flash]), None);
                }
                // "You may cast sorcery spells this turn as though
                // they had flash." (Complete the Circuit): only
                // spells matching the grant's filter.
                if let AbilityDef::CostChange(cc) = self.pool.ability(ability)
                    && cc.generic == 0
                    && cc.spells != crate::card::ObjFilter::default()
                    && cc.from == crate::card::SpellFrom::default()
                    && cc.cond.is_none()
                    && cc
                        .grant
                        .as_ref()
                        .is_some_and(|g| g.keywords == KeywordSet::of([Keyword::Flash]))
                {
                    self.grant_player(ctx, p, KeywordSet::NONE, None);
                    if let Some(g) = self.player_grants.last_mut() {
                        g.flash_for = Some(ability);
                    }
                }
                continue;
            }
            if let Some(id) = on_battlefield(self, t) {
                // "It gains 'If this creature would die, exile it
                // instead.'" (Can't Stay Away): the replacement
                // scan looks at granted abilities only while
                // something grants one (sticky for the game: the
                // counts gate slow paths only).
                if matches!(self.pool.ability(ability), AbilityDef::Replacement(_)) {
                    self.replacement_sources += 1;
                    self.grant_sources += 1;
                }
                self.effect_until_end_of_turn(
                    ctx,
                    id,
                    smallvec::smallvec![Modification::AddAbility(ability)],
                );
            } else if let Target::Object(id) = t
                && self.lasting == Some(crate::card::Lasting::Forever)
                && self.objects.get(id).is_some_and(|o| o.zone == Zone::Stack)
            {
                // "When you cast this spell, ... Thief of Existence
                // gains '...'": the permanent the spell becomes has
                // it from the moment it enters, as for Hall of the
                // Bandit Lord's haste (`apply_spell_grants`).
                self.spell_grants.push((
                    id,
                    KeywordSet::NONE,
                    ctx.source,
                    ctx.controller,
                    true,
                    Some(ability),
                ));
            } else if let Target::Object(id) = t
                && self.objects.get(id).is_some_and(|o| o.zone == Zone::Exile)
                && matches!(self.pool.ability(ability), AbilityDef::Activated(_))
            {
                // An activated ability granted to a card in exile
                // (Q, Stacking the Deck): it has it for as long as
                // it stays there (CR 400.7).
                let objects = &self.objects;
                self.exile_abilities
                    .retain(|(c, _)| objects.get(*c).is_some_and(|o| o.zone == Zone::Exile));
                self.exile_abilities.push((id, ability));
            }
        }
    }

    /// `Effect::LoseLandTypes`.
    pub(in crate::engine::casting) fn lose_land_types_effect(
        &mut self,
        ctx: &EffectCtx,
        to: Recipient,
    ) {
        for t in self.recipients(ctx, to) {
            if let Some(id) = on_battlefield(self, t) {
                self.effect_until_end_of_turn(
                    ctx,
                    id,
                    smallvec::smallvec![Modification::NoLandTypes],
                );
            }
        }
    }

    /// `Effect::CreatureTypes`.
    pub(in crate::engine::casting) fn creature_types_effect(
        &mut self,
        ctx: &EffectCtx,
        to: Recipient,
        all: bool,
    ) {
        let part = if all {
            Modification::AllCreatureTypes
        } else {
            Modification::NoCreatureTypes
        };
        for t in self.recipients(ctx, to) {
            if let Some(id) = on_battlefield(self, t) {
                self.effect_until_end_of_turn(ctx, id, smallvec::smallvec![part.clone()]);
            }
        }
    }

    /// `Effect::SwitchPt`.
    pub(in crate::engine::casting) fn switch_pt_effect(&mut self, ctx: &EffectCtx, to: Recipient) {
        for t in self.recipients(ctx, to) {
            if let Some(id) = on_battlefield(self, t) {
                self.effect_until_end_of_turn(ctx, id, smallvec::smallvec![Modification::SwitchPt]);
            }
        }
    }

    /// `Effect::Strip`.
    pub(in crate::engine::casting) fn strip_effect(
        &mut self,
        ctx: &EffectCtx,
        keywords: KeywordSet,
        to: Recipient,
    ) {
        for t in self.recipients(ctx, to) {
            if let Some(id) = on_battlefield(self, t) {
                self.effect_until_end_of_turn(
                    ctx,
                    id,
                    smallvec::smallvec![Modification::RemoveKeywords(keywords)],
                );
            }
        }
    }

    /// `Effect::CantBeTargeted`.
    pub(in crate::engine::casting) fn cant_be_targeted_effect(
        &mut self,
        ctx: &EffectCtx,
        what: Recipient,
        ban: TargetBan,
    ) {
        if let Some(group) = self.lasting_group(ctx, what) {
            self.untargetable_groups
                .push((group, ctx.source, ctx.controller, ban));
            return;
        }
        for t in self.recipients(ctx, what) {
            if let Some(id) = on_battlefield(self, t) {
                self.untargetable.push((id, ctx.controller, ban));
            }
        }
    }

    /// `Effect::Animate`.
    pub(in crate::engine::casting) fn animate_effect(&mut self, ctx: &EffectCtx, effect: &Effect) {
        let Effect::Animate { to, indefinite, .. } = effect else {
            unreachable!("not `Effect::Animate`")
        };
        let parts = self.animate_parts(ctx, effect);
        let duration = if *indefinite {
            Duration::Permanent
        } else {
            Duration::UntilEndOfTurn
        };
        for t in self.recipients(ctx, *to) {
            let Some(id) = on_battlefield(self, t) else {
                continue;
            };
            self.effect_on(ctx, id, parts.clone(), duration);
        }
    }

    /// What an `Effect::Animate` changes.
    pub(in crate::engine::casting) fn animate_parts(
        &mut self,
        ctx: &EffectCtx,
        effect: &Effect,
    ) -> SmallVec<[Modification; 2]> {
        let Effect::Animate {
            to: _,
            types,
            subtypes,
            pt,
            colors,
            keywords,
            indefinite: _,
            loses_abilities,
            in_addition,
            supertype,
            name,
            size,
            set_types,
        } = effect
        else {
            unreachable!("not `Effect::Animate`")
        };
        let mut parts: SmallVec<[Modification; 2]> = SmallVec::new();
        // CR 205.4: "becomes a legendary ..." adds the supertype.
        if let Some(st) = supertype {
            parts.push(Modification::AddSupertype(*st));
            self.renamed = true;
        }
        if let Some(n) = name {
            parts.push(Modification::SetName(*n));
            self.renamed = true;
        }
        if !types.is_empty() {
            parts.push(if *set_types {
                Modification::SetTypes(*types)
            } else {
                Modification::AddTypes(*types)
            });
        }
        // CR 205.1a: the first creature type replaces the old ones,
        // the rest join it ("a 4/4 Phyrexian Eye artifact creature");
        // "in addition to its other ... types" (CR 205.1b) adds them
        // all, as does "a 3/3 Elemental creature. It's still a land"; an
        // "[creature types] artifact creature" replaces the creature types
        // though it keeps the card types.
        let still = !*set_types
            && types.contains(crate::card::CardType::Creature)
            && !types.contains(crate::card::CardType::Artifact);
        for (i, s) in subtypes.iter().enumerate() {
            // "with ... all creature types" (CR 205.3m).
            if *s == crate::card::Subtype::ALL_CREATURE_TYPES {
                parts.push(Modification::AllCreatureTypes);
                continue;
            }
            // "become Treasure artifacts": so does the first artifact
            // type, where the card types are set.
            let artifact = s.card_type() == Some(crate::card::CardType::Artifact);
            let sets = s.is_creature_type() || (artifact && *set_types && !types.is_empty());
            parts.push(if i == 0 && sets && !*in_addition && !still {
                Modification::SetCreatureType(*s)
            } else {
                Modification::AddSubtype(*s)
            });
        }
        if let Some(c) = colors {
            parts.push(if *in_addition {
                Modification::AddColors(*c)
            } else {
                Modification::SetColors(*c)
            });
        }
        // CR 613.1f: in layer 6, in the order written: it loses its
        // abilities, then gains the effect's keywords.
        if *loses_abilities {
            parts.push(Modification::RemoveAllAbilities);
        }
        if !keywords.is_empty() {
            parts.push(Modification::AddKeywords(*keywords));
        }
        if let Some((power, toughness)) = pt {
            parts.push(Modification::SetPt {
                power: PtValue::Fixed(*power),
                toughness: PtValue::Fixed(*toughness),
            });
        }
        // "becomes an X/X ... creature, where X is ...": X fixed as
        // the effect resolves (CR 608.2h).
        if let Some(n) = size {
            let v = i32::try_from(self.eval_num(*n, ctx)).unwrap_or(i32::MAX);
            parts.push(Modification::SetPt {
                power: PtValue::Fixed(v),
                toughness: PtValue::Fixed(v),
            });
        }
        parts
    }

    /// CR 611.2e: when `effects[i]` puts cards onto the battlefield and the
    /// instructions after it say what they are ("It's a black Zombie in
    /// addition to its other colors and types", "They're Food artifacts",
    /// assimilate's Borg), notes those for the cards to enter with
    /// (`ThisWayLog::enters_as`). The indices of those instructions, for
    /// `end_enters_as`. ("Becomes" and "gains" apply after it has entered;
    /// no card says so right after such an instruction.)
    pub(in crate::engine::casting) fn begin_enters_as(
        &mut self,
        ctx: &EffectCtx,
        effects: &[Effect],
        i: usize,
        end: usize,
    ) -> SmallVec<[usize; 2]> {
        let mut said: SmallVec<[usize; 2]> = SmallVec::new();
        // "You may pay {1}. If you do, return that card to the battlefield.
        // It's a Treasure artifact ..." (Vraska, the Silencer).
        let mut act = &effects[i];
        while let Effect::IfYouDo(inner) | Effect::YouMay(inner) = act {
            let Some(last) = inner.last() else {
                return said;
            };
            act = last;
        }
        let what = match act {
            Effect::ReturnToBattlefield { what, .. } => Some(*what),
            Effect::GraveyardToBattlefield { .. } => None,
            Effect::ChooseAct { act, .. } if act.onto_battlefield() => None,
            _ => return said,
        };
        if self.lasting.is_some() || self.this_way.is_none() {
            return said;
        }
        // Whether `to` names what is put onto the battlefield.
        let itself = |r: Recipient| {
            matches!(
                r,
                Recipient::SameObject | Recipient::TriggeringObject | Recipient::TriggeringCard
            ) || r == Recipient::Source && ctx.trigger_obj == Some(ctx.source)
        };
        let put = |to: Recipient| {
            matches!(
                to,
                Recipient::CreatedObject
                    | Recipient::ThoseObjects
                    | Recipient::PutOntoBattlefieldThisWay
            ) || what.is_some_and(|w| w == to || itself(w) && itself(to))
        };
        let mut parts = Vec::new();
        for (j, e) in effects.iter().enumerate().take(end).skip(i + 1) {
            match e {
                Effect::Animate {
                    to,
                    indefinite: true,
                    size: None,
                    ..
                } if put(*to) => parts.push(self.animate_parts(ctx, e)),
                Effect::BecomeColor {
                    to,
                    colors,
                    indefinite: true,
                    in_addition,
                } if put(*to) => parts.push(smallvec::smallvec![if *in_addition {
                    Modification::AddColors(*colors)
                } else {
                    Modification::SetColors(*colors)
                }]),
                Effect::Assimilated { to, borg } if put(*to) => {
                    parts.push(assimilated_parts(*borg));
                }
                // "Return it to the battlefield under your control. If it's
                // a creature, it's a Zombie in addition ..." (Lim-Dûl the
                // Necromancer): judged as it would enter.
                Effect::IfTarget {
                    n: crate::card::IF_TRIGGER_OBJ,
                    filter,
                    then,
                    negated: false,
                    ..
                } if let [
                    e @ Effect::Animate {
                        to,
                        indefinite: true,
                        size: None,
                        ..
                    },
                ] = then.as_slice()
                    && put(*to)
                    && self.would_enter_as(ctx, act, filter) =>
                {
                    parts.push(self.animate_parts(ctx, e));
                }
                // "Put a flying counter on it. It's a Spirit in addition to
                // its other types."; "with [an ability]", its own effect.
                Effect::AddCounters { .. } | Effect::Lasting { .. } => continue,
                _ => break,
            }
            said.push(j);
        }
        if !said.is_empty()
            && let Some(log) = &mut self.this_way
        {
            log.enters_as = Some(Box::new(crate::state::EntersAs {
                source: ctx.source,
                controller: ctx.controller,
                effects: parts,
                used: false,
            }));
        }
        said
    }

    /// Whether the card `act` returns under your control would enter as
    /// something `filter` matches.
    fn would_enter_as(
        &mut self,
        ctx: &EffectCtx,
        act: &Effect,
        filter: &crate::card::ObjFilter,
    ) -> bool {
        let Effect::ReturnToBattlefield {
            what,
            under_you: true,
            ..
        } = act
        else {
            return false;
        };
        let you = ctx.controller;
        let Some(&Target::Object(id)) = self.recipients(ctx, *what).first() else {
            return false;
        };
        if !self.objects.contains_key(id) {
            return false;
        }
        let c = self.entering_characteristics(id, you);
        filter.matches(id, you, &c, Some(ctx.source), Some(you))
    }

    /// After the instruction `begin_enters_as` was asked about: the later
    /// instructions already carried out by it.
    pub(in crate::engine::casting) fn end_enters_as(
        &mut self,
        said: SmallVec<[usize; 2]>,
    ) -> SmallVec<[usize; 2]> {
        if said.is_empty() {
            return said;
        }
        match self.this_way.as_mut().and_then(|log| log.enters_as.take()) {
            Some(e) if e.used => said,
            _ => SmallVec::new(),
        }
    }

    /// `id`, a card about to enter the battlefield, enters as what the
    /// resolving object's next instructions say (`begin_enters_as`): the
    /// effects apply to it from here on and follow it
    /// (`ThisWayLog::entering_as`).
    pub(in crate::engine) fn give_enters_as(&mut self, id: ObjId) {
        if self
            .this_way
            .as_ref()
            .is_none_or(|log| log.enters_as.is_none())
            || self.objects.get(id).is_none_or(|o| {
                o.kind != ObjKind::Card || matches!(o.zone, Zone::Stack | Zone::Battlefield)
            })
        {
            return;
        }
        let Some(e) = self.this_way.as_mut().and_then(|log| {
            log.entering_as.push(id);
            let e = log.enters_as.as_mut()?;
            e.used = true;
            Some(e.clone())
        }) else {
            return;
        };
        let ctx = EffectCtx::new(e.source, e.controller);
        for parts in e.effects {
            self.effect_on(&ctx, id, parts, Duration::Permanent);
        }
    }

    /// `Effect::Assimilated`.
    pub(in crate::engine::casting) fn assimilated_effect(
        &mut self,
        ctx: &EffectCtx,
        to: Recipient,
        borg: Subtype,
    ) {
        let parts = assimilated_parts(borg);
        for t in self.recipients(ctx, to) {
            if let Some(id) = on_battlefield(self, t) {
                self.effect_on(ctx, id, parts.clone(), Duration::Permanent);
            }
        }
    }

    /// `Effect::BecomeColor`.
    pub(in crate::engine::casting) fn become_color_effect(
        &mut self,
        ctx: &EffectCtx,
        to: Recipient,
        colors: ColorSet,
        indefinite: bool,
        in_addition: bool,
    ) {
        let duration = if indefinite {
            Duration::Permanent
        } else {
            Duration::UntilEndOfTurn
        };
        let m = if in_addition {
            Modification::AddColors(colors)
        } else {
            Modification::SetColors(colors)
        };
        for t in self.recipients(ctx, to) {
            if let Some(id) = on_battlefield(self, t) {
                self.effect_on(ctx, id, smallvec::smallvec![m.clone()], duration);
            } else if let Target::Object(id) = t
                && self
                    .objects
                    .get(id)
                    .is_some_and(|o| o.zone == Zone::Stack && o.ability.is_none())
            {
                // "Target spell or permanent becomes white." (Purelace).
                let set = match self.characteristics(id) {
                    Some(c) if in_addition => c.colors.union(colors),
                    _ => colors,
                };
                self.color_spell(ctx, id, set, duration);
            }
        }
    }

    /// Makes the spell `spell` on the stack `colors` for `duration`
    /// (`GameState::spell_colors`).
    fn color_spell(&mut self, ctx: &EffectCtx, spell: ObjId, colors: ColorSet, duration: Duration) {
        let duration = self.lasting_or(duration, ctx, spell);
        let objects = &self.objects;
        self.spell_colors
            .retain(|s| objects.get(s.spell).is_some_and(|o| o.zone == Zone::Stack));
        let timestamp = self.tick();
        self.spell_colors.push(SpellColor {
            spell,
            colors,
            source: ctx.source,
            controller: ctx.controller,
            timestamp,
            duration,
        });
        self.cbump();
    }

    /// `Effect::TypeChange`.
    pub(in crate::engine::casting) fn type_change_effect(
        &mut self,
        ctx: &EffectCtx,
        to: Recipient,
        add: bool,
        types: TypeSet,
        supertype: Option<Supertype>,
    ) {
        let mut parts: SmallVec<[Modification; 2]> = SmallVec::new();
        if let Some(st) = supertype {
            parts.push(if add {
                Modification::AddSupertype(st)
            } else {
                Modification::RemoveSupertype(st)
            });
        }
        if !types.is_empty() {
            parts.push(if add {
                Modification::AddTypes(types)
            } else {
                Modification::RemoveTypes(types)
            });
        }
        for t in self.recipients(ctx, to) {
            if let Some(id) = on_battlefield(self, t) {
                self.effect_on(ctx, id, parts.clone(), Duration::UntilEndOfTurn);
            }
        }
    }

    /// `Effect::BecomeLandType`.
    pub(in crate::engine::casting) fn become_land_type_effect(
        &mut self,
        ctx: &EffectCtx,
        to: Recipient,
        land: Color,
        indefinite: bool,
    ) {
        let duration = if indefinite {
            Duration::Permanent
        } else {
            Duration::UntilEndOfTurn
        };
        for t in self.recipients(ctx, to) {
            if let Some(id) = on_battlefield(self, t) {
                self.effect_on(
                    ctx,
                    id,
                    smallvec::smallvec![Modification::SetLandType(land)],
                    duration,
                );
            }
        }
    }

    /// `Effect::HexproofFromChosen`.
    pub(in crate::engine::casting) fn hexproof_from_chosen_effect(
        &mut self,
        ctx: &EffectCtx,
        to: Recipient,
        abilities: [AbilityId; 5],
    ) {
        let Some(c) = self.resolution_chosen(ctx).color() else {
            return;
        };
        let part = Modification::AddAbility(abilities[c as usize]);
        for t in self.recipients(ctx, to) {
            if let Some(id) = on_battlefield(self, t) {
                self.effect_until_end_of_turn(ctx, id, smallvec::smallvec![part.clone()]);
            }
        }
    }

    /// `Effect::ProtectionFromTypeOfChoice`.
    pub(in crate::engine::casting) fn protection_from_type_of_choice_effect(
        &mut self,
        ctx: &EffectCtx,
        to: Recipient,
        abilities: [AbilityId; 9],
    ) {
        let recipients = self.recipients(ctx, to);
        if !recipients
            .iter()
            .any(|t| on_battlefield(self, *t).is_some())
        {
            return;
        }
        let def = self.source_def(ctx);
        let kind = ChoiceKind::CardType {
            except: None,
            look: false,
            only: crate::card::TypeSet::EMPTY,
        };
        let Chosen::CardType(t) = self.choose_kind(ctx.controller, kind, def) else {
            return;
        };
        let part = Modification::AddAbility(abilities[t as usize]);
        for r in recipients {
            if let Some(id) = on_battlefield(self, r) {
                self.effect_until_end_of_turn(ctx, id, smallvec::smallvec![part.clone()]);
            }
        }
    }

    /// `Effect::ProtectionOfControllersChoice`.
    pub(in crate::engine::casting) fn protection_of_controllers_choice_effect(
        &mut self,
        ctx: &EffectCtx,
        to: Recipient,
    ) {
        let def = self.source_def(ctx);
        for t in self.recipients(ctx, to) {
            let Some(id) = on_battlefield(self, t) else {
                continue;
            };
            let who = self.objects[id].controller;
            if let Chosen::Color(c) = self.choose_kind(who, ChoiceKind::Color { except: None }, def)
            {
                let part = Modification::AddKeywords(KeywordSet::of([Keyword::protection_from(c)]));
                self.effect_until_end_of_turn(ctx, id, smallvec::smallvec![part]);
            }
        }
    }

    /// `Effect::ProtectionFromChosen`.
    pub(in crate::engine::casting) fn protection_from_chosen_effect(
        &mut self,
        ctx: &EffectCtx,
        to: Recipient,
    ) {
        let Some(c) = self.resolution_chosen(ctx).color() else {
            return;
        };
        let part = Modification::AddKeywords(KeywordSet::of([Keyword::protection_from(c)]));
        for t in self.recipients(ctx, to) {
            if let Target::Player(p) = t {
                self.grant_player(ctx, p, KeywordSet::of([Keyword::protection_from(c)]), None);
                continue;
            }
            if let Some(id) = on_battlefield(self, t) {
                self.effect_until_end_of_turn(ctx, id, smallvec::smallvec![part.clone()]);
            }
        }
    }

    /// `Effect::BecomeChosen`.
    pub(in crate::engine::casting) fn become_chosen_effect(
        &mut self,
        ctx: &EffectCtx,
        to: Recipient,
        indefinite: bool,
    ) {
        let part = match self.resolution_chosen(ctx) {
            Chosen::Color(c) => Modification::SetColors(ColorSet::of([c])),
            // CR 305.7: a basic land type replaces the land's others.
            Chosen::Subtype(s) => match s.basic_color() {
                Some(c) => Modification::SetLandType(c),
                None => Modification::SetCreatureType(s),
            },
            Chosen::None
            | Chosen::Votes(_)
            | Chosen::Option(_)
            | Chosen::Card(_)
            | Chosen::CardFor(_)
            | Chosen::Parity(_)
            | Chosen::LandOrNonland(_)
            | Chosen::Number(_)
            | Chosen::NotedLife(_)
            | Chosen::CardType(_)
            | Chosen::Player(_)
            | Chosen::Colors(_) => return,
        };
        let duration = if indefinite {
            Duration::Permanent
        } else {
            Duration::UntilEndOfTurn
        };
        for t in self.recipients(ctx, to) {
            if let Some(id) = on_battlefield(self, t) {
                self.effect_on(ctx, id, smallvec::smallvec![part.clone()], duration);
            }
        }
    }

    /// `Effect::OfChoice`.
    #[allow(clippy::too_many_lines)]
    pub(in crate::engine::casting) fn of_choice_effect(
        &mut self,
        ctx: &mut EffectCtx,
        to: Recipient,
        kind: ChoiceKind,
        protection: bool,
        in_addition: bool,
    ) {
        let recipients = self.recipients(ctx, to);
        // "You gain protection from the color of your choice until
        // end of turn" (CR 702.16): a player.
        if protection && let [Target::Player(p)] = recipients[..] {
            let def = self.source_def(ctx);
            if let Chosen::Color(c) = self.choose_kind(ctx.controller, kind, def) {
                self.grant_player(ctx, p, KeywordSet::of([Keyword::protection_from(c)]), None);
            }
            return;
        }
        // "Target instant or sorcery spell becomes the color of
        // your choice." (Vodalian Mystic): a spell on the stack
        // (`GameState::spell_colors`).
        let spells: SmallVec<[ObjId; 1]> = recipients
            .iter()
            .filter_map(|t| match t {
                Target::Object(id)
                    if self.objects.get(*id).is_some_and(|o| o.zone == Zone::Stack) =>
                {
                    Some(*id)
                }
                _ => None,
            })
            .collect();
        if !spells.is_empty() && matches!(kind, ChoiceKind::Color { .. }) && !protection {
            let def = self.source_def(ctx);
            if let Chosen::Color(c) = self.choose_kind(ctx.controller, kind, def) {
                for s in spells {
                    self.color_spell(ctx, s, ColorSet::of([c]), Duration::UntilEndOfTurn);
                }
            }
            return;
        }
        // CR 608.2b: with no legal recipient left, nothing to choose.
        // "you and each permanent you control gain protection from
        // the color of your choice" (Faith's Shield): a player
        // among the recipients counts too.
        if !recipients.iter().any(|t| {
            on_battlefield(self, *t).is_some() || (protection && matches!(t, Target::Player(_)))
        }) {
            return;
        }
        // "the color or colors of your choice": a color at a time,
        // until the player is done (at least one; never colorless).
        if kind == ChoiceKind::Colors {
            let mut set = ColorSet::default();
            loop {
                let mut options: Vec<Choice> = Color::ALL
                    .into_iter()
                    .filter(|c| !set.contains(*c))
                    .map(Choice::Color)
                    .collect();
                // Done first: by default, one color.
                if set != ColorSet::default() {
                    options.insert(0, Choice::Done);
                }
                let k = match options.len() {
                    0 => break,
                    1 => 0,
                    _ => {
                        self.choose_mid(ctx.controller, DecisionKind::ChooseColor, options.clone())
                    }
                };
                match options[k.min(options.len() - 1)] {
                    Choice::Color(c) => set = set.with(c),
                    _ => break,
                }
            }
            for t in recipients {
                if let Some(id) = on_battlefield(self, t) {
                    self.effect_until_end_of_turn(
                        ctx,
                        id,
                        smallvec::smallvec![Modification::SetColors(set)],
                    );
                }
            }
            return;
        }
        let def = self.source_def(ctx);
        let chosen = self.choose_kind(ctx.controller, kind, def);
        // "... and gains hexproof from that color" reads it.
        if ctx.chosen == Chosen::None {
            ctx.chosen = chosen;
        }
        let part = match (chosen, protection) {
            (Chosen::Color(c), true) => {
                Modification::AddKeywords(KeywordSet::of([Keyword::protection_from(c)]))
            }
            (Chosen::Color(c), false) => Modification::SetColors(ColorSet::of([c])),
            (Chosen::Subtype(s), _) => match s.basic_color() {
                // "becomes the basic land type of your choice in
                // addition to its other types" (Navigator's
                // Compass, CR 305.7): it keeps its land types.
                Some(c) if matches!(kind, ChoiceKind::LandType(_)) && in_addition => {
                    Modification::AddLandType(c)
                }
                Some(c) if matches!(kind, ChoiceKind::LandType(_)) => Modification::SetLandType(c),
                _ if in_addition => Modification::AddSubtype(s),
                _ => Modification::SetCreatureType(s),
            },
            (
                Chosen::None
                | Chosen::Votes(_)
                | Chosen::Option(_)
                | Chosen::Card(_)
                | Chosen::CardFor(_)
                | Chosen::Parity(_)
                | Chosen::LandOrNonland(_)
                | Chosen::Number(_)
                | Chosen::NotedLife(_)
                | Chosen::CardType(_)
                | Chosen::Player(_)
                | Chosen::Colors(_),
                _,
            ) => {
                return;
            }
        };
        for t in recipients {
            if let Some(id) = on_battlefield(self, t) {
                self.effect_until_end_of_turn(ctx, id, smallvec::smallvec![part.clone()]);
            } else if let (Target::Player(p), Modification::AddKeywords(ks)) = (t, &part) {
                // The player of "you and each permanent you
                // control" (Faith's Shield), until end of turn.
                let ks = *ks;
                self.grant_player(ctx, p, ks, None);
            }
        }
    }

    /// `Effect::SetBasePt`.
    pub(in crate::engine::casting) fn set_base_pt_effect(
        &mut self,
        ctx: &EffectCtx,
        to: Recipient,
        power: i32,
        toughness: i32,
    ) {
        for t in self.recipients(ctx, to) {
            let Some(id) = on_battlefield(self, t) else {
                continue;
            };
            self.effect_until_end_of_turn(
                ctx,
                id,
                smallvec::smallvec![Modification::SetPt {
                    power: PtValue::Fixed(power),
                    toughness: PtValue::Fixed(toughness),
                }],
            );
        }
    }

    /// `Effect::LoseSubtype`.
    pub(in crate::engine::casting) fn lose_subtype_effect(
        &mut self,
        ctx: &EffectCtx,
        to: Recipient,
        subtype: Subtype,
    ) {
        for t in self.recipients(ctx, to) {
            if let Some(id) = on_battlefield(self, t) {
                self.effect_until_end_of_turn(
                    ctx,
                    id,
                    smallvec::smallvec![Modification::RemoveSubtype(subtype)],
                );
            }
        }
    }

    /// `Effect::SetBaseToughness`.
    pub(in crate::engine::casting) fn set_base_toughness_effect(
        &mut self,
        ctx: &EffectCtx,
        to: Recipient,
        n: Num,
    ) {
        // CR 608.2h: the value is locked in as the effect resolves.
        let v = self.eval_base_pt(n, ctx);
        for t in self.recipients(ctx, to) {
            let Some(id) = on_battlefield(self, t) else {
                continue;
            };
            self.effect_until_end_of_turn(
                ctx,
                id,
                smallvec::smallvec![Modification::SetPt {
                    power: PtValue::Unchanged,
                    toughness: PtValue::Fixed(v),
                }],
            );
        }
    }

    /// `Effect::SetBasePower`.
    pub(in crate::engine::casting) fn set_base_power_effect(
        &mut self,
        ctx: &EffectCtx,
        to: Recipient,
        n: Num,
    ) {
        // CR 608.2h: the value is locked in as the effect resolves.
        let v = self.eval_base_pt(n, ctx);
        for t in self.recipients(ctx, to) {
            let Some(id) = on_battlefield(self, t) else {
                continue;
            };
            self.effect_until_end_of_turn(
                ctx,
                id,
                smallvec::smallvec![Modification::SetPt {
                    power: PtValue::Fixed(v),
                    toughness: PtValue::Unchanged,
                }],
            );
        }
    }

    /// `Effect::SetBasePtVar`.
    pub(in crate::engine::casting) fn set_base_pt_var_effect(
        &mut self,
        ctx: &EffectCtx,
        to: Recipient,
        n: Num,
    ) {
        // CR 608.2h: the value is locked in as the effect resolves.
        let v = self.eval_base_pt(n, ctx);
        for t in self.recipients(ctx, to) {
            let Some(id) = on_battlefield(self, t) else {
                continue;
            };
            self.effect_until_end_of_turn(
                ctx,
                id,
                smallvec::smallvec![Modification::SetPt {
                    power: PtValue::Fixed(v),
                    toughness: PtValue::Fixed(v),
                }],
            );
        }
    }

    /// `Effect::UntilYourNextTurn`.
    pub(in crate::engine::casting) fn until_your_next_turn_effect(
        &mut self,
        ctx: &EffectCtx,
        to: Recipient,
        parts: &[Modification],
    ) {
        let parts: SmallVec<[Modification; 2]> = parts.iter().cloned().collect();
        for t in self.recipients(ctx, to) {
            let Some(id) = on_battlefield(self, t) else {
                continue;
            };
            let d = Duration::UntilYourNextTurn(ctx.controller);
            self.effect_on(ctx, id, parts.clone(), d);
        }
    }

    /// `Effect::DoublePt`.
    pub(in crate::engine::casting) fn double_pt_effect(
        &mut self,
        ctx: &EffectCtx,
        to: Recipient,
        toughness: bool,
        toughness_only: bool,
        triple: bool,
    ) {
        for t in self.recipients(ctx, to) {
            let Some(id) = on_battlefield(self, t) else {
                continue;
            };
            let Some(c) = self.characteristics(id) else {
                continue;
            };
            // CR 701.10b, c: +X/+0 with X its power, which may be
            // negative; tripled, +2X/+0.
            let k = if triple { 2 } else { 1 };
            let power = if toughness_only {
                0
            } else {
                i32::from(c.power) * k
            };
            let tough = if toughness {
                i32::from(c.toughness) * k
            } else {
                0
            };
            self.effect_until_end_of_turn(
                ctx,
                id,
                smallvec::smallvec![Modification::ModifyPt {
                    power,
                    toughness: tough,
                }],
            );
        }
    }
}

/// What only this family calls.
impl GameState {
    /// The definition whose counts `n` indexes, when it is a count of
    /// "other" permanents ("for each other attacking creature"): such a
    /// count in "each attacking creature gets +1/+0 for each other
    /// attacking creature" (Run) or "it gets +1/+1 for each other creature
    /// you control" (Sigil of Valor) excludes each recipient, not the
    /// spell or the Equipment.
    fn other_relative_count(
        &self,
        n: crate::card::Num,
        ctx: &EffectCtx,
    ) -> Option<crate::card::CardRef> {
        use crate::card::CountExpr;
        fn other(e: &CountExpr) -> bool {
            match e {
                CountExpr::Permanents(f) => f.relation == crate::card::Relation::Other,
                CountExpr::Times(_, inner) | CountExpr::Plus(_, inner) => other(inner),
                _ => false,
            }
        }
        let crate::card::Num::Count(i) = n else {
            return None;
        };
        let def = ctx.counts.or_else(|| {
            self.objects
                .get(ctx.source)
                .map(|o| o.def)
                .or_else(|| self.lki.get(&ctx.source).map(|l| l.object.def))
        })?;
        self.pool
            .get(def)
            .counts
            .get(i as usize)
            .is_some_and(other)
            .then_some(def)
    }

    /// Player `p` gains `keywords` until end of turn, or until the
    /// controller's next turn inside "until your next turn" (CR 611.2b).
    fn grant_player(
        &mut self,
        ctx: &EffectCtx,
        p: PlayerId,
        keywords: KeywordSet,
        protection: Option<crate::card::AbilityId>,
    ) {
        let duration = match self.lasting {
            Some(crate::card::Lasting::YourNextTurn) => Duration::UntilYourNextTurn(ctx.controller),
            Some(crate::card::Lasting::Forever) => Duration::Permanent,
            _ => Duration::UntilEndOfTurn,
        };
        self.player_grants.push(crate::state::PlayerGrant {
            player: p,
            keywords,
            protection,
            flash_for: None,
            hexproof_from: None,
            duration,
        });
        self.bump();
        // Protection may leave an Aura on the player illegally attached
        // (CR 702.16c, 704.5m).
        if protection.is_some() || keywords.intersects(crate::card::KeywordSet::PROTECTION) {
            self.sba_touch();
        }
    }
}

/// Assimilate: "It's a Borg artifact creature and loses all other creature
/// types." Other card types, supertypes, and noncreature subtypes stay (its
/// rulings: a Dryad Arbor is an Artifact Land Creature — Forest Borg).
fn assimilated_parts(borg: Subtype) -> SmallVec<[Modification; 2]> {
    smallvec::smallvec![
        Modification::AddTypes(TypeSet::of([
            crate::card::CardType::Artifact,
            crate::card::CardType::Creature,
        ])),
        Modification::SetCreatureType(borg),
    ]
}
