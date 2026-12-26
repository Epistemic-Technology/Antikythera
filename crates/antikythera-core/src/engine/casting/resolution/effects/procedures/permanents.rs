//! Procedures that copy permanents and spells, change what permanents are,
//! or hand them over.

use crate::card::{
    CardRef, CardType, Keyword, KeywordSet, Modification, NameId, Procedure, PtValue, Subtype,
    TypeSet,
};
use crate::decision::{Choice, DecisionKind};
use crate::engine::casting::EffectCtx;
use crate::event::Event;
use crate::ids::{ObjId, PlayerId};
use crate::mana::{Color, ColorSet};
use crate::state::{
    Affected, AltCast, Characteristics, ContinuousEffect, Duration, GameState, ObjKind, Target,
    TempCopy, Zone,
};
use smallvec::smallvec;

impl GameState {
    /// Hand of Vecna.
    pub(super) fn equipped_or_vecna(&mut self, ctx: &mut EffectCtx) {
        let me = ctx.controller;
        let mut cands: Vec<ObjId> = self
            .objects
            .get(ctx.source)
            .and_then(|o| o.attached_to)
            .filter(|c| self.is_in(*c, Zone::Battlefield))
            .into_iter()
            .collect();
        for c in self.creatures_of(me).collect::<Vec<_>>() {
            if !cands.contains(&c) && self.obj_name(&self.objects[c]) == "Vecna" {
                cands.push(c);
            }
        }
        let n = i32::try_from(self.player(me).hand.len()).unwrap_or(i32::MAX);
        for id in self.pick_exactly(me, cands, 1) {
            self.effect_on(
                ctx,
                id,
                smallvec![Modification::ModifyPt {
                    power: n,
                    toughness: n,
                }],
                Duration::UntilEndOfTurn,
            );
        }
    }

    /// The procedures of this module: `it` and `them` are the object and
    /// the player `who` names.
    #[allow(clippy::too_many_lines)] // one arm per procedure
    pub(super) fn permanents_procedure(
        &mut self,
        ctx: &mut EffectCtx,
        what: Procedure,
        it: Option<ObjId>,
        them: Option<PlayerId>,
    ) {
        use Procedure as P;
        let me = ctx.controller;
        match what {
            P::CopyForEachOther | P::CopyEitherForEachOther => {
                let Some(spell) = it else { return };
                let others: Vec<Target> = self
                    .other_targets_of(spell)
                    .into_iter()
                    .filter(|t| match t {
                        Target::Player(_) => true,
                        Target::Object(o) => self.is_in(*o, Zone::Battlefield),
                    })
                    .collect();
                self.copy_onto_each(ctx, spell, others);
            }
            P::CopyThatOntoToken => {
                let Some(spell) = ctx.trigger_obj else { return };
                // CR 707.10e: if the token isn't a legal target, the copy
                // isn't created; of several tokens, the controller chooses.
                let legal = self.other_targets_of(spell);
                let tokens: Vec<ObjId> = ctx
                    .created_tokens
                    .iter()
                    .copied()
                    .filter(|t| legal.contains(&Target::Object(*t)))
                    .collect();
                let Some(token) = self.pick_from(me, &tokens) else {
                    return;
                };
                let to = Some(Target::Object(token));
                self.copy_spell_object_with(spell, me, false, None, to);
            }
            P::CopyThatIfItTargets => {
                let copied = ctx.trigger_obj.filter(|s| {
                    self.objects
                        .get(*s)
                        .or_else(|| self.lki.get(s).map(|l| &l.object))
                        .is_some_and(|o| {
                            o.targets.iter().any(|t| match t {
                                Target::Player(_) => true,
                                Target::Object(id) => {
                                    !t.is_none()
                                        && self
                                            .objects
                                            .get(*id)
                                            .or_else(|| self.lki.get(id).map(|l| &l.object))
                                            .is_some_and(|o| o.zone == Zone::Battlefield)
                                }
                            })
                        })
                });
                let copied = copied.and_then(|s| self.copy_spell_object(s, me, true, None));
                if copied.is_none() {
                    self.draw_cards_by(me, 1);
                }
            }
            P::CopyDifferentTokens => {
                let mut cands: Vec<ObjId> = self
                    .permanents_of(me)
                    .filter(|id| {
                        self.objects[*id].kind == ObjKind::Token
                            && self.characteristics(*id).is_some_and(|c| {
                                c.is_creature() || c.types.contains(CardType::Artifact)
                            })
                            // CR 201.2b: only objects with names have
                            // different names.
                            && self.name_id_of(*id) != NameId::NONE
                    })
                    .collect();
                let mut chosen = Vec::new();
                while let Some(id) = self.pick_or_stop(me, &cands, Choice::Done) {
                    let name = self.name_id_of(id);
                    cands.retain(|c| *c != id && !self.pool.shares_name(self.name_id_of(*c), name));
                    chosen.push(id);
                }
                ctx.created_tokens.clear();
                for id in chosen {
                    self.token_copies(ctx, id, me, None);
                }
            }
            P::CopyDestroyedArtifacts => {
                let gone: Vec<ObjId> = self.this_way.as_ref().map_or_else(Vec::new, |l| {
                    l.moved[l.paid..]
                        .iter()
                        .filter(|m| m.destroyed)
                        .map(|m| m.old)
                        .collect()
                });
                ctx.created_tokens.clear();
                for id in gone {
                    if self
                        .lki
                        .get(&id)
                        .is_some_and(|l| l.characteristics.types.contains(CardType::Artifact))
                    {
                        self.token_copies(ctx, id, me, None);
                    }
                }
                for id in ctx.created_tokens.clone() {
                    self.effect_on(
                        ctx,
                        id,
                        smallvec![Modification::AddKeywords(KeywordSet::of([Keyword::Haste]))],
                        Duration::Permanent,
                    );
                }
            }
            P::OthersCopyIt => {
                let Some(Target::Object(id)) = ctx.targets.first().copied() else {
                    return;
                };
                let Some(p) = self.last_controller(id) else {
                    return;
                };
                ctx.created_tokens.clear();
                for q in self.in_turn_order() {
                    if q != p {
                        self.token_copies(ctx, id, q, None);
                    }
                }
            }
            P::EachCreatureTokenCopied => {
                let tokens: Vec<ObjId> = self
                    .creatures()
                    .into_iter()
                    .filter(|id| self.objects[*id].kind == ObjKind::Token)
                    .collect();
                ctx.created_tokens.clear();
                for id in tokens {
                    if let Some(p) = self.last_controller(id) {
                        self.token_copies(ctx, id, p, None);
                    }
                }
            }
            P::CopyRevealedCreatures => {
                let mut shown = Vec::new();
                for p in self.in_turn_order() {
                    shown.extend(self.reveal_top_of(p, 1));
                }
                shown.retain(|c| self.card_chars(*c).is_creature());
                if shown.is_empty() {
                    if self.is_in(ctx.source, Zone::Stack) {
                        self.put_in_hand(ctx.source);
                    }
                    return;
                }
                let x = self.except_card(ctx);
                ctx.created_tokens.clear();
                for c in shown {
                    self.token_copies(ctx, c, me, x);
                }
            }
            P::CopyGraveyardCreatures => {
                let cards: Vec<ObjId> = self
                    .player(me)
                    .graveyard
                    .iter()
                    .copied()
                    .filter(|c| self.card_chars(*c).is_creature())
                    .collect();
                let x = self.except_card(ctx);
                ctx.created_tokens.clear();
                for c in cards {
                    self.token_copies(ctx, c, me, x);
                }
            }
            P::CopyOneOfYours => {
                let mine: Vec<ObjId> = self.permanents_of(me).collect();
                ctx.created_tokens.clear();
                if let Some(id) = self.pick_from(me, &mine) {
                    self.token_copies(ctx, id, me, None);
                }
            }
            P::TokensBecomeCopies => {
                let tokens: Vec<ObjId> = self
                    .permanents_of(me)
                    .filter(|id| self.objects[*id].kind == ObjKind::Token)
                    .collect();
                if let Some(of) = self.pick_or_stop(me, &tokens, Choice::Decline) {
                    for id in tokens {
                        if id != of {
                            self.become_copy(id, of, None);
                        }
                    }
                }
            }
            P::LandsBecomeCopies => self.lands_become_copies(ctx, it),
            P::KeepOnePerPower => {
                let all = self.creatures();
                let mut powers: Vec<i16> = all.iter().map(|id| self.power_now(*id)).collect();
                powers.sort_unstable();
                powers.dedup();
                let mut keep = Vec::new();
                for n in powers {
                    let of: Vec<ObjId> = all
                        .iter()
                        .copied()
                        .filter(|id| self.power_now(*id) == n)
                        .collect();
                    keep.extend(self.pick_from(me, &of));
                }
                let gone: Vec<ObjId> = all.into_iter().filter(|id| !keep.contains(id)).collect();
                self.destroy_all(&gone);
            }
            P::DestroyPowerGreater => {
                let Some(id) = it else { return };
                let n = self.power_now(id);
                let gone: Vec<ObjId> = self
                    .creatures()
                    .into_iter()
                    .filter(|c| self.power_now(*c) > n)
                    .collect();
                self.destroy_all(&gone);
            }
            P::DestroyIfNamesake => {
                let Some(id) = it else { return };
                let name = self.name_id_of(id);
                if name != NameId::NONE
                    && self
                        .battlefield
                        .iter()
                        .any(|o| *o != id && self.pool.shares_name(self.name_id_of(*o), name))
                {
                    self.destroy(id);
                }
            }
            P::PumpDifferentPowers => {
                let mut cands = self.creatures();
                let mut chosen = Vec::new();
                while let Some(id) = self.pick_or_stop(me, &cands, Choice::Done) {
                    let n = self.power_now(id);
                    cands.retain(|c| self.power_now(*c) != n);
                    chosen.push(id);
                }
                // CR 107.1b: a negative X is 0. Fixed as it resolves (CR
                // 608.2h).
                let x = i32::from(self.power_now(ctx.source).max(0));
                for id in chosen {
                    self.effect_on(
                        ctx,
                        id,
                        smallvec![
                            Modification::AddKeywords(KeywordSet::of([Keyword::Vigilance])),
                            Modification::ModifyPt {
                                power: x,
                                toughness: x,
                            },
                        ],
                        Duration::UntilEndOfTurn,
                    );
                }
            }
            P::BloodLust => {
                let Some(id) = it else { return };
                let t = i32::from(self.characteristics(id).map_or(0, |c| c.toughness));
                let less = if t >= 5 { 4 } else { (t - 1).max(0) };
                self.effect_on(
                    ctx,
                    id,
                    smallvec![Modification::ModifyPt {
                        power: 4,
                        toughness: -less,
                    }],
                    Duration::UntilEndOfTurn,
                );
            }
            P::CountersForDifference => {
                let Some(id) = it else { return };
                let more = i32::from(self.power_now(id)) - i32::from(self.power_now(ctx.source));
                if more > 0 && self.is_in(ctx.source, Zone::Battlefield) {
                    self.add_counters(
                        ctx.source,
                        crate::card::CounterKind::PlusOnePlusOne,
                        more.unsigned_abs(),
                    );
                }
            }
            P::BaseToughnessFromPower | P::BaseToughnessFromGraveyard => {
                let n = if what == P::BaseToughnessFromPower {
                    let Some(id) = it else { return };
                    i32::from(self.power_now(id))
                } else {
                    i32::try_from(self.creature_cards_in_graveyard(me)).unwrap_or(i32::MAX - 1)
                };
                if let Some(this) = self.source_permanent(ctx) {
                    self.effect_on(
                        ctx,
                        this,
                        smallvec![Modification::SetPt {
                            power: PtValue::Unchanged,
                            toughness: PtValue::Fixed(n + 1),
                        }],
                        Duration::Permanent,
                    );
                }
            }
            P::BaseSizeOfTarget => {
                let (Some(id), Some(this)) = (it, self.source_permanent(ctx)) else {
                    return;
                };
                let Some(c) = self.characteristics(id) else {
                    return;
                };
                let duration = Duration::UntilEndOfYourNextUpkeep(me, self.turn_number);
                self.effect_on(
                    ctx,
                    this,
                    smallvec![Modification::SetPt {
                        power: PtValue::Fixed(i32::from(c.power)),
                        toughness: PtValue::Fixed(i32::from(c.toughness)),
                    }],
                    duration,
                );
            }
            P::BecomesColorsOfChoice => {
                let Some(this) = self.source_permanent(ctx) else {
                    return;
                };
                if !self.asks_may(me, ctx) {
                    return;
                }
                let mut set = ColorSet::default();
                loop {
                    let mut options: Vec<Choice> = Color::ALL
                        .into_iter()
                        .filter(|c| !set.contains(*c))
                        .map(Choice::Color)
                        .collect();
                    if set != ColorSet::default() {
                        options.insert(0, Choice::Done);
                    }
                    if options.len() == 1 {
                        break;
                    }
                    let k = self.choose_mid(me, DecisionKind::ChooseColor, options.clone());
                    match options.get(k) {
                        Some(Choice::Color(c)) => set = set.with(*c),
                        _ => break,
                    }
                }
                self.effect_on(
                    ctx,
                    this,
                    smallvec![Modification::SetColors(set)],
                    Duration::Permanent,
                );
            }
            P::Petrified => {
                let Some(id) = it else { return };
                self.effect_on(
                    ctx,
                    id,
                    smallvec![
                        Modification::AddTypes(TypeSet::of([CardType::Artifact])),
                        Modification::SetColors(ColorSet::default()),
                        Modification::AddKeywords(KeywordSet::of([
                            Keyword::Defender,
                            Keyword::CantActivate,
                        ])),
                    ],
                    Duration::Permanent,
                );
            }
            P::StopActivated => {
                let Some(Target::Object(a)) = ctx.targets.first().copied() else {
                    return;
                };
                let source = self
                    .objects
                    .get(a)
                    .or_else(|| self.lki.get(&a).map(|l| &l.object))
                    .and_then(|o| o.ability)
                    .map(|sa| sa.source);
                if let Some(id) = source.filter(|id| self.is_in(*id, Zone::Battlefield)) {
                    self.effect_on(
                        ctx,
                        id,
                        smallvec![Modification::AddKeywords(KeywordSet::of([
                            Keyword::CantActivate
                        ]))],
                        Duration::UntilEndOfTurn,
                    );
                }
            }
            P::LandTypeBecomesBasic => self.land_type_becomes_basic(ctx),
            P::KeepParty => {
                let mut gone = Vec::new();
                for p in self.in_turn_order() {
                    let mut left: Vec<ObjId> = self.creatures_of(p).collect();
                    for class in ["Cleric", "Rogue", "Warrior", "Wizard"] {
                        let Some(s) = self.pool.subtype_lookup(class) else {
                            continue;
                        };
                        if let Some(id) = self.pick_one(p, &left, true, |c| c.has_subtype(s)) {
                            left.retain(|c| *c != id);
                        }
                    }
                    gone.extend(left);
                }
                gone.retain(|id| self.can_be_sacrificed(*id));
                self.sacrifice_all(&gone);
            }
            P::SacrificeSharedType => self.sacrifice_shared_type(ctx),
            P::SwapCreatures | P::SwapCreaturesThat => {
                let Some(p) = them else { return };
                let mine: Vec<ObjId> = self.creatures_of(me).collect();
                let theirs: Vec<ObjId> = self.creatures_of(p).collect();
                for (ids, to) in [(&mine, p), (&theirs, me)] {
                    for id in ids {
                        self.hand_over(ctx, *id, to, Duration::UntilEndOfTurn);
                    }
                }
                self.cbump();
                self.sync_control();
                let all: Vec<ObjId> = mine.into_iter().chain(theirs).collect();
                if what == P::SwapCreatures {
                    for id in &all {
                        self.untap(*id);
                    }
                    for id in all {
                        self.effect_on(
                            ctx,
                            id,
                            smallvec![Modification::AddKeywords(KeywordSet::of([Keyword::Haste]))],
                            Duration::UntilEndOfTurn,
                        );
                    }
                } else if let Some(log) = self.this_way.as_mut() {
                    log.group = all;
                }
            }
            P::ExchangeWithSpell => {
                ctx.did = false;
                let (Some(this), Some(spell)) = (self.source_permanent(ctx), ctx.trigger_obj)
                else {
                    return;
                };
                // CR 701.12a: all of the exchange or none of it.
                if !self.is_in(spell, Zone::Stack) {
                    return;
                }
                let (mine, theirs) = (
                    self.objects[this].controller,
                    self.objects[spell].controller,
                );
                if mine == theirs {
                    return;
                }
                self.hand_over(ctx, this, theirs, Duration::Permanent);
                self.note_caster(spell);
                let o = &mut self.objects[spell];
                o.controller = mine;
                // CR 702.62a: haste "until you lose control of the spell".
                if o.alt == AltCast::Suspend {
                    o.alt = AltCast::Free;
                }
                self.cbump();
                self.emit(Event::ControlChanged {
                    obj: spell,
                    from: theirs,
                    to: mine,
                });
                self.sync_control();
                ctx.did = true;
                self.choose_new_targets(spell, me, false);
            }
            P::LoseForUnowned => {
                let counts: Vec<(PlayerId, u32)> = self
                    .in_turn_order()
                    .into_iter()
                    .map(|p| {
                        let n = self
                            .permanents_of(p)
                            .filter(|id| self.objects[*id].owner != p)
                            .count();
                        (p, u32::try_from(n).unwrap_or(u32::MAX))
                    })
                    .filter(|(_, n)| *n > 0)
                    .collect();
                for (p, n) in &counts {
                    self.lose_life(*p, *n);
                }
                for (p, n) in counts {
                    self.discard_n(p, n);
                }
            }
            P::DistributeThree => {
                let cands: Vec<ObjId> = self.creatures_of(me).collect();
                let mut chosen: Vec<ObjId> = Vec::new();
                for _ in 0..3 {
                    if let Some(id) = self.pick_from(me, &cands) {
                        chosen.push(id);
                    }
                }
                for id in cands {
                    let n = chosen.iter().filter(|c| **c == id).count();
                    if n > 0 {
                        self.add_counters(
                            id,
                            crate::card::CounterKind::PlusOnePlusOne,
                            u32::try_from(n).unwrap_or(0),
                        );
                    }
                }
            }
            P::ExileAndCopySpirit => {
                let Some(died) = ctx.trigger_obj else { return };
                let Some(card) = self
                    .current_object(died)
                    .filter(|c| self.is_in(*c, Zone::Graveyard))
                else {
                    return;
                };
                let card = self.move_object(card, Zone::Exile, false);
                if !self.is_in(card, Zone::Exile) {
                    return;
                }
                let x = self.except_card(ctx);
                ctx.created_tokens.clear();
                // As it last existed on the battlefield (its rulings).
                self.token_copies(ctx, died, me, x);
                for token in ctx.created_tokens.clone() {
                    self.link_exile(token, card, false);
                }
            }
            P::DeathtouchCounterOnToken => {
                let milled: Vec<ObjId> = self.this_way.as_ref().map_or_else(Vec::new, |l| {
                    l.moved
                        .iter()
                        .filter(|m| m.is(crate::card::ThisWay::Milled))
                        .map(|m| m.new)
                        .collect()
                });
                if !milled.iter().any(|c| {
                    self.objects.contains_key(*c)
                        && self.card_chars(*c).colors.contains(Color::Black)
                }) {
                    return;
                }
                // Each token a replacement effect made it create too.
                for token in ctx.created_tokens.clone() {
                    if self.is_in(token, Zone::Battlefield) {
                        self.add_counters(token, crate::card::CounterKind::Deathtouch, 1);
                    }
                }
            }
            P::ExileTwoPlayNextTurn => {
                for card in self.top_of(me, 2) {
                    let new = self.move_object(card, Zone::Exile, false);
                    self.may_play(
                        ctx,
                        new,
                        crate::card::PlayUntil::EndOfYourNextTurn,
                        false,
                        false,
                    );
                }
            }
            P::ExileTwoCastOne => self.exile_two_cast_one(me),
            _ => unreachable!("not a procedure of this module"),
        }
    }

    // ----- shared steps -----------------------------------------------------

    pub(super) fn creatures(&self) -> Vec<ObjId> {
        self.battlefield
            .iter()
            .copied()
            .filter(|id| {
                self.characteristics(*id)
                    .as_ref()
                    .is_some_and(Characteristics::is_creature)
            })
            .collect()
    }

    /// The power of a permanent, or what it last was there (CR 608.2h).
    fn power_now(&self, id: ObjId) -> i16 {
        self.characteristics_or_lki(id).map_or(0, |c| c.power)
    }

    /// The name of a permanent; `NameId::NONE` for a face-down one, which
    /// has none (CR 708.2a).
    fn name_id_of(&self, id: ObjId) -> NameId {
        self.characteristics(id)
            .and_then(|c| self.name_key(&c))
            .unwrap_or(NameId::NONE)
    }

    pub(super) fn last_controller(&self, id: ObjId) -> Option<PlayerId> {
        self.objects
            .get(id)
            .filter(|o| o.zone == Zone::Battlefield)
            .or_else(|| self.lki.get(&id).map(|l| &l.object))
            .map(|o| o.controller)
    }

    pub(super) fn destroy_all(&mut self, ids: &[ObjId]) {
        self.destroy_together(ids.iter().copied(), true);
    }

    /// `ids` are sacrificed at once, those that can be before any leaves.
    pub(in crate::engine::casting) fn sacrifice_all(&mut self, ids: &[ObjId]) {
        let ids: Vec<ObjId> = ids
            .iter()
            .copied()
            .filter(|id| self.can_be_sacrificed(*id))
            .collect();
        let together = self.begin_together(ids.len());
        for id in ids {
            self.sacrifice(id);
        }
        self.end_together(together);
    }

    /// `p` gains control of `id` for `duration` (`sync_control` after).
    pub(super) fn hand_over(
        &mut self,
        ctx: &EffectCtx,
        id: ObjId,
        p: PlayerId,
        duration: Duration,
    ) {
        let timestamp = self.tick();
        self.effects.push(ContinuousEffect {
            source: Some(ctx.source),
            controller: p,
            timestamp,
            duration,
            affected: Affected::Objects(smallvec![id]),
            parts: smallvec![Modification::Control],
        });
        self.control_effects += 1;
    }

    /// `maker` creates a token that's a copy of `of`: a permanent, a card,
    /// or a permanent as it last existed (CR 608.2h, 707.2).
    fn token_copies(
        &mut self,
        ctx: &mut EffectCtx,
        of: ObjId,
        maker: PlayerId,
        x: Option<CardRef>,
    ) {
        let here = self.objects.contains_key(of);
        let Some((def, was, sized, front)) = self
            .objects
            .get(of)
            .or_else(|| self.lki.get(&of).map(|l| &l.object))
            .map(|o| (o.def, o.except, o.sized, self.front_if_transformed(o)))
        else {
            return;
        };
        let over = self.except_over(x, was);
        // CR 614.1a: token-creation replacement effects apply.
        for (d, k) in self.copies_to_create(maker, def, over, 1) {
            for _ in 0..k {
                let new = if d != def {
                    self.create_token(d, maker)
                } else if here {
                    self.create_token_copy(of, maker, x, false)
                } else {
                    self.create_token_copy_of((def, front), over, sized, maker, false)
                };
                ctx.created = Some(new);
                ctx.created_tokens.push(new);
            }
        }
    }

    // ----- one procedure each -----------------------------------------------

    /// March from Velis Vel.
    fn lands_become_copies(&mut self, ctx: &EffectCtx, it: Option<ObjId>) {
        let Some(of) = it else { return };
        let me = ctx.controller;
        let types = self.land_types(false);
        let Some(land) = self.pick_subtype(me, &types) else {
            return;
        };
        let lands: Vec<ObjId> = self
            .permanents_of(me)
            .filter(|id| {
                self.characteristics(*id)
                    .is_some_and(|c| c.is_land() && c.has_subtype(land))
            })
            .collect();
        for id in lands {
            if id != of {
                let o = &self.objects[id];
                let (def, except, sized) = (o.def, o.except, o.sized);
                self.become_copy(id, of, None);
                let copied = self.objects[id].def;
                self.temp_copies.push(TempCopy {
                    obj: id,
                    def,
                    except,
                    sized,
                    copied,
                    next_turn_of: None,
                    linked: None,
                    end_step: false,
                });
            }
            self.effect_on(
                ctx,
                id,
                smallvec![Modification::AddKeywords(KeywordSet::of([Keyword::Haste]))],
                Duration::UntilEndOfTurn,
            );
        }
    }

    /// Vision Charm.
    fn land_type_becomes_basic(&mut self, ctx: &EffectCtx) {
        let me = ctx.controller;
        let all = self.land_types(true);
        let Some(from) = self.pick_subtype(me, &all) else {
            return;
        };
        let Some(to) = self
            .pick_subtype(me, &all[..5])
            .and_then(Subtype::basic_color)
        else {
            return;
        };
        let lands: Vec<ObjId> = self
            .battlefield
            .iter()
            .copied()
            .filter(|id| {
                self.characteristics(*id)
                    .is_some_and(|c| c.is_land() && c.has_subtype(from))
            })
            .collect();
        for id in lands {
            self.effect_on(
                ctx,
                id,
                smallvec![Modification::SetLandType(to)],
                Duration::UntilEndOfTurn,
            );
        }
    }

    /// The land types (CR 205.3i), the basic ones first if they count.
    #[allow(clippy::unused_self)]
    fn land_types(&self, basic: bool) -> Vec<Subtype> {
        (if basic { 0 } else { 5 }..u16::MAX)
            .map(Subtype)
            .take_while(|s| s.is_land_type())
            .collect()
    }

    fn pick_subtype(&mut self, p: PlayerId, among: &[Subtype]) -> Option<Subtype> {
        let options = among.iter().map(|s| Choice::Subtype(*s)).collect();
        let k = self.choose_mid(p, DecisionKind::ChooseCard, options);
        among.get(k).copied()
    }

    /// Braids, Arisen Nightmare.
    fn sacrifice_shared_type(&mut self, ctx: &EffectCtx) {
        let me = ctx.controller;
        let named = TypeSet::of([
            CardType::Artifact,
            CardType::Creature,
            CardType::Enchantment,
            CardType::Land,
            CardType::Planeswalker,
        ]);
        let cands = |s: &Self, p: PlayerId, of: TypeSet| -> Vec<ObjId> {
            s.permanents_of(p)
                .filter(|id| {
                    s.can_be_sacrificed(*id)
                        && s.characteristics(*id)
                            .is_some_and(|c| c.types.iter().any(|t| of.contains(t)))
                })
                .collect()
        };
        let mine = cands(self, me, named);
        let Some(first) = self.pick_or_stop(me, &mine, Choice::Decline) else {
            return;
        };
        let types = self
            .characteristics(first)
            .map_or_else(TypeSet::default, |c| c.types);
        self.sacrifice(first);
        // CR 101.4: every choice, then every sacrifice.
        let mut gone = Vec::new();
        let mut declined = Vec::new();
        for p in self.in_turn_order() {
            if p == me {
                continue;
            }
            let theirs = cands(self, p, types);
            match self.pick_or_stop(p, &theirs, Choice::Decline) {
                Some(id) => gone.push(id),
                None => declined.push(p),
            }
        }
        self.sacrifice_all(&gone);
        for p in declined {
            self.lose_life(p, 2);
            self.draw_cards_by(me, 1);
        }
    }

    /// Invasion of Alara.
    fn exile_two_cast_one(&mut self, me: PlayerId) {
        let mut found: Vec<ObjId> = Vec::new();
        let mut others: Vec<ObjId> = Vec::new();
        while found.len() < 2 {
            let Some(top) = self.player(me).library.last().copied() else {
                break;
            };
            let fits = !self.card_chars(top).is_land() && self.mana_value(&self.objects[top]) <= 4;
            let new = self.move_object(top, Zone::Exile, false);
            // A library card that didn't leave would be met again.
            if self.is_in(top, Zone::Library) {
                break;
            }
            if fits {
                found.push(new);
            } else {
                others.push(new);
            }
        }
        found.retain(|c| self.is_in(*c, Zone::Exile));
        if let Some(c) = self.pick_or_stop(me, &found, Choice::Decline)
            && self.offer_exile_cast_by(c, AltCast::Free, me)
        {
            found.retain(|x| *x != c);
        }
        if let Some(c) = self.pick_from(me, &found) {
            found.retain(|x| *x != c);
            self.put_in_hand(c);
        }
        // The one neither cast nor put into the hand stays in exile (its
        // ruling); the bottom is for the cards exiled before the two.
        let mut rest = self.still_in(&others, Zone::Exile);
        rand::seq::SliceRandom::shuffle(rest.as_mut_slice(), &mut self.rng);
        for c in rest {
            self.move_object(c, Zone::Library, false);
        }
    }
}
