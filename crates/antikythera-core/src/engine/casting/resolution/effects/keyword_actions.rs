//! Keyword actions and designations as an effect resolves (CR 701) that
//! don't belong to another family: attaching, exploring, conniving, the
//! monarch and the initiative, and the like.

use super::on_battlefield;
use crate::card::{Behold, CounterKind, Effect, Keyword, Num, Recipient};
use crate::decision::{Choice, DecisionKind};
use crate::engine::casting::EffectCtx;
use crate::event::Event;
use crate::ids::{ObjId, PlayerId};
use crate::state::{AltCast, GameState, Target, Zone};
use smallvec::SmallVec;

impl GameState {
    /// `Effect::Attach`.
    pub(in crate::engine::casting) fn attach_effect(
        &mut self,
        ctx: &mut EffectCtx,
        what: Recipient,
        to: Recipient,
    ) {
        let to = self.recipients(ctx, to);
        let host = to.iter().find_map(|t| on_battlefield(self, *t));
        let player = to.iter().find_map(|t| match t {
            Target::Player(p) => Some(*p),
            Target::Object(_) => None,
        });
        if host.is_none() && player.is_none() {
            ctx.nothing_done();
            return;
        }
        let mut any = false;
        let objs: SmallVec<[ObjId; 2]> = if what == Recipient::Source {
            self.source_permanent(ctx).into_iter().collect()
        } else {
            self.recipients(ctx, what)
                .into_iter()
                .filter_map(|t| on_battlefield(self, t))
                .collect()
        };
        for obj in objs {
            let Some(host) = host else {
                if let Some(p) = player {
                    any |= self.attach_to_player(obj, p);
                }
                continue;
            };
            let before = self.objects[obj].attached_to;
            self.attach(obj, host);
            // "When one or more Equipment become attached to that
            // creature this way" (Thorin, Mountain-king): one
            // already attached to it doesn't become attached.
            if before != Some(host) && self.objects[obj].attached_to == Some(host) {
                any = true;
                if let Some(log) = self.this_way.as_mut() {
                    log.attached.push((obj, host));
                }
            }
        }
        // "You may attach an Equipment you control to that creature. If you
        // do, ...": it stayed where it was (CR 701.3b).
        if !any {
            ctx.nothing_done();
        }
    }

    /// `Effect::Unattach`.
    pub(in crate::engine::casting) fn unattach_effect(&mut self, ctx: &EffectCtx, what: Recipient) {
        for t in self.recipients(ctx, what) {
            let Some(id) = on_battlefield(self, t) else {
                continue;
            };
            if let Some(from) = self.objects[id].attached_to.take() {
                self.cbump();
                self.emit(Event::Unattached { obj: id, from });
            }
        }
    }

    /// `Effect::BecomeMonarch`.
    pub(in crate::engine::casting) fn become_monarch_effect(
        &mut self,
        ctx: &EffectCtx,
        who: Recipient,
    ) {
        for t in self.recipients(ctx, who) {
            if let Target::Player(p) = t {
                self.become_monarch(p);
            }
        }
    }

    /// `Effect::TakeInitiative`.
    pub(in crate::engine::casting) fn take_initiative_effect(
        &mut self,
        ctx: &EffectCtx,
        who: Recipient,
    ) {
        for t in self.recipients(ctx, who) {
            if let Target::Player(p) = t {
                self.take_initiative(p);
            }
        }
    }

    /// `Effect::Explore`.
    pub(in crate::engine::casting) fn explore_effect(
        &mut self,
        ctx: &EffectCtx,
        what: Recipient,
        times: Num,
    ) {
        let times = self.eval_num(times, ctx);
        for _ in 0..times {
            for (id, p) in self.acting_permanents(ctx, what) {
                let nothing = self.player(p).library.is_empty();
                let land = self.explore(id, p);
                // CR 701.44c: it explored, whatever was revealed
                // and even if it has left the battlefield.
                self.emit(Event::Explored {
                    obj: id,
                    land,
                    nothing,
                });
            }
        }
    }

    /// `Effect::Adapt`.
    pub(in crate::engine::casting) fn adapt_effect(&mut self, ctx: &EffectCtx, n: u32) {
        if let Some(id) = self.source_permanent(ctx) {
            // "The next time target creature adapts this turn, it adapts as
            // though it had no +1/+1 counters on it."
            let anew = self.rare.as_mut().is_some_and(|r| {
                let had = r.readapts.len();
                r.readapts.retain(|x| *x != id);
                r.readapts.len() < had
            });
            if anew || self.objects[id].counters(CounterKind::PlusOnePlusOne) == 0 {
                self.add_counters(id, CounterKind::PlusOnePlusOne, n);
            }
        }
    }

    /// `Effect::Harness`.
    pub(in crate::engine::casting) fn harness_effect(&mut self, ctx: &EffectCtx) {
        if let Some(o) = self.objects.get_mut(ctx.source)
            && o.zone == Zone::Battlefield
        {
            o.marks |= crate::state::OBJ_HARNESSED;
        }
    }

    /// `Effect::BecomeRenowned`.
    pub(in crate::engine::casting) fn become_renowned_effect(&mut self, ctx: &EffectCtx) {
        // CR 702.112b: only a permanent; one that has left the
        // battlefield doesn't become renowned.
        if let Some(o) = self.objects.get_mut(ctx.source)
            && o.zone == Zone::Battlefield
        {
            o.marks |= crate::state::OBJ_RENOWNED;
            // "Whenever a creature you control becomes renowned".
            let player = o.controller;
            // "As long as this creature is renowned" (Goblin Glory
            // Chaser).
            self.cbump();
            self.emit(Event::Acted {
                player,
                obj: Some(ctx.source),
                action: crate::card::KeywordAction::Renowned,
                n: 1,
            });
        }
    }

    /// `Effect::BecomePrepared`.
    pub(in crate::engine::casting) fn become_prepared_effect(
        &mut self,
        ctx: &EffectCtx,
        what: Recipient,
        on: bool,
    ) {
        for t in self.recipients(ctx, what) {
            if let Target::Object(id) = t {
                if on {
                    self.become_prepared(id);
                } else if let Some(id) = on_battlefield(self, t) {
                    // "It becomes unprepared" (CR 722.3a).
                    self.objects[id].marks &= !crate::state::OBJ_PREPARED;
                }
            }
        }
    }

    /// `Effect::Suspect`.
    pub(in crate::engine::casting) fn suspect_effect(
        &mut self,
        ctx: &EffectCtx,
        what: Recipient,
        on: bool,
    ) {
        for t in self.recipients(ctx, what) {
            if let Some(id) = on_battlefield(self, t) {
                // CR 701.60b: a permanent already suspected can't
                // become suspected again; nothing changes.
                // "can't become suspected" (Airtight Alibi).
                if on
                    && self
                        .characteristics(id)
                        .is_some_and(|c| c.has(Keyword::CantBeSuspected))
                {
                    continue;
                }
                if on {
                    if !self.objects[id].suspected() {
                        let t = self.tick();
                        let objects = &self.objects;
                        self.suspect_stamps
                            .retain(|(x, _)| *x != id && objects.contains_key(*x));
                        self.suspect_stamps.push((id, t));
                    }
                    self.objects[id].marks |= crate::state::OBJ_SUSPECTED;
                } else {
                    self.objects[id].marks &= !crate::state::OBJ_SUSPECTED;
                }
            }
        }
        self.cbump();
    }

    /// `Effect::BlightBy`.
    pub(in crate::engine::casting) fn blight_by_effect(
        &mut self,
        ctx: &EffectCtx,
        who: Recipient,
        n: u32,
    ) {
        for t in self.recipients(ctx, who) {
            let Target::Player(p) = t else { continue };
            let options: Vec<Choice> = self
                .blight_candidates(p)
                .map(|id| Choice::Target(Target::Object(id)))
                .collect();
            if options.is_empty() {
                continue;
            }
            let k = self.choose_mid(p, DecisionKind::ChooseCard, options.clone());
            if let Choice::Target(Target::Object(id)) = options[k] {
                // CR 701.68a: the blighting player puts them.
                let was = self.effect_controller.replace(p);
                self.add_counters(id, CounterKind::MinusOneMinusOne, n);
                self.effect_controller = was;
            }
        }
    }

    /// `Effect::Airbend`.
    pub(in crate::engine::casting) fn airbend_effect(
        &mut self,
        ctx: &mut EffectCtx,
        what: Recipient,
    ) {
        // CR 701.65a: exile the permanents and/or spells; each card
        // exiled this way may be cast by its owner for {2} rather
        // than its mana cost for as long as it remains exiled. A
        // token or a copy of a spell ceases to exist (CR 111.7,
        // 707.10a).
        let mut bent = false;
        let ts = self.recipients(ctx, what);
        let together = self.begin_together(ts.len());
        for t in ts {
            let Target::Object(id) = t else { continue };
            let Some(o) = self.objects.get(id) else {
                continue;
            };
            if !matches!(o.zone, Zone::Battlefield | Zone::Stack) {
                continue;
            }
            let card =
                o.kind == crate::state::ObjKind::Card && !(o.zone == Zone::Stack && o.cast.copy());
            let new = self.move_object(id, Zone::Exile, true);
            ctx.created = Some(new);
            bent = true;
            if !card {
                continue;
            }
            // CR 730.3c: each card of a merged permanent was exiled.
            let mut cards = self.merged_siblings(&[], new);
            cards.insert(0, new);
            for c in cards {
                if let Some(n) = self.objects.get_mut(c)
                    && n.zone == Zone::Exile
                {
                    n.alt = AltCast::Airbent;
                    let owner = n.owner;
                    self.player_mut(owner).adventures_in_exile += 1;
                }
            }
        }
        self.end_together(together);
        // CR 701.65b: one or more objects exiled to airbend.
        if bent {
            self.note_bend(ctx.controller, crate::card::KeywordAction::Airbend);
        }
    }

    /// `Effect::Earthbend`.
    pub(in crate::engine::casting) fn earthbend_effect(
        &mut self,
        ctx: &mut EffectCtx,
        count: Num,
        to: Recipient,
    ) {
        // CR 701.66a: the land becomes a 0/0 creature with haste
        // in addition to its other types, gets N +1/+1 counters,
        // and returns tapped when it dies or is put into exile.
        let effects = [
            Effect::Animate {
                to,
                types: crate::card::TypeSet::of([crate::card::CardType::Creature]),
                subtypes: crate::card::SubtypeSet::default(),
                pt: Some((0, 0)),
                colors: None,
                keywords: crate::card::KeywordSet::NONE.with(Keyword::Haste),
                indefinite: true,
                loses_abilities: false,
                in_addition: true,
                supertype: None,
                name: None,
                size: None,
                set_types: false,
            },
            Effect::AddCounters {
                kind: CounterKind::PlusOnePlusOne,
                count,
                to,
            },
            Effect::Delayed {
                ability: self.pool.builtin(crate::card::Builtin::EarthbendReturn),
                about: to,
                this_turn: false,
                watch_source: false,
            },
        ];
        for e in &effects {
            self.apply_effect(ctx, e);
        }
        // CR 701.66b: the delayed trigger was created, for a land
        // still there to be its subject.
        if self
            .recipients(ctx, to)
            .iter()
            .any(|t| matches!(t, Target::Object(id) if self.objects.get(*id).is_some_and(|o| o.zone == Zone::Battlefield)))
        {
            self.note_bend(ctx.controller, crate::card::KeywordAction::Earthbend);
        }
    }

    /// `Effect::Monstrosity`.
    pub(in crate::engine::casting) fn monstrosity_effect(&mut self, ctx: &EffectCtx, n: Num) {
        // CR 701.37a: only a permanent that isn't monstrous; one
        // that has left the battlefield does nothing.
        let n = self.eval_num(n, ctx);
        if let Some(id) = self.source_permanent(ctx)
            && !self.objects[id].monstrous()
        {
            self.add_counters(id, CounterKind::PlusOnePlusOne, n);
            self.objects[id].marks |= crate::state::OBJ_MONSTROUS;
            // "As long as this creature is monstrous" (CR 701.37b).
            self.cbump();
            // "When this creature becomes monstrous" (CR 701.37b);
            // its N is the trigger's amount ("X", CR 701.37c).
            let player = self.objects[id].controller;
            self.emit(Event::Acted {
                player,
                obj: Some(id),
                action: crate::card::KeywordAction::Monstrous,
                n,
            });
        }
    }

    /// `Effect::ConniveN`.
    pub(in crate::engine::casting) fn connive_n_effect(
        &mut self,
        ctx: &EffectCtx,
        what: Recipient,
        n: Num,
    ) {
        let n = self.eval_num(n, ctx);
        // CR 701.50e: connive 0 is no connive event: nothing to replace, and
        // nothing triggers.
        if n == 0 {
            return;
        }
        for (id, p) in self.acting_permanents(ctx, what) {
            self.before_connive_or_explore(id, false);
            // CR 701.50e: draw X, then discard X; a counter for
            // each nonland card discarded this way.
            self.draw_n(p, n);
            let mut nonland = 0;
            for _ in 0..n {
                let options: Vec<Choice> = self
                    .player(p)
                    .hand
                    .iter()
                    .map(|c| Choice::Discard {
                        card: *c,
                        def: self.objects[*c].def,
                    })
                    .collect();
                if options.is_empty() {
                    break;
                }
                let k = self.choose_mid(p, DecisionKind::Discard, options.clone());
                if let Choice::Discard { card, def } = options[k] {
                    nonland += u32::from(!self.pool.get(def).is_land());
                    self.discard_card(p, card);
                }
            }
            if nonland > 0 && self.objects.contains_key(id) {
                self.add_counters(id, CounterKind::PlusOnePlusOne, nonland);
            }
            self.note_act(p, Some(id), crate::card::KeywordAction::Connive);
        }
    }

    /// `Effect::Connive`.
    pub(in crate::engine::casting) fn connive_effect(&mut self, ctx: &EffectCtx, what: Recipient) {
        for (id, p) in self.acting_permanents(ctx, what) {
            self.before_connive_or_explore(id, false);
            self.draw_n(p, 1);
            let options: Vec<Choice> = self
                .player(p)
                .hand
                .iter()
                .map(|c| Choice::Discard {
                    card: *c,
                    def: self.objects[*c].def,
                })
                .collect();
            if !options.is_empty() {
                let k = self.choose_mid(p, DecisionKind::Discard, options.clone());
                if let Choice::Discard { card, def } = options[k] {
                    let nonland = !self.pool.get(def).is_land();
                    self.discard_card(p, card);
                    if nonland && self.objects.contains_key(id) {
                        self.add_counters(id, CounterKind::PlusOnePlusOne, 1);
                    }
                }
            }
            // CR 701.50b: it connived even if part of that was impossible.
            self.note_act(p, Some(id), crate::card::KeywordAction::Connive);
        }
    }

    /// `Effect::Blight`.
    pub(in crate::engine::casting) fn blight_effect(&mut self, ctx: &mut EffectCtx, n: u32) {
        // CR 701.68: a creature of the controller's choice.
        let p = ctx.controller;
        let options: Vec<Choice> = self
            .blight_candidates(p)
            .map(|id| Choice::Target(Target::Object(id)))
            .collect();
        if options.is_empty() {
            ctx.did = false;
        } else {
            let k = self.choose_mid(p, DecisionKind::ChooseCard, options.clone());
            if let Choice::Target(Target::Object(id)) = options[k] {
                self.add_counters(id, CounterKind::MinusOneMinusOne, n);
                // "the blighted creature" (Grub, Notorious Auntie).
                ctx.created = Some(id);
            }
        }
    }

    /// `Effect::CollectEvidence` of `COLLECT_EVIDENCE_X`.
    pub(in crate::engine::casting) fn collect_evidence_x_effect(&mut self, ctx: &mut EffectCtx) {
        // "you may collect evidence X. When you do, ...": X chosen as
        // it happens, up to the total mana value in the graveyard (CR
        // 107.3, 701.59a); the reflexive ability's X is it.
        let p = ctx.controller;
        let total: u32 = self
            .evidence_cards(p, ctx.source)
            .iter()
            .map(|(_, mv)| *mv)
            .sum();
        let max = total.min(99);
        let pick = self.choose_mid(
            p,
            DecisionKind::ChooseX { spell: ctx.source },
            (0..=max).rev().map(Choice::X).collect(),
        );
        let x = max.saturating_sub(u32::try_from(pick).unwrap_or(0));
        ctx.x = x;
        ctx.did = self.collect_evidence(p, x, ctx.source);
    }

    /// `Effect::BecomeAura`.
    pub(in crate::engine::casting) fn become_aura_effect(&mut self, ctx: &EffectCtx) {
        if let Some(o) = self.objects.get(ctx.source)
            && o.zone == Zone::Battlefield
            && let Some(face) = self.pool.get(o.card).aura_face
        {
            self.become_def(ctx.source, face);
        }
    }

    /// The permanent `id` has the definition `def` from now on.
    fn become_def(&mut self, id: ObjId, def: crate::card::CardRef) {
        let o = &self.objects[id];
        let (flags, legend) = (self.flags_of(o), self.legend_of(o));
        self.count_sources(flags, legend, false);
        self.objects[id].def = def;
        let o = &self.objects[id];
        let (flags, legend) = (self.flags_of(o), self.legend_of(o));
        self.count_sources(flags, legend, true);
        self.cbump();
    }

    /// `Effect::BecomeLicid`.
    pub(in crate::engine::casting) fn become_licid_effect(
        &mut self,
        ctx: &EffectCtx,
        to: Recipient,
        pay: &crate::mana::ManaCost,
    ) {
        let id = ctx.source;
        let Some(o) = self.objects.get(id).filter(|o| o.zone == Zone::Battlefield) else {
            return;
        };
        // Activated again in response, it is that Aura already: the second
        // effect only moves it, and each must be ended.
        let was = self
            .licids
            .iter()
            .find(|l| {
                l.obj == id
                    && self.pool.get(l.was).aura_face == Some(self.pool.unchanged_text(o.def))
            })
            .map_or(o.def, |l| l.was);
        let Some(face) = self.pool.get(was).aura_face else {
            return;
        };
        self.licids.push(crate::state::LicidEffect {
            obj: id,
            player: ctx.controller,
            pay: pay.clone(),
            was,
        });
        if self.objects[id].def != face {
            self.become_def(id, face);
            // CR 506.4: no longer a creature.
            self.remove_from_combat(id);
        }
        let host = self
            .recipients(ctx, to)
            .into_iter()
            .find_map(|t| on_battlefield(self, t));
        // What it can't enchant it isn't attached to, and it goes to the
        // graveyard (CR 701.3b, 704.5m).
        if let Some(h) = host
            && self.aura_could_enchant(id, h, self.objects[id].controller)
        {
            self.attach(id, h);
        }
    }

    /// The Licid effects `p` may pay to end now: each permanent with its
    /// cost.
    pub(crate) fn licids_payable(&self, p: PlayerId) -> Vec<(ObjId, crate::mana::ManaCost)> {
        let mut out: Vec<(ObjId, crate::mana::ManaCost)> = Vec::new();
        for l in &self.licids {
            if l.player == p
                && !out.iter().any(|(o, _)| *o == l.obj)
                && self.objects.get(l.obj).is_some_and(|o| {
                    o.zone == Zone::Battlefield
                        && self.pool.get(l.was).aura_face == Some(self.pool.unchanged_text(o.def))
                })
            {
                out.push((l.obj, l.pay.clone()));
            }
        }
        out
    }

    /// `p` paid to end a Licid's effect on `id`: with no other left, it is
    /// what it was, attached to nothing (a creature isn't, CR 704.5p).
    pub(crate) fn end_licid(&mut self, p: PlayerId, id: ObjId) {
        let Some(i) = self
            .licids
            .iter()
            .position(|l| l.obj == id && l.player == p)
        else {
            return;
        };
        let was = self.licids.remove(i).was;
        if self.licids.iter().any(|l| l.obj == id) {
            return;
        }
        self.become_def(id, was);
        if let Some(from) = self.objects[id].attached_to.take() {
            self.cbump();
            self.emit(Event::Unattached { obj: id, from });
        }
    }

    /// `Effect::Forage`.
    pub(in crate::engine::casting) fn forage_effect(&mut self, ctx: &mut EffectCtx) {
        let def = self
            .objects
            .get(ctx.source)
            .or_else(|| self.lki.get(&ctx.source).map(|l| &l.object))
            .map(|o| o.def);
        ctx.did = self.forage(ctx.controller, ctx.source, def, crate::card::PaidFor::Other);
    }

    /// `Effect::Behold`.
    pub(in crate::engine::casting) fn behold_effect(&mut self, ctx: &mut EffectCtx, b: &Behold) {
        if self.behold_candidates(ctx.controller, b, ctx.source).len() < b.n as usize {
            ctx.did = false;
        } else {
            self.pay_behold(ctx.controller, b, ctx.source);
        }
    }

    /// `Effect::ReduceSpeed`.
    pub(in crate::engine::casting) fn reduce_speed_effect(
        &mut self,
        ctx: &EffectCtx,
        who: Recipient,
    ) {
        for t in self.recipients(ctx, who) {
            let Target::Player(p) = t else {
                continue;
            };
            let s = self.desig.speed(p);
            let greatest = self
                .players_in_game()
                .filter(|q| *q != p)
                .all(|q| self.desig.speed(q) < s);
            if greatest && s > 1 {
                self.set_speed(p, s - 1);
            }
        }
    }

    /// `Effect::ClearEcho`.
    pub(in crate::engine::casting) fn clear_echo_effect(&mut self, ctx: &mut EffectCtx) {
        if let Some(id) = self.source_permanent(ctx)
            && let Some(o) = self.objects.get_mut(id)
        {
            o.marks &= !crate::state::OBJ_ECHO_OWED;
        }
        ctx.echo = true;
        // "You may pay {0} rather than pay the echo cost for
        // permanents you control." (CR 118.9): offered by `free_echo_effect`.
        ctx.echo_free =
            self.has_player_static(ctx.controller, crate::card::PlayerStaticKind::EchoFree);
    }

    /// `Effect::BecomeSaddled`.
    pub(in crate::engine::casting) fn become_saddled_effect(&mut self, ctx: &EffectCtx) {
        // The Mount whose ability this is; one blinked in response
        // is a new object (CR 400.7).
        if let Some(id) = Some(ctx.source).filter(|id| self.objects.contains_key(*id))
            && self.objects[id].zone == Zone::Battlefield
            && !self.saddled.contains(&id)
        {
            self.saddled.push(id);
            self.bump();
            self.emit(Event::BecameSaddled { obj: id });
        }
    }

    /// `Effect::BecomeSaddledTarget`.
    pub(in crate::engine::casting) fn become_saddled_target_effect(
        &mut self,
        ctx: &EffectCtx,
        what: Recipient,
    ) {
        for t in self.recipients(ctx, what) {
            if let Some(id) = on_battlefield(self, t)
                && !self.saddled.contains(&id)
            {
                self.saddled.push(id);
                self.bump();
                self.emit(Event::BecameSaddled { obj: id });
            }
        }
    }
}

/// What only this family calls.
impl GameState {
    /// CR 722.3a: a permanent with a prepare spell that isn't prepared
    /// becomes prepared; anything else is unchanged.
    fn become_prepared(&mut self, id: ObjId) {
        let Some(id) = self.current_object(id) else {
            return;
        };
        let o = &self.objects[id];
        if o.zone != Zone::Battlefield || o.prepared() || !self.has_prepare_spell(o.def) {
            return;
        }
        self.objects[id].marks |= crate::state::OBJ_PREPARED;
        self.prepared_ever += 1;
        self.note_prepared(id);
    }

    /// The permanents `what` names that are to connive or explore, each
    /// with its controller. The ability's own source, or the permanent that
    /// triggered it ("Whenever a creature you control enters, it
    /// explores."), does so even if it has left the battlefield, as it last
    /// existed there (CR 701.44c, 701.50b); an illegal target doesn't (CR
    /// 608.2b).
    fn acting_permanents(
        &mut self,
        ctx: &EffectCtx,
        what: Recipient,
    ) -> SmallVec<[(ObjId, PlayerId); 2]> {
        let found: SmallVec<[(ObjId, PlayerId); 2]> = self
            .recipients(ctx, what)
            .into_iter()
            .filter_map(|t| match t {
                Target::Object(id) => self.objects.get(id).map(|o| (id, o.controller)),
                Target::Player(_) => None,
            })
            .collect();
        let gone = match what {
            Recipient::Source => Some(ctx.source),
            Recipient::TriggeringObject => ctx.trigger_obj,
            _ => None,
        };
        // The card it became elsewhere isn't it (CR 400.7).
        if let Some(id) = gone
            && !found
                .iter()
                .any(|(o, _)| self.objects[*o].zone == Zone::Battlefield)
            && let Some(l) = self.lki.get(&id)
        {
            return smallvec::smallvec![(id, l.object.controller)];
        }
        found
    }

    /// `id`, which `p` controls or last controlled, explores. Whether the
    /// card revealed was a land card ("explores a land card").
    fn explore(&mut self, id: ObjId, p: PlayerId) -> bool {
        self.before_connive_or_explore(id, true);
        let Some(top) = self.player(p).library.last().copied() else {
            // CR 701.44b: nothing revealed is a nonland card.
            self.add_counters(id, CounterKind::PlusOnePlusOne, 1);
            return false;
        };
        let land = self.pool.get(self.objects[top].def).is_land();
        let top_def = self.objects[top].def;
        self.emit(Event::Revealed {
            obj: top,
            def: top_def,
        });
        if land {
            // The revealed land is known in its new hand too.
            let new = self.move_object(top, Zone::Hand, false);
            if let Some(o) = self.objects.get_mut(new)
                && o.zone == Zone::Hand
            {
                o.revealed = u8::MAX;
            }
            return true;
        }
        self.add_counters(id, CounterKind::PlusOnePlusOne, 1);
        // A nonland card left on top stays known there (CR 701.20).
        self.objects[top].revealed = u8::MAX;
        let def = self.objects[top].def;
        let k = self.choose_mid(
            p,
            DecisionKind::YouMay { def },
            vec![Choice::Accept, Choice::Decline],
        );
        if k == 0
            && self
                .objects
                .get(top)
                .is_some_and(|o| o.zone == Zone::Library)
        {
            self.move_object(top, Zone::Graveyard, false);
        }
        false
    }
}
