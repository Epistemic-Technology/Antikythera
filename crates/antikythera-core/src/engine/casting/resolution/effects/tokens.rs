//! Tokens and emblems created as an effect resolves (CR 111, 114), and the
//! keyword actions that create tokens.

use super::on_battlefield;
use crate::card::{
    CardRef, CounterKind, Effect, Modification, Num, PtValue, Recipient, TargetSpec,
};
use crate::decision::{Choice, DecisionKind};
use crate::engine::casting::EffectCtx;
use crate::ids::{ObjId, PlayerId};
use crate::state::{Chosen, Duration, GameState, ObjKind, Target, Zone};
use smallvec::SmallVec;

impl GameState {
    /// `Effect::CreateEmblem` for the players of `who`.
    pub(in crate::engine::casting) fn create_emblem_for_effect(
        &mut self,
        ctx: &EffectCtx,
        emblem: CardRef,
        who: Recipient,
    ) {
        for t in self.recipients(ctx, who) {
            if let Target::Player(p) = t {
                self.create_emblem(emblem, p);
            }
        }
    }

    /// `Effect::CreateEmblem` for the controller.
    pub(in crate::engine::casting) fn create_emblem_effect(
        &mut self,
        ctx: &EffectCtx,
        emblem: CardRef,
    ) {
        let id = self.create_emblem(emblem, ctx.controller);
        if self.pool.get(emblem).ability_ids.iter().any(|a| {
            matches!(
                self.pool.ability(*a),
                crate::card::AbilityDef::PlayExiled { .. }
            )
        }) {
            self.play_emblems.push((id, ctx.source));
        }
        // "Choose a creature type. You get an emblem with
        // \"Creatures you control of the chosen type get +3/+3
        // ...\"" (Oko, Shadowmoor Scion): the emblem keeps the
        // choice its statics read.
        if ctx.chosen != Chosen::None {
            self.objects[id].chosen = ctx.chosen;
            self.cbump();
        }
    }

    /// `Effect::CreateToken`.
    pub(in crate::engine::casting) fn create_token_effect(
        &mut self,
        ctx: &mut EffectCtx,
        token: CardRef,
        count: Num,
        who: Recipient,
        tapped: bool,
        attached: Option<Recipient>,
    ) {
        // CR 303.4f: an Aura token enters attached to what it was
        // created attached to; with nothing it could enchant there
        // (no target chosen, or one now illegal), it isn't created.
        // "For each Rat you control, create a Wicked Role token
        // attached to that Rat": one creation for each object.
        let hosts: SmallVec<[Option<ObjId>; 2]> = if let Some(r) = attached {
            {
                let spec = self
                    .pool
                    .get(token)
                    .enchant()
                    .unwrap_or(TargetSpec::Creature);
                let mut hosts: SmallVec<[Option<ObjId>; 2]> = SmallVec::new();
                for t in self.recipients(ctx, r) {
                    // CR 303.4i: nor attached to something with
                    // protection from it (a Role and protection
                    // from enchantments).
                    let protected = |st: &Self, h: ObjId| {
                        st.protected_from_attachment(&st.printed(token), None, h, ctx.controller)
                    };
                    if let Some(h) = on_battlefield(self, t)
                        && self.is_legal_attachment(spec, h)
                        && !protected(self, h)
                        && !hosts.contains(&Some(h))
                    {
                        hosts.push(Some(h));
                    }
                }
                if hosts.is_empty() {
                    ctx.created_tokens.clear();
                    return;
                }
                hosts
            }
        } else {
            smallvec::smallvec![None]
        };
        ctx.earlier_tokens.append(&mut ctx.created_tokens);
        let sized = self.token_pt.take();
        // "Each player discards all the cards in their hand, then
        // creates that many 2/2 black Zombie creature tokens"
        // (Awaken the Erstwhile): each player's own discards, as
        // for "then draws that many cards".
        let each = who == crate::card::Recipient::EachPlayer
            && matches!(count, crate::card::Num::Count(_));
        if each && let Some(l) = &mut self.this_way {
            l.each_draws = true;
        }
        let mut clues: SmallVec<[(PlayerId, u32); 1]> = SmallVec::new();
        for host in hosts {
            for t in self.recipients(ctx, who) {
                if let Target::Player(p) = t {
                    if each {
                        self.set_acting(Some(p));
                    }
                    let n = self.eval_num(count, ctx);
                    if self.pool.investigating && self.pool.lookup("Clue") == Some(token) {
                        clues.push((p, n));
                    }
                    // CR 614.1a: token-creation replacement effects.
                    for (def, k) in self.tokens_to_create(p, token, n) {
                        for _ in 0..k {
                            // Tokens created instead of these, or beside
                            // them, enter tapped too (Jinnie Fay's and
                            // Chatterfang's rulings).
                            let id = self.create_token_with(def, p, tapped);
                            if def == token
                                && let Some(h) = host
                            {
                                self.attach(id, h);
                            }
                            // CR 111.3: "an X/X ... token", X part of
                            // its copiable values (CR 707.2).
                            if def == token
                                && let Some(v) = sized
                                && self.objects[id].zone == Zone::Battlefield
                            {
                                self.objects[id].sized = u8::try_from(v.max(0)).unwrap_or(u8::MAX);
                                self.cbump();
                            }
                            ctx.created = Some(id);
                            ctx.created_tokens.push(id);
                        }
                    }
                }
            }
        }
        if each {
            self.set_acting(None);
            if let Some(l) = &mut self.this_way {
                l.each_draws = false;
            }
        }
        if !clues.is_empty() {
            self.note_investigating(ctx, &clues);
        }
    }

    /// CR 701.16a: to investigate is to create a Clue token. The card
    /// language compiles it to that, so a card that says "investigate" is
    /// taken to, and one that only creates a Clue isn't (no card does
    /// both).
    #[cold]
    #[inline(never)]
    fn note_investigating(&mut self, ctx: &EffectCtx, clues: &[(PlayerId, u32)]) {
        let def = self.source_def(ctx);
        if !self.pool.get(def).oracle_text.contains("nvestigate") {
            return;
        }
        for &(player, n) in clues {
            for _ in 0..n {
                self.log_event(crate::card::TurnEvent::Investigated, player, 1);
                self.emit(crate::event::Event::Acted {
                    player,
                    obj: None,
                    action: crate::card::KeywordAction::Investigate,
                    n: 1,
                });
            }
        }
    }

    /// `Effect::Endure`.
    pub(in crate::engine::casting) fn endure_effect(
        &mut self,
        ctx: &mut EffectCtx,
        what: Recipient,
        count: Num,
        token: CardRef,
    ) {
        let n = self.eval_num(count, ctx);
        // A source that has left the battlefield still endures:
        // its last controller creates the token.
        if what == Recipient::Source
            && self
                .objects
                .get(ctx.source)
                .is_none_or(|o| o.zone != Zone::Battlefield)
        {
            let id = ctx.source;
            self.endure(ctx, id, n, token);
            return;
        }
        let mut found = self.recipients(ctx, what);
        // The same for "it", a creature that entered and has left since
        // (Warden of the Grove).
        if found.is_empty()
            && what == Recipient::TriggeringObject
            && let Some(id) = ctx.trigger_obj
        {
            found.push(Target::Object(id));
        }
        for t in found {
            if let Target::Object(id) = t {
                self.endure(ctx, id, n, token);
            }
        }
    }

    /// `Effect::Amass`.
    pub(in crate::engine::casting) fn amass_effect(
        &mut self,
        ctx: &mut EffectCtx,
        count: Num,
        token: CardRef,
    ) {
        let n = self.eval_num(count, ctx);
        let p = ctx.controller;
        let Some(army) = self.pool.subtype_lookup("Army") else {
            return;
        };
        let armies = |s: &Self| -> SmallVec<[ObjId; 4]> {
            s.permanents_of(p)
                .filter(|id| {
                    s.characteristics(*id)
                        .is_some_and(|c| c.is_creature() && c.has_subtype(army))
                })
                .collect()
        };
        let mut found = armies(self);
        if found.is_empty() {
            // CR 614.1a: an Army made twice is two Armies; one of
            // them gets the counters (CR 701.47a).
            for (d, k) in self.tokens_to_create(p, token, 1) {
                for _ in 0..k {
                    self.create_token(d, p);
                }
            }
            // The Army has entered, a 0/0, before the counters are put on
            // it (Mentor of the Meek sees its power; CR 701.47a).
            if !self.held_keep {
                self.release_enters();
            }
            found = armies(self);
        }
        // CR 701.47a: "Choose an Army creature you control."
        let id = match found.as_slice() {
            [] => return,
            [one] => *one,
            several => {
                let options = several
                    .iter()
                    .map(|id| Choice::Target(Target::Object(*id)))
                    .collect();
                several[self.choose_mid(p, DecisionKind::ChooseCard, options)]
            }
        };
        self.add_counters(id, CounterKind::PlusOnePlusOne, n);
        // "If it isn't a [subtype], it becomes a [subtype] in addition to
        // its other types.": the token's own creature type.
        let kind = self
            .pool
            .get(token)
            .subtypes
            .iter()
            .filter_map(|s| self.pool.subtype_lookup(s))
            .find(|s| s.is_creature_type() && *s != army);
        if let Some(kind) = kind
            && self
                .characteristics(id)
                .is_some_and(|c| !c.has_subtype(kind))
        {
            self.effect_on(
                ctx,
                id,
                smallvec::smallvec![Modification::AddSubtype(kind)],
                Duration::Permanent,
            );
        }
        // "attach this Equipment to the amassed Army".
        ctx.created = Some(id);
    }

    /// `Effect::EmpowerJace`.
    pub(in crate::engine::casting) fn empower_jace_effect(
        &mut self,
        ctx: &EffectCtx,
        count: Num,
        token: CardRef,
    ) {
        let n = self.eval_num(count, ctx);
        let p = ctx.controller;
        let Some(jace) = self.pool.subtype_lookup("Jace") else {
            return;
        };
        let jaces = |s: &Self| -> SmallVec<[ObjId; 4]> {
            s.permanents_of(p)
                .filter(|id| {
                    s.objects[*id].kind == ObjKind::Token
                        && s.characteristics(*id)
                            .is_some_and(|c| c.is_planeswalker() && c.has_subtype(jace))
                })
                .collect()
        };
        let mut found = jaces(self);
        if found.is_empty() {
            for (d, k) in self.tokens_to_create(p, token, 1) {
                for _ in 0..k {
                    self.create_token(d, p);
                }
            }
            // It has entered before the counters are put on it (CR
            // 701.71a).
            if !self.held_keep {
                self.release_enters();
            }
            found = jaces(self);
        }
        // CR 701.71a: "Choose a Jace planeswalker token you control."
        let id = match found.as_slice() {
            [] => return,
            [one] => *one,
            several => {
                let options = several
                    .iter()
                    .map(|id| Choice::Target(Target::Object(*id)))
                    .collect();
                several[self.choose_mid(p, DecisionKind::ChooseCard, options)]
            }
        };
        self.add_counters(id, CounterKind::Loyalty, n);
    }

    /// `Effect::CreatedPt`.
    pub(in crate::engine::casting) fn created_pt_effect(
        &mut self,
        ctx: &EffectCtx,
        power: Num,
        toughness: Num,
    ) {
        let p = i32::try_from(self.eval_num(power, ctx)).unwrap_or(i32::MAX);
        let t = i32::try_from(self.eval_num(toughness, ctx)).unwrap_or(i32::MAX);
        let tokens: Vec<ObjId> = ctx
            .created_tokens
            .iter()
            .copied()
            .filter(|id| {
                self.objects
                    .get(*id)
                    .is_some_and(|o| o.zone == Zone::Battlefield)
            })
            .collect();
        for id in tokens {
            self.effect_on(
                ctx,
                id,
                smallvec::smallvec![Modification::SetPt {
                    power: PtValue::Fixed(p),
                    toughness: PtValue::Fixed(t),
                }],
                Duration::Permanent,
            );
        }
    }

    /// `Effect::Incubate`.
    pub(in crate::engine::casting) fn incubate_effect(
        &mut self,
        ctx: &mut EffectCtx,
        count: Num,
        token: CardRef,
        times: Num,
    ) {
        // CR 701.53a: it enters with the counters (CR 122.6).
        let n = self.eval_num(count, ctx);
        let times = self.eval_num(times, ctx);
        // CR 614.1a: token-creation replacement effects apply. The counters
        // are something the effect specifies, not a characteristic of the
        // Incubator, so tokens made instead or as well enter with them too
        // (the rulings of Jinnie Fay and Chatterfang).
        for _ in 0..times {
            for (d, k) in self.tokens_to_create(ctx.controller, token, 1) {
                for _ in 0..k {
                    let counters = (n > 0).then_some((CounterKind::PlusOnePlusOne, n));
                    let new = self.create_token_entering(
                        d,
                        ctx.controller,
                        crate::engine::replace::Enter {
                            tapped: false,
                            counters,
                            ..crate::engine::replace::Enter::default()
                        },
                    );
                    if self.objects.contains_key(new) {
                        ctx.created = Some(new);
                    }
                }
            }
        }
    }

    /// `Effect::Recruit`.
    pub(in crate::engine::casting) fn recruit_effect(
        &mut self,
        ctx: &mut EffectCtx,
        token: CardRef,
    ) {
        // CR 701.70a: draw, then discard; a 1/1 white Human
        // Soldier if the discarded card was a nonland card.
        let effects = [
            Effect::DrawCards {
                count: crate::card::Num::N(1),
                who: crate::card::Recipient::You,
            },
            Effect::Discard {
                count: crate::card::Num::N(1),
                who: crate::card::Recipient::You,
            },
            Effect::IfThisWay {
                cond: crate::card::ThisWayCond {
                    verb: crate::card::ThisWay::Discarded,
                    filter: Some(Box::new(crate::card::ObjFilter {
                        not_types: crate::card::TypeSet::of([crate::card::CardType::Land]),
                        ..crate::card::ObjFilter::default()
                    })),
                    negated: false,
                    by_you: true,
                    at_least: 0,
                    shared_type: false,
                    shared_color: false,
                    shared_name: false,
                    last: false,
                    as_put: false,
                },
                then: vec![Effect::CreateToken {
                    token,
                    count: crate::card::Num::N(1),
                    who: crate::card::Recipient::You,
                    tapped: false,
                    attached: None,
                }],
            },
        ];
        for e in &effects {
            self.apply_effect(ctx, e);
        }
    }

    /// `Effect::CreateTokenCopy`.
    #[allow(clippy::too_many_lines)]
    pub(in crate::engine::casting) fn create_token_copy_effect(
        &mut self,
        ctx: &mut EffectCtx,
        effect: &Effect,
    ) {
        let Effect::CreateTokenCopy {
            of,
            except,
            count,
            tapped,
            who,
            except_from,
        } = effect
        else {
            unreachable!("not `Effect::CreateTokenCopy`")
        };
        // "Target player creates a token that's a copy of ...": the
        // token is that player's (CR 111.2).
        let maker = match who {
            None => ctx.controller,
            Some(w) => match self.recipients(ctx, *w).into_iter().find_map(|t| match t {
                Target::Player(p) => Some(p),
                Target::Object(_) => None,
            }) {
                Some(p) => p,
                None => return,
            },
        };
        let x = except_from.or_else(|| {
            except.then(|| {
                self.except_card(ctx)
                    .expect("a resolving spell or its last known information exists")
            })
        });
        let n = self.eval_num(*count, ctx);
        ctx.created_tokens.clear();
        // "When this creature dies, ... create a token that's a copy
        // of it": the copiable values it last had on the
        // battlefield (CR 111.12, 707.2).
        let left = match of {
            Recipient::Source => Some(ctx.source),
            Recipient::TriggeringObject | Recipient::SameObject => ctx.trigger_obj,
            // CR 608.2h: a target that left uses its last known
            // information (Vesuvan Duplimancy).
            Recipient::TriggerSpellTarget => ctx.trigger_other,
            // "Whenever you discard a creature card, ... a copy of that
            // card" (Hashaton, Scarab's Fist) with the card gone from the
            // graveyard, or from exile for its madness.
            Recipient::TriggeringCard => ctx
                .trigger_obj
                .and_then(|o| self.lki.get(&o)?.moved_to)
                .filter(|id| !self.objects.contains_key(*id)),
            // The Aura and what it enchanted left at once: what it was on
            // as it last existed. An Aura that went to the graveyard
            // because its host had left was on nothing (Followed
            // Footsteps' rulings).
            Recipient::Attached if !self.objects.contains_key(ctx.source) => self
                .lki
                .get(&ctx.source)
                .and_then(|l| l.object.attached_to)
                .filter(|h| !self.unattached_from.contains(&(ctx.source, *h))),
            _ => None,
        }
        .filter(|id| {
            self.objects
                .get(*id)
                // "When you cast this spell, create a token that's a copy
                // of it" (Osgood, Operation Double): a spell on the stack
                // has copiable values too (CR 707.2), taken below.
                .is_none_or(|o| !matches!(o.zone, Zone::Battlefield | Zone::Stack))
        });
        // "Exile this card from your graveyard ...: Create a token
        // that's a copy of it" (embalm, CR 702.128a): the card in
        // exile, its printed values (CR 707.2).
        let left = left.filter(|id| {
            !(*of == Recipient::Source
                && self
                    .lki
                    .get(id)
                    .is_some_and(|l| l.object.zone == Zone::Graveyard)
                && self
                    .current_object(*id)
                    .is_some_and(|n| self.objects[n].zone == Zone::Exile))
        });
        if let Some(left) = left {
            if let Some(l) = self
                .lki
                .get(&left)
                // A spell that was countered, or has resolved, is copied as
                // it last was on the stack (CR 608.2h).
                .filter(|l| {
                    l.object.zone == Zone::Battlefield
                        || (*of == Recipient::TriggeringCard
                            && matches!(l.object.zone, Zone::Graveyard | Zone::Exile))
                        || (l.object.zone == Zone::Stack
                            && matches!(l.object.kind, ObjKind::Card | ObjKind::Token))
                })
            {
                let (def, was, sized) = (l.object.def, l.object.except, l.object.sized);
                let over = self.except_over(x, was);
                for (d, k) in self.copies_to_create(maker, def, over, n) {
                    for _ in 0..k {
                        let new = if d == def {
                            self.create_token_copy_of(def, over, sized, maker, *tapped)
                        } else {
                            self.create_token_with(d, maker, *tapped)
                        };
                        ctx.created = Some(new);
                        ctx.created_tokens.push(new);
                    }
                }
            }
            return;
        }
        let gone = self.left_permanent(ctx, *of).map(Target::Object);
        let recipients = self.recipients(ctx, *of);
        for t in recipients {
            // A permanent, or a card in a graveyard or exile ("Exile
            // target creature card from a graveyard. Create a token
            // that's a copy of it."): a card's copiable values are
            // its printed ones (CR 707.2). "Exile X target creature
            // cards from your graveyard. For each card exiled this
            // way, create a token that's a copy of that card": a
            // target this resolution exiled is found in exile (CR
            // 400.7). "Exile target attacking creature. Create a token
            // that's a copy of that creature." (Nemesis Trap): the
            // creature as it last existed, not its card.
            let t = match (gone, t) {
                (Some(g), _) => g,
                (None, Target::Object(id)) if !self.objects.contains_key(id) => self
                    .current_object(id)
                    .filter(|n| self.objects[*n].zone == Zone::Exile)
                    .map_or(t, Target::Object),
                _ => t,
            };
            if let Some(id) = on_battlefield(self, t).or_else(|| self.copiable_card(t)) {
                // CR 614.1a: token-creation replacement effects
                // ("twice that many of those tokens").
                let def = self.objects[id].def;
                let over = self.except_over(x, self.objects[id].except);
                for (d, k) in self.copies_to_create(maker, def, over, n) {
                    for _ in 0..k {
                        let new = if d == def {
                            self.create_token_copy(id, maker, x, *tapped)
                        } else {
                            self.create_token_with(d, maker, *tapped)
                        };
                        ctx.created = Some(new);
                        ctx.created_tokens.push(new);
                    }
                }
            } else if let Target::Object(id) = t
                && let Some(l) = self
                    .lki
                    .get(&id)
                    .filter(|l| l.object.zone == Zone::Battlefield)
            {
                // "Return target creature to its owner's hand. You
                // create a token that's a copy of that creature"
                // (Supplant Form): the copiable values it last had
                // on the battlefield (CR 608.2h, 707.2).
                let (def, was, sized) = (l.object.def, l.object.except, l.object.sized);
                let over = self.except_over(x, was);
                for (d, k) in self.copies_to_create(maker, def, over, n) {
                    for _ in 0..k {
                        let new = if d == def {
                            self.create_token_copy_of(def, over, sized, maker, *tapped)
                        } else {
                            self.create_token_with(d, maker, *tapped)
                        };
                        ctx.created = Some(new);
                        ctx.created_tokens.push(new);
                    }
                }
            }
        }
    }
}

/// What only this family calls.
impl GameState {
    /// CR 701.63a: `id` endures `n`: its controller chooses `n` +1/+1
    /// counters on it (`choose "1"`) or an `n`/`n` white Spirit token
    /// (`choose "2"`). One that has left the battlefield, or that
    /// counters can't be put on (Solemnity), gets no counters: its (last)
    /// controller creates the token. Endure 0 does nothing (CR 701.63b).
    #[cold]
    #[inline(never)]
    fn endure(&mut self, ctx: &mut EffectCtx, id: ObjId, n: u32, token: crate::card::CardRef) {
        if n == 0 {
            return;
        }
        let here = self
            .objects
            .get(id)
            .filter(|o| o.zone == Zone::Battlefield)
            .map(|o| o.controller);
        let Some(p) = here.or_else(|| self.lki.get(&id).map(|l| l.object.controller)) else {
            return;
        };
        let def = self
            .objects
            .get(ctx.source)
            .or_else(|| self.lki.get(&ctx.source).map(|l| &l.object))
            .map_or(token, |o| o.def);
        let counters = here.is_some()
            && !self.counters_denied(id, CounterKind::PlusOnePlusOne)
            && self.choose_mid(
                p,
                DecisionKind::ChooseOption { def },
                vec![Choice::Mode(0), Choice::Mode(1)],
            ) == 0;
        if counters {
            self.add_counters(id, CounterKind::PlusOnePlusOne, n);
            return;
        }
        // CR 614.1a: token-creation replacement effects apply.
        for (d, k) in self.tokens_to_create(p, token, 1) {
            for _ in 0..k {
                let new = self.create_token_with(d, p, false);
                // An X/X Spirit: the 0/0 made that size.
                if d == token
                    && self.objects.contains_key(new)
                    && self
                        .pool
                        .get(token)
                        .printed
                        .is_some_and(|c| u32::try_from(c.power).ok() != Some(n))
                {
                    let size = i32::try_from(n).unwrap_or(i32::MAX);
                    self.effect_on(
                        ctx,
                        new,
                        smallvec::smallvec![Modification::SetPt {
                            power: PtValue::Fixed(size),
                            toughness: PtValue::Fixed(size),
                        }],
                        Duration::Permanent,
                    );
                }
                ctx.created = Some(new);
            }
        }
    }
}
