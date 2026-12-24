//! "You may", "unless", and paying as an effect resolves: asking the
//! player, taking the payment, and running what depends on it (CR 608.2c).

use super::on_battlefield;
use crate::card::{Cost, CounterKind, Effect, Layout, Num, ObjFilter, Recipient, UnlessCost};
use crate::decision::{Choice, DecisionKind};
use crate::engine::casting::EffectCtx;
use crate::event::Event;
use crate::ids::{ObjId, PlayerId};
use crate::mana::{ManaCost, ManaRequirement};
use crate::state::{GameState, Target, Zone};
use smallvec::SmallVec;

impl GameState {
    /// `Effect::YouMay`.
    #[allow(clippy::too_many_lines)]
    pub(in crate::engine::casting) fn you_may_effect(
        &mut self,
        ctx: &mut EffectCtx,
        inner: &[Effect],
    ) {
        // "Do this only once each turn.": done already, it isn't
        // offered (`TurnLimit::Do`).
        let once = self.doing_once.take();
        if let Some(key) = once
            && self.limited_this_turn.contains(&key)
        {
            ctx.did = false;
            return;
        }
        // "If it's a double-faced card, you may transform it." (Nick
        // Fury): only a double-faced permanent can transform (CR
        // 701.27c), so nothing else is offered.
        if let [Effect::Transform { what }] = inner
            && !self.recipients(ctx, *what).iter().any(|t| {
                on_battlefield(self, *t).is_some_and(|id| {
                    let d = self.pool.get(self.objects[id].def);
                    matches!(d.layout, Layout::Transform | Layout::ModalDfc) && !d.faces.is_empty()
                })
            })
        {
            ctx.did = false;
            return;
        }
        // Learn's "you may reveal a Lesson card you own from outside
        // the game" (CR 701.48a): with no such card it isn't asked,
        // and its "or discard a card" follows (`Otherwise`).
        if let [
            Effect::WishCard {
                filter: Some(f),
                exile: false,
                ..
            },
        ] = inner
        {
            let p = ctx.controller;
            let f = self.chosen_filter_chain(f, ctx);
            // CR 723.4: none of a controlled player's.
            if self.outside_hidden(p)
                || !self.player(p).sideboard.iter().any(|d| {
                    f.matches(
                        ObjId::default(),
                        p,
                        &self.printed(*d),
                        Some(ctx.source),
                        Some(p),
                    )
                })
            {
                ctx.did = false;
                return;
            }
        }
        // "You may tap two untapped creatures you control": with
        // fewer than two it can't be done, so it isn't offered and
        // "if you do" fails (CR 608.2c), where a required "tap two"
        // taps what it can (CR 101.3).
        if inner
            .iter()
            .any(|e| matches!(e, Effect::ChooseAct { .. }) && !self.can_do(ctx, e))
        {
            ctx.did = false;
            return;
        }
        // "You may remove a counter from this creature. When you
        // do, ...": with no counter to remove it can't be done
        // (Leatherhead, Swamp Stalker).
        // "You may sacrifice Sunfire Torch. When you do, ...": with
        // the Equipment gone, or another player's, it can't be done.
        // "You may sacrifice this enchantment. If you do, ...": the
        // same when it has already gone (Angelic Renewal's second
        // trigger).
        if inner.iter().any(|e| {
            let Effect::Sacrifice {
                what: what @ (Recipient::Granter | Recipient::Source),
            } = e
            else {
                return false;
            };
            !self.recipients(ctx, *what).iter().any(|t| {
                on_battlefield(self, *t)
                    .is_some_and(|id| self.objects[id].controller == ctx.controller)
            })
        }) {
            ctx.did = false;
            return;
        }
        let no_counter = inner.iter().any(|e| {
            let (to, kind, n) = match e {
                Effect::RemoveCounterChosen { to, kind, .. } => (*to, *kind, 1),
                // "you may remove all of them" (Sarulf, Realm
                // Eater): one counter is enough.
                Effect::RemoveCounters {
                    kind,
                    count: crate::card::Num::N(crate::card::REMOVE_ALL),
                    to,
                } => (*to, Some(*kind), 1),
                Effect::RemoveCounters { kind, count, to } => {
                    (*to, Some(*kind), self.eval_num(*count, ctx).max(1))
                }
                _ => return false,
            };
            !self.recipients(ctx, to).into_iter().any(|t| {
                // "you may remove a time counter from this card"
                // (Nihilith): a suspended card too.
                on_battlefield(self, t)
                    .or_else(|| self.suspended_target(t))
                    .is_some_and(|id| {
                        self.objects[id]
                            .counters
                            .iter()
                            .any(|(k, c)| kind.is_none_or(|w| w == *k) && *c >= n)
                    })
            })
        });
        if no_counter {
            ctx.did = false;
            return;
        }
        // "You may exile it and collect evidence 4" (Lamplight
        // Phoenix): with too little evidence the whole action can't
        // be done (CR 701.59b), so nothing is exiled; a card the
        // same action exiles can't be part of the evidence (its
        // ruling).
        if inner.len() > 1
            && let Some(n) = inner.iter().find_map(|e| match e {
                Effect::CollectEvidence(n) => Some(*n),
                _ => None,
            })
        {
            let mut except = ctx.source;
            let mut gone = false;
            for e in inner {
                if let Effect::Exile { what } = e {
                    match self.recipients(ctx, *what).into_iter().next() {
                        Some(Target::Object(id))
                            if self.objects.get(id).is_some_and(|o| {
                                matches!(o.zone, Zone::Graveyard | Zone::Battlefield)
                            }) =>
                        {
                            except = id;
                        }
                        _ => gone = true,
                    }
                }
            }
            if gone || !self.evidence_payable(ctx.controller, n, except) {
                ctx.did = false;
                return;
            }
        }
        let def = self
            .objects
            .get(ctx.source)
            .map(|o| o.def)
            .or_else(|| self.lki.get(&ctx.source).map(|l| l.object.def))
            .expect("a resolving spell or its last known information exists");
        let k = self.choose_mid(
            ctx.controller,
            DecisionKind::YouMay { def },
            vec![Choice::Accept, Choice::Decline],
        );
        ctx.did = k == 0;
        if k == 0 {
            if let Some(key) = once {
                self.limited_this_turn.push(key);
            }
            for e in inner {
                self.apply_effect(ctx, e);
            }
        }
    }

    /// `Effect::PlayerMay`.
    pub(in crate::engine::casting) fn player_may_effect(
        &mut self,
        ctx: &mut EffectCtx,
        who: Recipient,
        effects: &[Effect],
        have_you: bool,
    ) {
        // "That player may pay {4}. If the player does, ...": the
        // player decides (CR 608.2d) and acts as the one doing it; an
        // act they can't complete in full isn't offered (CR 101.3).
        // "Each player may discard their hand and draw seven
        // cards": each player in turn order decides and acts
        // (CR 101.4; an approximation of simultaneous actions).
        let players: SmallVec<[PlayerId; 4]> = self
            .recipients(ctx, who)
            .into_iter()
            .filter_map(|t| match t {
                Target::Player(p) => Some(p),
                Target::Object(_) => None,
            })
            .collect();
        if players.is_empty() {
            ctx.did = false;
            return;
        }
        let def = self
            .objects
            .get(ctx.source)
            .map(|o| o.def)
            .or_else(|| self.lki.get(&ctx.source).map(|l| l.object.def))
            .expect("a resolving spell or its last known information exists");
        let you = ctx.controller;
        let mut any = false;
        // "Each player who doesn't loses 3 life."
        let mut declined: SmallVec<[PlayerId; 4]> = SmallVec::new();
        for &p in &players {
            ctx.controller = if have_you { you } else { p };
            let possible = effects.iter().all(|e| match e {
                Effect::Pay { mana, life, .. } => {
                    (*life == 0 || self.payable_life(p) >= i32::try_from(*life).unwrap_or(i32::MAX))
                        && self.can_pay(p, &mana.requirements(0))
                }
                e => self.can_do(ctx, e),
            });
            let did = possible
                && self.choose_mid(
                    p,
                    DecisionKind::YouMay { def },
                    vec![Choice::Accept, Choice::Decline],
                ) == 0;
            if did {
                ctx.did = true;
                for e in effects {
                    self.apply_effect(ctx, e);
                }
            }
            any |= did;
            if !did {
                declined.push(p);
            }
        }
        ctx.did = any;
        ctx.controller = you;
        if let Some(l) = &mut self.this_way {
            l.asked.clear();
            l.asked.extend(players);
            l.declined.clear();
            l.declined.extend(declined);
        }
    }

    /// `Effect::PlayerDoes`.
    pub(in crate::engine::casting) fn player_does_effect(
        &mut self,
        ctx: &mut EffectCtx,
        who: Recipient,
        effects: &[Effect],
    ) {
        // "Its controller amasses Goblins X": each named player in turn
        // order (CR 101.4) does these as their own (CR 608.2d).
        let named: SmallVec<[PlayerId; 4]> = self
            .recipients(ctx, who)
            .into_iter()
            .filter_map(|t| match t {
                Target::Player(p) => Some(p),
                Target::Object(_) => None,
            })
            .collect();
        let mut players: SmallVec<[PlayerId; 4]> = SmallVec::new();
        let mut p = self.active_player;
        for _ in 0..self.num_players() {
            if named.contains(&p) && self.player(p).lost.is_none() {
                players.push(p);
            }
            p = self.next_player(p);
        }
        let you = ctx.controller;
        if players.len() > 1 && effects.len() > 1 {
            self.each_player_steps(ctx, &players, effects);
        } else {
            // One thing each: done at once (CR 101.4).
            let together = effects.len() == 1 && players.len() > 1 && !self.held_keep;
            self.held_keep |= together;
            for p in players {
                ctx.controller = p;
                for e in effects {
                    self.apply_effect(ctx, e);
                }
            }
            if together {
                self.held_keep = false;
            }
        }
        ctx.controller = you;
    }

    /// `Effect::AnyPlayerMay`.
    pub(in crate::engine::casting) fn any_player_may_effect(
        &mut self,
        ctx: &mut EffectCtx,
        opponents: bool,
        effects: &[Effect],
        have_you: bool,
    ) {
        // "Any player may pay 5 life. If a player does, ...": from the
        // active player in turn order (CR 101.4), until one does.
        let def = self.source_def(ctx);
        let you = ctx.controller;
        let mut p = self.active_player;
        let mut players: SmallVec<[PlayerId; 4]> = SmallVec::new();
        for _ in 0..self.num_players() {
            if self.player(p).lost.is_none() && !(opponents && p == you) {
                players.push(p);
            }
            p = self.next_player(p);
        }
        let mut any = false;
        for p in players {
            // "may have you ...": the effect's controller acts.
            let actor = if have_you { you } else { p };
            ctx.controller = actor;
            let possible = effects.iter().all(|e| match e {
                Effect::Pay { mana, life, .. } => {
                    (*life == 0
                        || self.payable_life(actor) >= i32::try_from(*life).unwrap_or(i32::MAX))
                        && self.can_pay(actor, &mana.requirements(0))
                }
                e => self.can_do(ctx, e),
            });
            // The effect's own controller is asked too, declining
            // listed first for them.
            let options = if p == you {
                vec![Choice::Decline, Choice::Accept]
            } else {
                vec![Choice::Accept, Choice::Decline]
            };
            if possible
                && options.get(self.choose_mid(p, DecisionKind::YouMay { def }, options.clone()))
                    == Some(&Choice::Accept)
            {
                ctx.did = true;
                for e in effects {
                    self.apply_effect(ctx, e);
                }
                // "If a player does, this creature deals damage to
                // that player ..." (Sin Prodder): the player who
                // did is "that player" for the rest of it.
                ctx.trigger_player = Some(p);
                any = true;
                break;
            }
        }
        ctx.controller = you;
        ctx.did = any;
    }

    /// `Effect::Waterbend`.
    pub(in crate::engine::casting) fn waterbend_effect(
        &mut self,
        ctx: &mut EffectCtx,
        mana: &ManaCost,
        effect: &Effect,
    ) {
        // CR 701.67a: pay it, tapping artifacts and creatures for
        // generic mana where mana runs short.
        if self.can_do(ctx, effect) {
            let p = ctx.controller;
            let req = mana.requirements(0);
            let mut sources = self.mana_sources(p);
            sources.extend(self.waterbend_sources(p, req.generic, None));
            self.pay_from(p, &req, &sources, None);
            self.note_bend(p, crate::card::KeywordAction::Waterbend);
        } else {
            ctx.did = false;
        }
    }

    /// `Effect::Pay` with `any_times`.
    pub(in crate::engine::casting) fn pay_any_times_effect(
        &mut self,
        ctx: &mut EffectCtx,
        mana: &ManaCost,
        max_times: u8,
    ) {
        // "You may pay {1}{G} any number of times.": the number
        // chosen, as many as can be paid; it is the resolution's X, and
        // nothing paid is not doing it.
        let p = ctx.controller;
        let times = |n: u32| {
            let mut req = crate::mana::ManaRequirement::default();
            for _ in 0..n {
                req.add(&mana.requirements(0));
            }
            req
        };
        let most = if max_times == crate::card::PAY_ANY_AMOUNT {
            99
        } else if max_times > 0 {
            u32::from(max_times)
        } else {
            30
        };
        let max = (1u32..=most)
            .take_while(|&n| self.can_pay(p, &times(n)))
            .last()
            .unwrap_or(0);
        let pick = self.choose_mid(
            p,
            DecisionKind::ChooseX { spell: ctx.source },
            (0..=max).map(Choice::X).collect(),
        );
        let n = u32::try_from(pick).unwrap_or(0).min(max);
        if n > 0 {
            self.pay(p, &times(n));
            // "put that many +1/+1 counters on this creature" in
            // the reflexive ability: its amount.
            ctx.x = n;
            ctx.trigger_amount = n;
        } else {
            ctx.did = false;
        }
    }

    /// `Effect::Pay` with a `life_count`.
    pub(in crate::engine::casting) fn pay_life_count_effect(
        &mut self,
        ctx: &mut EffectCtx,
        n: Num,
    ) {
        // "you may pay life equal to its power. If you do, put that
        // many +1/+1 counters on it." (CR 119.4: only with that much
        // life; paying 0 life is paying it, CR 119.4 too.)
        let p = ctx.controller;
        let life = self.eval_num(n, ctx);
        if self.payable_life(p) >= i32::try_from(life).unwrap_or(i32::MAX) {
            if life > 0 {
                self.pay_life(p, i32::try_from(life).unwrap_or(i32::MAX));
            }
            ctx.trigger_amount = life;
        } else {
            ctx.did = false;
        }
    }

    /// `Effect::Pay` otherwise.
    pub(in crate::engine::casting) fn pay_effect(
        &mut self,
        ctx: &mut EffectCtx,
        mana: &ManaCost,
        life: u32,
        max_times: u8,
    ) {
        let p = ctx.controller;
        // "You may pay {X}. When you do, ...": the player chooses
        // X as they pay (CR 107.1c, 107.3), any value they can
        // pay; later "X" in the resolution, and in the reflexive
        // ability, is that value.
        let x = if mana.has_x() {
            // "where X is less than or equal to the amount of life
            // you gained" (Well of Lost Dreams).
            let most = if max_times == crate::card::PAY_X_AT_MOST_THAT_MUCH {
                ctx.trigger_amount.min(99)
            } else if max_times == crate::card::PAY_X_AT_MOST_LIFE_GAINED {
                self.tallied(crate::card::TurnEvent::LifeGained, p).min(99)
            } else {
                99
            };
            let max = (0u32..=most)
                .take_while(|&n| self.can_pay(p, &mana.requirements(n)))
                .last()
                .unwrap_or(0);
            let pick = self.choose_mid(
                p,
                DecisionKind::ChooseX { spell: ctx.source },
                (0..=max).map(Choice::X).collect(),
            );
            let x = u32::try_from(pick).unwrap_or(0).min(max);
            ctx.x = x;
            self.recheck_x_targets(ctx, x);
            x
        } else {
            0
        };
        let req = mana.requirements(x);
        let life_ok = life == 0 || self.payable_life(p) >= i32::try_from(life).unwrap_or(i32::MAX);
        if life_ok && self.can_pay(p, &req) {
            self.pay(p, &req);
            if life > 0 {
                self.pay_life(p, i32::try_from(life).unwrap_or(i32::MAX));
            }
        } else {
            ctx.did = false;
        }
    }

    /// `Effect::UnlessYou`.
    pub(in crate::engine::casting) fn unless_you_effect(
        &mut self,
        ctx: &mut EffectCtx,
        act: &[Effect],
        effects: &[Effect],
    ) {
        // "Sacrifice it unless you sacrifice a land": the controller
        // decides whether to act (CR 608.2d); an act they can't
        // complete doesn't count (CR 101.3).
        if act.iter().all(|e| self.can_do(ctx, e)) {
            self.apply_effect(ctx, &Effect::YouMay(act.to_vec()));
        } else {
            ctx.did = false;
        }
        if !ctx.did {
            for e in effects {
                self.apply_effect(ctx, e);
            }
        }
    }

    /// `Effect::OpponentChoosesGraveyardRepeat`.
    pub(in crate::engine::casting) fn opponent_chooses_graveyard_repeat_effect(
        &mut self,
        ctx: &mut EffectCtx,
        who: Recipient,
        mana: &ManaCost,
    ) {
        // An echo cost paid with {0} (`EffectCtx::echo_free`).
        let p = ctx.controller;
        let def = self.source_def(ctx);
        let req = mana.requirements(ctx.x);
        let Some(chooser) = self.recipients(ctx, who).into_iter().find_map(|t| match t {
            Target::Player(q) => Some(q),
            Target::Object(_) => None,
        }) else {
            return;
        };
        let mut chosen: SmallVec<[ObjId; 4]> = SmallVec::new();
        loop {
            let options: Vec<Choice> = self
                .player(p)
                .graveyard
                .iter()
                .copied()
                .filter(|id| !chosen.contains(id))
                .map(|id| Choice::Target(Target::Object(id)))
                .collect();
            // With every card chosen the process still repeats,
            // choosing nothing (its ruling).
            if !options.is_empty() {
                let k = self.choose_mid(chooser, DecisionKind::ChooseCard, options.clone());
                let Choice::Target(Target::Object(id)) = options[k] else {
                    break;
                };
                chosen.push(id);
            }
            // The player may pay with nothing left to choose (it
            // matters to what watches mana being spent); then not
            // paying is the first option.
            let more = self.player(p).graveyard.iter().any(|g| !chosen.contains(g));
            let options = if more {
                vec![Choice::Accept, Choice::Decline]
            } else {
                vec![Choice::Decline, Choice::Accept]
            };
            let paid = self.can_pay(p, &req)
                && options[self.choose_mid(p, DecisionKind::YouMay { def }, options.clone())]
                    == Choice::Accept;
            if !paid {
                break;
            }
            self.pay(p, &req);
        }
        if let Some(&last) = chosen.last()
            && self
                .objects
                .get(last)
                .is_some_and(|o| o.zone == Zone::Graveyard)
        {
            self.move_object(last, Zone::Hand, false);
        }
    }

    /// `Effect::BounceEachUnlessPays`.
    pub(in crate::engine::casting) fn bounce_each_unless_pays_effect(
        &mut self,
        ctx: &mut EffectCtx,
        what: Recipient,
        mana: &ManaCost,
    ) {
        let def = self.source_def(ctx);
        let req = mana.requirements(ctx.x);
        let ids: SmallVec<[ObjId; 4]> = self
            .recipients(ctx, what)
            .into_iter()
            .filter_map(|t| on_battlefield(self, t))
            .collect();
        let mut back: SmallVec<[ObjId; 4]> = SmallVec::new();
        for id in ids {
            let Some(owner) = self.objects.get(id).map(|o| o.owner) else {
                continue;
            };
            let paid = self.can_pay(owner, &req)
                && self.choose_mid(
                    owner,
                    DecisionKind::PayOrCounter { def },
                    vec![Choice::Accept, Choice::Decline],
                ) == 0;
            if paid {
                self.pay(owner, &req);
            } else {
                back.push(id);
            }
        }
        let together = self.begin_together(back.len());
        for id in back {
            if self
                .objects
                .get(id)
                .is_some_and(|o| o.zone == Zone::Battlefield)
            {
                self.move_object(id, Zone::Hand, false);
            }
        }
        self.end_together(together);
    }

    /// `Effect::UnlessPays`, unless `ctx.echo_free` took it.
    #[allow(clippy::too_many_lines)]
    pub(in crate::engine::casting) fn unless_pays_effect(
        &mut self,
        ctx: &mut EffectCtx,
        effect: &Effect,
    ) {
        let Effect::UnlessPays {
            payer,
            mana,
            life,
            discard,
            waterbend,
            discard_random,
            both,
            effects,
        } = effect
        else {
            unreachable!("not `Effect::UnlessPays`")
        };
        let def = self
            .objects
            .get(ctx.source)
            .map(|o| o.def)
            .or_else(|| self.lki.get(&ctx.source).map(|l| l.object.def))
            .expect("a resolving spell or its last known information exists");
        // "unless any player pays {2}": each player in turn, from
        // the active player (CR 101.4), may pay, until one does.
        let payers: SmallVec<[PlayerId; 2]> = if *payer == Recipient::EachPlayer {
            let mut p = self.active_player;
            let mut out = SmallVec::new();
            for _ in 0..self.num_players() {
                if self.player(p).lost.is_none() {
                    out.push(p);
                }
                p = self.next_player(p);
            }
            out
        } else {
            self.recipients(ctx, *payer)
                .into_iter()
                .find_map(|t| match t {
                    Target::Player(p) => Some(p),
                    Target::Object(_) => None,
                })
                .into_iter()
                .collect()
        };
        // "unless any player pays {X}": X of the spell (CR 107.3).
        let req = mana.requirements(ctx.x);
        let life_n = i32::try_from(*life).unwrap_or(i32::MAX);
        // "pays {1} or 1 life": either, the payer's choice.
        let either = !*both && *life > 0 && *mana != crate::mana::ManaCost::default();
        let mut paid = false;
        for p in payers {
            // "Ward—Waterbend {4}": artifacts and creatures tapped
            // for the generic mana (CR 701.67a).
            let bend = waterbend.then(|| {
                let mut sources = self.mana_sources(p);
                sources.extend(self.waterbend_sources(p, req.generic, None));
                sources
            });
            if let Some(sources) = &bend {
                let ps = self.player(p);
                let ok = self.payable(p, sources, &ps.mana_pool, &req, ps.life, None);
                let mut options = Vec::new();
                if ok {
                    options.push(Choice::Accept);
                }
                if options.is_empty() {
                    continue;
                }
                options.push(Choice::Decline);
                let i = self.choose_mid(p, DecisionKind::PayOrCounter { def }, options.clone());
                if options.get(i) != Some(&Choice::Accept) {
                    continue;
                }
                self.pay_from(p, &req, sources, None);
                paid = true;
                break;
            }
            let mana_ok = (either || *life == 0) && self.can_pay(p, &req);
            let life_ok = *life > 0 && self.payable_life(p) >= life_n;
            let mut options = Vec::new();
            if either {
                if mana_ok {
                    options.push(Choice::Mode(0));
                }
                if life_ok {
                    options.push(Choice::Mode(1));
                }
            } else if (*life == 0 || life_ok)
                && self.can_pay(p, &req)
                && self.player(p).hand.len() >= *discard as usize
            {
                options.push(Choice::Accept);
            }
            if options.is_empty() {
                continue;
            }
            // The effect's own controller is asked too ("any
            // player"), but declining is listed first for them.
            if *payer == Recipient::EachPlayer && p == ctx.controller {
                options.insert(0, Choice::Decline);
            } else {
                options.push(Choice::Decline);
            }
            let labels = options
                .iter()
                .map(|c| match c {
                    Choice::Mode(0) => "pay the mana".to_string(),
                    Choice::Mode(_) => format!("pay {life_n} life"),
                    _ => String::new(),
                })
                .collect();
            let i = self.choose_mid_labeled(
                p,
                DecisionKind::PayOrCounter { def },
                options.clone(),
                labels,
            );
            match options.get(i) {
                Some(Choice::Mode(0)) => self.pay(p, &req),
                Some(Choice::Mode(_)) => self.pay_life(p, life_n),
                Some(Choice::Accept) => {
                    self.pay(p, &req);
                    if *life > 0 {
                        self.pay_life(p, life_n);
                    }
                    // CR 701.9: the payer chooses what to discard,
                    // or it is chosen at random (CR 701.9b).
                    if *discard > 0 && *discard_random {
                        for _ in 0..*discard {
                            let n = self.player(p).hand.len();
                            if n == 0 {
                                break;
                            }
                            let i = rand::Rng::random_range(&mut self.rng, 0..n);
                            let card = self.player(p).hand[i];
                            self.discard_card(p, card);
                        }
                    } else if *discard > 0 {
                        self.discard_n(p, *discard);
                    }
                }
                _ => continue,
            }
            paid = true;
            break;
        }
        if !paid {
            for e in effects {
                self.apply_effect(ctx, e);
            }
        }
    }

    /// `Effect::UnlessPaysCost`.
    pub(in crate::engine::casting) fn unless_pays_cost_effect(
        &mut self,
        ctx: &mut EffectCtx,
        payer: Recipient,
        alts: &[UnlessCost],
        effects: &[Effect],
    ) {
        let payer = self
            .recipients(ctx, payer)
            .into_iter()
            .find_map(|t| match t {
                Target::Player(p) => Some(p),
                Target::Object(_) => None,
            });
        let paid = payer.is_some_and(|p| self.pay_unless_cost(ctx, p, alts));
        if !paid {
            for e in effects {
                self.apply_effect(ctx, e);
            }
        }
    }

    /// `Effect::UnlessSacrifices`.
    pub(in crate::engine::casting) fn unless_sacrifices_effect(
        &mut self,
        ctx: &mut EffectCtx,
        effect: &Effect,
    ) {
        let Effect::UnlessSacrifices {
            payer,
            filter,
            or_discard,
            or_life,
            discard_n,
            effects,
            except_target,
        } = effect
        else {
            unreachable!("not `Effect::UnlessSacrifices`")
        };
        let discards = usize::from((*discard_n).max(1));
        let excepted = except_target
            .and_then(|n| ctx.targets.get(usize::from(n)))
            .and_then(|t| match t {
                Target::Object(id) => Some(*id),
                Target::Player(_) => None,
            });
        let def = self
            .objects
            .get(ctx.source)
            .map(|o| o.def)
            .or_else(|| self.lki.get(&ctx.source).map(|l| l.object.def))
            .unwrap_or_default();
        let payers: SmallVec<[PlayerId; 2]> = self
            .recipients(ctx, *payer)
            .into_iter()
            .filter_map(|t| match t {
                Target::Player(p) => Some(p),
                Target::Object(_) => None,
            })
            .collect();
        for p in payers {
            // CR 608.2d: the player chooses as it resolves: `Mode(0)`
            // sacrifices, `Mode(1)` discards, `Mode(2)` takes the
            // penalty.
            let sacrificable: Vec<Choice> = self
                .permanents_of(p)
                .filter(|id| Some(*id) != excepted)
                .filter(|id| {
                    self.characteristics(*id)
                        .is_some_and(|c| filter.matches(*id, p, &c, Some(ctx.source), Some(p)))
                        && self.status_ok(filter, *id)
                })
                .map(Choice::Sacrifice)
                .collect();
            // "Spells and abilities your opponents control can't
            // cause you to sacrifice permanents" (Sigarda, Host of
            // Herons; "discard cards or ...", Tamiyo, Collector of
            // Tales): per their rulings, the option can't be taken.
            let (no_sac, no_discard) = if self.player_static_sources > 0 && ctx.controller != p {
                use crate::card::PlayerStaticKind as K;
                let both = self.has_player_static(p, K::NoOpponentDiscardOrSacrifice);
                (
                    both || self.has_player_static(p, K::NoOpponentSacrifice),
                    both,
                )
            } else {
                (false, false)
            };
            let mut options = Vec::new();
            if !sacrificable.is_empty() && !no_sac {
                options.push(Choice::Mode(0));
            }
            if *or_discard && !no_discard && self.player(p).hand.len() >= discards {
                options.push(Choice::Mode(1));
            }
            // "or pays 3 life" (CR 119.4: with that much).
            if *or_life > 0 && self.payable_life(p) >= i32::try_from(*or_life).unwrap_or(i32::MAX) {
                options.push(Choice::Mode(3));
            }
            options.push(Choice::Mode(2));
            let k = if options.len() == 1 {
                0
            } else {
                self.choose_mid(p, DecisionKind::ChooseOption { def }, options.clone())
            };
            match options[k] {
                Choice::Mode(0) => {
                    let k = self.choose_mid(p, DecisionKind::Edict, sacrificable.clone());
                    if let Choice::Sacrifice(id) = sacrificable[k] {
                        self.sacrifice(id);
                    }
                }
                Choice::Mode(1) => self.discard_n(p, u32::from((*discard_n).max(1))),
                Choice::Mode(3) => {
                    self.pay_life(p, i32::try_from(*or_life).unwrap_or(i32::MAX));
                }
                _ => {
                    for e in effects {
                        self.apply_effect(ctx, e);
                    }
                }
            }
        }
    }

    /// `Effect::MayOr`.
    pub(in crate::engine::casting) fn may_or_effect(
        &mut self,
        ctx: &mut EffectCtx,
        who: Recipient,
        sacrifice: Option<&ObjFilter>,
        discard: bool,
    ) {
        let def = self
            .objects
            .get(ctx.source)
            .map(|o| o.def)
            .or_else(|| self.lki.get(&ctx.source).map(|l| l.object.def))
            .unwrap_or_default();
        let players: SmallVec<[PlayerId; 2]> = self
            .recipients(ctx, who)
            .into_iter()
            .filter_map(|t| match t {
                Target::Player(p) => Some(p),
                Target::Object(_) => None,
            })
            .collect();
        self.begin_asking();
        for p in players {
            // CR 608.2d: each player chooses as it resolves, in
            // turn order: `Mode(0)` sacrifices, `Mode(1)` discards,
            // `Mode(2)` does neither.
            let sacrificable: Vec<Choice> = sacrifice.map_or_else(Vec::new, |f| {
                self.permanents_of(p)
                    .filter(|id| {
                        self.characteristics(*id)
                            .is_some_and(|c| f.matches(*id, p, &c, Some(ctx.source), Some(p)))
                            && self.status_ok(f, *id)
                    })
                    .map(Choice::Sacrifice)
                    .collect()
            });
            let mut options = Vec::new();
            if !sacrificable.is_empty() {
                options.push(Choice::Mode(0));
            }
            if discard && !self.player(p).hand.is_empty() {
                options.push(Choice::Mode(1));
            }
            options.push(Choice::Mode(2));
            let k = if options.len() == 1 {
                0
            } else {
                self.choose_mid(p, DecisionKind::ChooseOption { def }, options.clone())
            };
            let declined = match options[k] {
                Choice::Mode(0) => {
                    let k = self.choose_mid(p, DecisionKind::Edict, sacrificable.clone());
                    if let Choice::Sacrifice(id) = sacrificable[k] {
                        self.sacrifice(id);
                    }
                    false
                }
                Choice::Mode(1) => {
                    self.discard_n(p, 1);
                    false
                }
                _ => true,
            };
            self.note_asked(p, declined);
        }
    }

    /// `Effect::CumulativeUpkeep`.
    pub(in crate::engine::casting) fn cumulative_upkeep_effect(
        &mut self,
        ctx: &mut EffectCtx,
        cost: &ManaCost,
    ) {
        let Some(id) = self
            .current_object(ctx.source)
            .filter(|s| self.objects[*s].zone == Zone::Battlefield)
        else {
            return;
        };
        self.add_counters(id, CounterKind::Age, 1);
        let n = self.objects[id].counters(CounterKind::Age);
        let mut req = ManaRequirement::default();
        for _ in 0..n {
            req.add(&cost.requirements(0));
        }
        let p = ctx.controller;
        let paid = self.can_pay(p, &req)
            && self.choose_mid(
                p,
                DecisionKind::YouMay {
                    def: self.objects[id].def,
                },
                vec![Choice::Accept, Choice::Decline],
            ) == 0;
        if paid {
            self.pay(p, &req);
            self.emit(Event::Acted {
                player: p,
                obj: Some(id),
                action: crate::card::KeywordAction::PaysCumulativeUpkeep,
                n: 1,
            });
        } else {
            self.sacrifice(id);
        }
    }

    /// `Effect::CumulativeUpkeepCost`.
    pub(in crate::engine::casting) fn cumulative_upkeep_cost_effect(
        &mut self,
        ctx: &mut EffectCtx,
        cost: &Cost,
    ) {
        let Some(id) = self
            .current_object(ctx.source)
            .filter(|s| self.objects[*s].zone == Zone::Battlefield)
        else {
            return;
        };
        self.add_counters(id, CounterKind::Age, 1);
        let n = self.objects[id].counters(CounterKind::Age);
        // CR 702.24a: the cost once for each age counter.
        let mut c = (*cost).clone();
        c.life *= n;
        c.discard *= n;
        c.energy *= n;
        if c.sacrifice.is_some() {
            c.count = u32::try_from(c.chosen_count()).unwrap_or(1) * n;
        }
        let alts = [crate::card::UnlessCost {
            cost: c,
            life_count: None,
            energy_count: None,
            poison: 0,
            text: String::new(),
        }];
        if !self.pay_unless_cost(ctx, ctx.controller, &alts) {
            self.sacrifice(id);
        }
    }

    /// `Effect::CumulativeUpkeepDo`.
    pub(in crate::engine::casting) fn cumulative_upkeep_do_effect(
        &mut self,
        ctx: &mut EffectCtx,
        effects: &[Effect],
    ) {
        // CR 702.24a: "Cumulative upkeep—An opponent gains 1 life.":
        // the effects once for each age counter, if its controller
        // pays; else it is sacrificed.
        let Some(id) = self
            .current_object(ctx.source)
            .filter(|s| self.objects[*s].zone == Zone::Battlefield)
        else {
            return;
        };
        self.add_counters(id, CounterKind::Age, 1);
        let n = self.objects[id].counters(CounterKind::Age);
        // CR 118.3: "Put a +1/+1 counter on a creature an opponent
        // controls" can't be paid with none there.
        // "Gain control of a land you don't control" (Herald of
        // Leshrac): a different land for each age counter, each
        // one gained being one you then control (the ruling), so
        // as many lands as age counters.
        let distinct = effects
            .iter()
            .any(|e| matches!(e, Effect::GainControl { .. }));
        let payable = effects.iter().all(|e| match e {
            Effect::ChooseAct { act, filter, .. } if distinct => {
                self.act_candidates(ctx, *act, filter).len() >= n as usize
            }
            _ => self.can_do(ctx, e),
        });
        let paid = payable
            && self.choose_mid(
                ctx.controller,
                DecisionKind::YouMay {
                    def: self.objects[id].def,
                },
                vec![Choice::Accept, Choice::Decline],
            ) == 0;
        if paid {
            for _ in 0..n {
                for e in effects {
                    self.apply_effect(ctx, e);
                }
            }
        } else {
            self.sacrifice(id);
        }
    }
}
