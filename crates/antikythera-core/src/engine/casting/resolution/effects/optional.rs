//! "You may", "unless", and paying as an effect resolves: asking the
//! player, taking the payment, and running what depends on it (CR 608.2c).

use super::on_battlefield;
use crate::card::{
    AbilityDef, CardDest, ChooseAct, Cost, CounterKind, Effect, Layout, Num, ObjFilter, Recipient,
    TargetSpec, UnlessCost,
};
use crate::decision::{Choice, DecisionKind};
use crate::engine::casting::payment::Held;
use crate::engine::casting::{EffectCtx, Idle};
use crate::event::Event;
use crate::ids::{ObjId, PlayerId};
use crate::mana::{ManaCost, ManaRequirement};
use crate::state::{GameState, Target, Zone};
use smallvec::SmallVec;

/// What each player of a group has chosen to do, until every one of them
/// has chosen (CR 101.4).
#[derive(Default)]
struct PlayerActs {
    sacrifices: SmallVec<[ObjId; 2]>,
    discards: SmallVec<[(PlayerId, ObjId); 2]>,
}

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
            && self.done_once(key, ctx.controller)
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
                        &self.printed_elsewhere(*d),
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
        // CR 121.3, 121.3a: the choice to have cards drawn can't be taken
        // when who would draw them can't draw (Narset, Parter of Veils).
        if inner.iter().any(|e| {
            let Effect::DrawCards { who, count } = e else {
                return false;
            };
            let who = self.recipients(ctx, *who);
            let n = self.eval_num(*count, ctx);
            !who.is_empty()
                && who
                    .iter()
                    .all(|t| matches!(t, Target::Player(p) if self.cant_draw_all(*p, n)))
        }) {
            ctx.did = false;
            return;
        }
        // "you may have that player lose 2 life" (Bloodchief Ascension): of
        // a player whose life total can't change (CR 119.8, 608.2d).
        if inner.iter().any(|e| {
            let Effect::LoseLife { who, .. } = e else {
                return false;
            };
            let who = self.recipients(ctx, *who);
            !who.is_empty()
                && who
                    .iter()
                    .all(|t| matches!(t, Target::Player(p) if self.life_cant_change(*p)))
        }) {
            ctx.did = false;
            return;
        }
        // "You may mill three cards" with two in the library (CR 701.17b),
        // "you may pay {1} and discard a card" without the {1} or with no
        // card: an option that can't be carried out in full isn't offered
        // (CR 608.2d, 118.3).
        if !self.payment_and_mill_possible(ctx, inner) {
            ctx.did = false;
            return;
        }
        let Some(kept) = self.kept_from_payment(ctx, inner) else {
            ctx.did = false;
            return;
        };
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
        // "You may remove three quest counters from among permanents
        // you control. When you do, ..." (Overseer of Vault 76): with
        // fewer than three among them it can't be done; "any number"
        // and "up to" with none there aren't offered.
        if inner.iter().any(|e| {
            let Effect::RemoveCountersAmong {
                kind,
                count,
                up_to,
                filter,
            } = e
            else {
                return false;
            };
            let need = if *up_to || *count == Num::N(crate::card::REMOVE_ALL) {
                1
            } else {
                self.eval_num(*count, ctx)
            };
            let there: u32 = self
                .counter_holders(ctx, *kind, filter)
                .iter()
                .map(|(_, n)| *n)
                .sum();
            there < need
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
        ctx.idle = Idle::No;
        if k != 0
            && inner
                .iter()
                .any(|e| matches!(e, Effect::PutFromHand { .. }))
        {
            // "That creature" is the one put: none (`put_from_hand_effect`).
            ctx.created = None;
        }
        if k == 0 {
            // Recorded before the action, which may itself be what the
            // ability watches for (Ondu Spiritdancer's token).
            if let Some((source, ability)) = once {
                self.done_this_turn.push((source, ability, ctx.controller));
            }
            // "You may exile up to two target cards ... If you do" (Rysorian
            // Badger): one instruction for each target, and one card exiled
            // is enough (CR 608.2c).
            let each_target = inner.len() > 1
                && inner.iter().all(|e| {
                    matches!(
                        e,
                        Effect::Exile {
                            what: Recipient::Target(_)
                        }
                    )
                });
            let mut acted = false;
            for e in inner {
                match e {
                    Effect::Pay {
                        mana,
                        life,
                        life_count: None,
                        ..
                    } if !kept.is_empty() => {
                        self.pay_keeping(ctx.controller, &mana.requirements(0), &kept);
                        if *life > 0 {
                            let life = i32::try_from(*life).unwrap_or(i32::MAX);
                            self.pay_life(ctx.controller, life);
                        }
                    }
                    _ => self.apply_effect(ctx, e),
                }
                acted |= ctx.did;
                if each_target {
                    ctx.did = true;
                }
            }
            if each_target && !acted {
                ctx.nothing_done();
            }
            // An action that couldn't be taken (a discard with no cards in
            // hand) hasn't been (CR 603.2h).
            if let Some((source, ability)) = once
                && !acted
            {
                let done = (source, ability, ctx.controller);
                if let Some(i) = self.done_this_turn.iter().rposition(|d| *d == done) {
                    self.done_this_turn.remove(i);
                }
            }
            // "You may put it onto the battlefield. If you don't, put it
            // into your hand.": a card that can't enter wasn't put, as if
            // the player had declined (CR 118.12, 608.2d).
            if !ctx.did
                && matches!(
                    inner,
                    [Effect::ReturnToBattlefield { .. }
                        | Effect::PutCard {
                            to: CardDest::Battlefield { .. },
                            ..
                        }]
                )
            {
                ctx.idle = Idle::No;
            }
        }
    }

    /// Whether the controller can mill and pay what `inner` asks, and, with
    /// a payment, do the rest of what it joins ("pay {1} and sacrifice an
    /// artifact").
    fn payment_and_mill_possible(&mut self, ctx: &EffectCtx, inner: &[Effect]) -> bool {
        // A payment alone is one act, which does nothing when it can't be
        // made (`pay_effect`): it is still asked about.
        let pays = inner.len() > 1 && inner.iter().any(|e| matches!(e, Effect::Pay { .. }));
        inner.iter().all(|e| match e {
            // "pay 2 life and exile it" (Kinzu of the Bleak Coven): it is
            // still there to exile.
            Effect::Exile {
                what: what @ (Recipient::TriggeringObject | Recipient::Source),
            } if pays => {
                let there = self.recipients(ctx, *what);
                there.iter().any(|t| {
                    matches!(t, Target::Object(id) if self.objects.get(*id).is_some_and(|o| {
                        matches!(o.zone, Zone::Graveyard | Zone::Battlefield)
                    }))
                })
            }
            Effect::Mill { .. } => self.can_do(ctx, e),
            _ => !pays || self.can_do(ctx, e),
        })
    }

    /// "You may pay {1} and sacrifice an artifact": the permanents that
    /// must be there to sacrifice, so can't make the mana by leaving the
    /// battlefield themselves (a Treasure pays one or the other). `None` if
    /// the mana can't be paid without them.
    fn kept_from_payment(&self, ctx: &EffectCtx, inner: &[Effect]) -> Option<SmallVec<[ObjId; 4]>> {
        let mana = inner.iter().find_map(|e| match e {
            Effect::Pay {
                mana,
                life_count: None,
                ..
            } if !mana.has_x() => Some(mana),
            _ => None,
        });
        let act = inner.iter().find_map(|e| match e {
            Effect::ChooseAct {
                act: act @ (ChooseAct::Sacrifice | ChooseAct::Bounce),
                filter,
                count,
                up_to: false,
            } if *count != Num::N(u32::MAX) => Some((*act, filter, *count)),
            _ => None,
        });
        let (Some(mana), Some((act, filter, count))) = (mana, act) else {
            return Some(SmallVec::new());
        };
        let cands = self.act_candidates(ctx, act, filter);
        let n = self.eval_num(count, ctx) as usize;
        let (p, req) = (ctx.controller, mana.requirements(0));
        self.cost_reserve(&cands, n, None, |keep| self.can_pay_keeping(p, &req, keep))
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
        // cards": each player in turn order decides, then those who do
        // act at once, a step at a time (CR 101.4).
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
        let together = !have_you && players.len() > 1;
        let mut doing: SmallVec<[PlayerId; 4]> = SmallVec::new();
        // "Each player who doesn't loses 3 life."
        let mut declined: SmallVec<[PlayerId; 4]> = SmallVec::new();
        let mut done = false;
        for &p in &players {
            ctx.controller = if have_you { you } else { p };
            let possible = effects.iter().all(|e| match e {
                Effect::Pay { mana, life, .. } => {
                    self.can_pay_beside(p, &mana.requirements(0), *life)
                }
                e => self.can_do(ctx, e),
            });
            let did = possible
                && self.choose_mid(
                    p,
                    DecisionKind::YouMay { def },
                    vec![Choice::Accept, Choice::Decline],
                ) == 0;
            if !did {
                declined.push(p);
                continue;
            }
            doing.push(p);
            if !together {
                ctx.did = true;
                for e in effects {
                    self.apply_effect(ctx, e);
                }
                // "If they do" is false of what couldn't be done (a counter
                // under Solemnity; CR 608.2c).
                done |= ctx.did;
            }
        }
        if together && !doing.is_empty() {
            ctx.did = true;
            self.each_player_steps(ctx, &doing, effects);
            done = true;
        }
        ctx.did = done;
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
        // "Any player may pay 5 life. If a player does, ...": each player
        // from the active player in turn order (CR 101.4). Once one does,
        // the others still get the option (Argothian Wurm's ruling), and
        // what follows happens once.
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
                Effect::Pay {
                    mana,
                    life,
                    life_count: None,
                    ..
                } => self.can_pay_beside(actor, &mana.requirements(0), *life),
                e => self.can_do(ctx, e),
            });
            // The effect's own controller is asked too, declining
            // listed first for them, and for everyone once a player has
            // done it.
            let options = if p == you || any {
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
                // "Any opponent may have you put that card into your
                // graveyard." is done once (Sin Prodder's ruling).
                if have_you {
                    break;
                }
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
            let mut sources = self.sources_for(p, &req);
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
        if self.can_pay_beside(p, &req, life) {
            self.pay_beside(p, &req, life);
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
        ctx: &EffectCtx,
        who: Recipient,
        mana: &ManaCost,
    ) {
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
        ctx: &EffectCtx,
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

    /// The source's echo cost was paid (Shah of Naar Isle).
    pub(in crate::engine::casting) fn echo_paid(&mut self, ctx: &mut EffectCtx) {
        ctx.echo = false;
        self.emit(Event::Acted {
            player: ctx.controller,
            obj: Some(ctx.source),
            action: crate::card::KeywordAction::PaysEcho,
            n: 0,
        });
    }

    /// `effect`, the "unless you pay its echo cost" of an echo trigger whose
    /// controller may pay {0} instead (`EffectCtx::echo_free`): "you may pay
    /// {0}, pay its echo cost, or choose not to pay (and then sacrifice that
    /// permanent)" (Thick-Skinned Goblin's ruling).
    #[cold]
    pub(in crate::engine::casting) fn free_echo_effect(
        &mut self,
        ctx: &mut EffectCtx,
        effect: &Effect,
    ) {
        ctx.echo_free = false;
        let def = self.source_def(ctx);
        let free = self.choose_mid_labeled(
            ctx.controller,
            DecisionKind::YouMay { def },
            vec![Choice::Accept, Choice::Decline],
            vec![
                "pay {0} rather than the echo cost".to_string(),
                "don't pay {0}".to_string(),
            ],
        ) == 0;
        if free {
            self.echo_paid(ctx);
        } else {
            self.apply_effect(ctx, effect);
        }
    }

    /// `Effect::UnlessPays`, unless `free_echo_effect` settled it.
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
            each,
            counted,
            effects,
        } = effect
        else {
            unreachable!("not `Effect::UnlessPays`")
        };
        if *each {
            let mut req = mana.requirements(ctx.x);
            req.has_x &= !*counted;
            self.each_unless_pays(ctx, *payer, &req, *life, *discard, effects);
            return;
        }
        let def = self
            .objects
            .get(ctx.source)
            .map(|o| o.def)
            .or_else(|| self.lki.get(&ctx.source).map(|l| l.object.def))
            .expect("a resolving spell or its last known information exists");
        // "unless any player pays {2}", "unless any opponent pays 3 life":
        // each of them in turn, from the active player (CR 101.4), may
        // pay, until one does.
        let any = matches!(payer, Recipient::EachPlayer | Recipient::EachOpponent);
        let payers: SmallVec<[PlayerId; 2]> = if any {
            self.players_among(ctx, *payer)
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
        let mut req = mana.requirements(ctx.x);
        req.has_x &= !*counted;
        let life_n = i32::try_from(*life).unwrap_or(i32::MAX);
        // "pays {1} or 1 life": either, the payer's choice.
        let either = !*both && *life > 0 && *mana != crate::mana::ManaCost::default();
        let mut paid = false;
        for p in payers {
            // "Ward—Waterbend {4}": artifacts and creatures tapped
            // for the generic mana (CR 701.67a).
            let bend = waterbend.then(|| {
                let mut sources = self.sources_for(p, &req);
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
                // CR 701.67c: whoever pays a waterbend cost waterbends.
                self.note_bend(p, crate::card::KeywordAction::Waterbend);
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
            } else if self.can_pay_beside(p, &req, *life) && self.can_discard(p, *discard as usize)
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
                    self.pay_beside(p, &req, *life);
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
        if paid && ctx.echo {
            self.echo_paid(ctx);
        }
        if !paid {
            for e in effects {
                self.apply_effect(ctx, e);
            }
        }
    }

    /// The players among `who`, in the order they act.
    fn players_among(&mut self, ctx: &EffectCtx, who: Recipient) -> SmallVec<[PlayerId; 2]> {
        self.recipients(ctx, who)
            .into_iter()
            .filter_map(|t| match t {
                Target::Player(p) => Some(p),
                Target::Object(_) => None,
            })
            .collect()
    }

    /// `Effect::UnlessPays` said of each player on their own ("each player
    /// sacrifices a permanent of their choice unless they discard a
    /// card"): each in turn order decides for themselves, knowing what
    /// those before them decided; then the payments and what happens to
    /// those who didn't pay (`Recipient::Declined`) happen (CR 101.4).
    fn each_unless_pays(
        &mut self,
        ctx: &mut EffectCtx,
        payer: Recipient,
        req: &ManaRequirement,
        life: u32,
        discard: u32,
        effects: &[Effect],
    ) {
        let def = self.source_def(ctx);
        let players = self.players_among(ctx, payer);
        self.begin_asking();
        // "Each player sacrifices a permanent of their choice unless ...":
        // who won't pay says what they sacrifice before the next player
        // answers, and all of it happens at once (CR 101.4).
        let edict = match effects {
            [
                e @ Effect::SacrificeChosen {
                    who: Recipient::Declined,
                    filter,
                    ..
                },
            ] => Some((e, self.chosen_filter(filter, ctx).into_owned())),
            _ => None,
        };
        let mut picks = SmallVec::new();
        let mut discards: SmallVec<[(PlayerId, ObjId); 2]> = SmallVec::new();
        let mut declined = false;
        for p in players {
            let able = self.can_pay_beside(p, req, life) && self.can_discard(p, discard as usize);
            let paid = able
                && self.choose_mid(
                    p,
                    DecisionKind::PayOrCounter { def },
                    vec![Choice::Accept, Choice::Decline],
                ) == 0;
            if paid {
                self.pay_beside(p, req, life);
                discards.extend(self.discard_picks(p, discard).into_iter().map(|c| (p, c)));
            }
            if let Some((e, filter)) = edict.as_ref().filter(|_| !paid) {
                self.edict_picks(ctx, p, e, filter, &mut picks);
            }
            declined |= !paid;
            self.note_asked(p, !paid);
        }
        if edict.is_some() {
            self.carry_out(PlayerActs {
                discards: discards.into_iter().collect(),
                sacrifices: picks.into_iter().collect(),
            });
            return;
        }
        for (p, card) in discards {
            self.discard_card(p, card);
        }
        if declined {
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
        let each = matches!(payer, Recipient::EachPlayer | Recipient::EachOpponent);
        let payers = self.players_among(ctx, payer);
        if each {
            // Each for themselves; the effects are about those who didn't
            // (`Recipient::Declined`).
            self.begin_asking();
            let mut declined = false;
            for p in payers {
                let paid = self.pay_unless_cost(ctx, p, alts);
                declined |= !paid;
                self.note_asked(p, !paid);
            }
            if declined {
                for e in effects {
                    self.apply_effect(ctx, e);
                }
            }
            return;
        }
        let paid = payers
            .first()
            .is_some_and(|p| self.pay_unless_cost(ctx, *p, alts));
        if paid && ctx.echo {
            self.echo_paid(ctx);
        }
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
        let payers = self.players_among(ctx, *payer);
        self.begin_asking();
        let mut acts = PlayerActs::default();
        let mut declined = false;
        for p in payers {
            // CR 608.2d: the player chooses as it resolves: `Mode(0)`
            // sacrifices, `Mode(1)` discards, `Mode(2)` takes the
            // penalty.
            let sacrificable: Vec<Choice> = self
                .permanents_of(p)
                .filter(|id| Some(*id) != excepted && self.can_be_sacrificed(*id))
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
                        acts.sacrifices.push(id);
                    }
                }
                Choice::Mode(1) => {
                    let picks = self.discard_picks(p, u32::from((*discard_n).max(1)));
                    acts.discards.extend(picks.into_iter().map(|c| (p, c)));
                }
                Choice::Mode(3) => {
                    self.pay_life(p, i32::try_from(*or_life).unwrap_or(i32::MAX));
                }
                _ => {
                    declined = true;
                    self.note_asked(p, true);
                    continue;
                }
            }
            self.note_asked(p, false);
        }
        self.carry_out(acts);
        if declined {
            for e in effects {
                self.apply_effect(ctx, e);
            }
        }
    }

    /// `Effect::MayOr`.
    pub(in crate::engine::casting) fn may_or_effect(
        &mut self,
        ctx: &EffectCtx,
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
        let players = self.players_among(ctx, who);
        self.begin_asking();
        let mut acts = PlayerActs::default();
        for p in players {
            // CR 608.2d: each player chooses as it resolves, in
            // turn order: `Mode(0)` sacrifices, `Mode(1)` discards,
            // `Mode(2)` does neither.
            let sacrificable: Vec<Choice> = sacrifice.map_or_else(Vec::new, |f| {
                self.permanents_of(p)
                    .filter(|id| {
                        self.can_be_sacrificed(*id)
                            && self
                                .characteristics(*id)
                                .is_some_and(|c| f.matches(*id, p, &c, Some(ctx.source), Some(p)))
                            && self.status_ok(f, *id)
                    })
                    .map(Choice::Sacrifice)
                    .collect()
            });
            let mut options = Vec::new();
            // An opponent's effect can't offer it to Sigarda's controller.
            if !sacrificable.is_empty() && !self.sacrifice_barred(p) {
                options.push(Choice::Mode(0));
            }
            if discard && self.can_discard(p, 1) {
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
                        acts.sacrifices.push(id);
                    }
                    false
                }
                Choice::Mode(1) => {
                    acts.discards
                        .extend(self.discard_picks(p, 1).into_iter().map(|c| (p, c)));
                    false
                }
                _ => true,
            };
            self.note_asked(p, declined);
        }
        self.carry_out(acts);
    }

    /// What each player chose, all at once (CR 101.4).
    fn carry_out(&mut self, acts: PlayerActs) {
        for (p, card) in acts.discards {
            self.discard_card(p, card);
        }
        let together = self.begin_together(acts.sacrifices.len());
        for id in acts.sacrifices {
            self.sacrifice(id);
        }
        self.end_together(together);
    }

    /// `Effect::CumulativeUpkeep`.
    pub(in crate::engine::casting) fn cumulative_upkeep_effect(
        &mut self,
        ctx: &EffectCtx,
        cost: &ManaCost,
    ) {
        let Some(id) = self.source_permanent(ctx) else {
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
            // "for each {B} or {R} spent this way" (Balduvian Fallen).
            let outer = self.spending.replace(crate::state::SpentMana::default());
            self.pay(p, &req);
            let spent = std::mem::replace(&mut self.spending, outer).unwrap_or_default();
            self.emit(Event::Acted {
                player: p,
                obj: Some(id),
                action: crate::card::KeywordAction::PaysCumulativeUpkeep,
                n: u32::from(spent.colored[crate::mana::Color::Black as usize])
                    + u32::from(spent.colored[crate::mana::Color::Red as usize]),
            });
        } else {
            self.sacrifice_own(ctx.controller, id);
        }
    }

    /// `Effect::CumulativeUpkeepCost`.
    pub(in crate::engine::casting) fn cumulative_upkeep_cost_effect(
        &mut self,
        ctx: &EffectCtx,
        cost: &Cost,
    ) {
        let Some(id) = self.source_permanent(ctx) else {
            return;
        };
        self.add_counters(id, CounterKind::Age, 1);
        let n = self.objects[id].counters(CounterKind::Age);
        // CR 702.24a: the cost once for each age counter.
        let mut c = (*cost).clone();
        // "Pay {B} and 1 life" (Infernal Darkness).
        if !c.mana.symbols().is_empty() && n > 0 {
            let once = cost.mana.to_string();
            if let Ok(all) = ManaCost::parse(&once.repeat(n as usize)) {
                c.mana = all;
            }
        }
        c.life *= n;
        c.discard *= n;
        c.energy *= n;
        if let Some((_, times)) = &mut c.part {
            *times *= n;
        }
        if n == 0 {
            // No age counter could be put on it (Suncleanser, Solemnity):
            // nothing to pay, "you may pay {0}" (its ruling).
            c = Cost::default();
        } else if c.sacrifice.is_some() {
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
            self.sacrifice_own(ctx.controller, id);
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
        let Some(id) = self.source_permanent(ctx) else {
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
        // The counters put on a chosen creature (Sheltering Ancient), or on
        // the permanent itself (Aboroth): not where they can't be put (CR
        // 118.3; Melira, Sylvok Outcast). With no age counter nothing is
        // to be paid.
        let on_chosen = effects.iter().find_map(|e| match e {
            Effect::AddCounters {
                kind,
                to: Recipient::CreatedObject,
                ..
            } => Some(*kind),
            _ => None,
        });
        let payable = n == 0
            || effects.iter().all(|e| match e {
                Effect::ChooseAct { act, filter, .. } if distinct => {
                    self.act_candidates(ctx, *act, filter).len() >= n as usize
                }
                Effect::ChooseAct { act, filter, .. } if on_chosen.is_some() => {
                    !self.counter_hosts(ctx, *act, filter, on_chosen).is_empty()
                }
                Effect::AddCounters {
                    kind,
                    to: Recipient::Source,
                    ..
                } => !self.counters_denied(id, *kind),
                // CR 121.2b: a player who can't draw them all can't pay a
                // cost of drawing them (Psychic Vortex under Narset, Parter
                // of Veils).
                Effect::DrawCards {
                    who: Recipient::You,
                    count,
                } => {
                    let each = self.eval_num(*count, ctx);
                    !self.cant_draw_all(ctx.controller, each.saturating_mul(n))
                }
                Effect::GainLife {
                    who: Recipient::EachOpponent,
                    ..
                } => !self.life_gainers(ctx.controller).is_empty(),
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
            // The cost, not an effect: "Put a +1/+1 counter on a creature
            // an opponent controls" isn't doubled by Doubling Season.
            let was = std::mem::replace(&mut self.paying_cost, true);
            for _ in 0..n {
                for e in effects {
                    if on_chosen.is_some()
                        && let Effect::ChooseAct { act, filter, .. } = e
                    {
                        let hosts = self.counter_hosts(ctx, *act, filter, on_chosen);
                        ctx.created = match hosts.len() {
                            0 => None,
                            1 => Some(hosts[0]),
                            _ => {
                                let options = hosts.iter().map(|h| Choice::Sacrifice(*h)).collect();
                                let k = self.choose_mid(
                                    ctx.controller,
                                    DecisionKind::ChooseCard,
                                    options,
                                );
                                hosts.get(k).copied()
                            }
                        };
                    } else if let Effect::GainLife {
                        amount,
                        who: Recipient::EachOpponent,
                    } = e
                    {
                        // "an opponent gains 1 life": one of the payer's
                        // choice.
                        let able = self.life_gainers(ctx.controller);
                        let k = if able.len() > 1 {
                            let options = able
                                .iter()
                                .map(|p| Choice::Target(Target::Player(*p)))
                                .collect();
                            self.choose_mid(ctx.controller, DecisionKind::ChooseCard, options)
                        } else {
                            0
                        };
                        if let Some(p) = able.get(k).copied() {
                            let n = self.eval_num(*amount, ctx);
                            self.gain_life(p, n);
                        }
                    } else {
                        self.apply_effect(ctx, e);
                    }
                }
            }
            self.paying_cost = was;
        } else {
            self.sacrifice_own(ctx.controller, id);
        }
    }

    /// `p`, told to sacrifice the permanent `id`, does if they still control
    /// it (CR 701.21a).
    fn sacrifice_own(&mut self, p: PlayerId, id: ObjId) {
        if self.objects.get(id).is_some_and(|o| o.controller == p) {
            self.sacrifice(id);
        }
    }

    /// What a cost of putting a `kind` counter on a permanent `act` chooses
    /// may choose: those the counter can be put on (CR 118.3).
    fn counter_hosts(
        &self,
        ctx: &EffectCtx,
        act: crate::card::ChooseAct,
        filter: &crate::card::ObjFilter,
        kind: Option<CounterKind>,
    ) -> Vec<ObjId> {
        let mut hosts = self.act_candidates(ctx, act, filter);
        hosts.retain(|h| kind.is_none_or(|k| !self.counters_denied(*h, k)));
        hosts
    }
}

/// What only this family calls.
impl GameState {
    /// `Effect::UnlessPaysCost` (CR 702.21a, 118.3): `p` may pay one of
    /// `alts` in full; whether they did. Only alternatives `p` can pay in
    /// full are offered: first whether to pay (`PayOrCounter`), then,
    /// with several, which (`ChooseOption`, `Mode(i)` the `i`th).
    #[cold]
    #[allow(clippy::too_many_lines, clippy::many_single_char_names)] // one step per cost part
    pub(super) fn pay_unless_cost(
        &mut self,
        ctx: &EffectCtx,
        p: PlayerId,
        alts: &[crate::card::UnlessCost],
    ) -> bool {
        let src = ctx.source;
        let life_of = |s: &Self, a: &crate::card::UnlessCost| {
            a.cost.life + a.life_count.map_or(0, |n| s.eval_num(n, ctx))
        };
        // "an amount of {E} equal to its mana value" (CR 107.14).
        let energy_of = |s: &Self, a: &crate::card::UnlessCost| {
            a.cost
                .energy
                .saturating_add(a.energy_count.map_or(0, |n| s.eval_num(n, ctx)))
        };
        // "unless you pay its mana cost" (Disruption Aura's granted
        // trigger): the source's mana cost, X 0 (CR 107.3).
        let req_of = |s: &Self, a: &crate::card::UnlessCost| {
            let mut req = a.cost.mana.requirements(0);
            if a.cost.own_mana
                && let Some(o) = s.objects.get(src)
            {
                req.add(&s.mana_cost_of(o).requirements(0));
            }
            s.spent_freely(p, &req)
        };
        let sources_of = |s: &Self, a: &crate::card::UnlessCost| {
            let req = req_of(s, a);
            let mut sources = s.sources_for(p, &req);
            if a.cost.waterbend {
                sources.extend(s.waterbend_sources(p, req.generic, None));
            }
            sources
        };
        // CR 118.6: an object with no mana cost has an unpayable one.
        let no_cost = |s: &Self, a: &crate::card::UnlessCost| {
            a.cost.own_mana && s.objects.get(src).is_none_or(|o| s.lacks_mana_cost(o))
        };
        let payable: Vec<usize> = alts
            .iter()
            .enumerate()
            .filter(|(_, a)| {
                let life = life_of(self, a);
                let ps = self.player(p);
                let req = req_of(self, a);
                !no_cost(self, a)
                    && (life == 0 || i64::from(ps.life) >= i64::from(life))
                    && ps.energy >= energy_of(self, a)
                    // A player who can't get counters can't pay with them.
                    && (a.poison == 0 || !self.player_cant_get_counters(p))
                    && self.costs_payable(p, &a.cost, src, crate::card::PaidFor::Other)
                    // "... unless you sacrifice a creature" of an
                    // opponent's: not with Sigarda, Host of Herons.
                    && !(a.cost.sacrifice.is_some()
                        && !a.cost.taps_chosen()
                        && self.sacrifice_barred(p))
                    && !(a.cost.discard > 0 && self.discard_barred(p))
                    && {
                        // The mana with the rest of it kept (CR 118.3).
                        let sources = sources_of(self, a);
                        let pays = |held: &Held| {
                            let barred = held.barred(None);
                            self.payable_barred(p, &sources, &ps.mana_pool, &req, ps.life, barred)
                        };
                        let held = Held {
                            life,
                            ..Held::default()
                        };
                        pays(&held)
                            && self
                                .rest_held(p, &a.cost, src, 0, (None, None), &held, &pays)
                                .is_some()
                    }
            })
            .map(|(i, _)| i)
            .collect();
        if payable.is_empty() {
            return false;
        }
        let def = self.source_def(ctx);
        let k = self.choose_mid(
            p,
            DecisionKind::PayOrCounter { def },
            vec![Choice::Accept, Choice::Decline],
        );
        if k != 0 {
            return false;
        }
        let i = if payable.len() == 1 {
            payable[0]
        } else {
            let options: Vec<Choice> = payable.iter().map(|i| Choice::Mode(*i)).collect();
            let labels = payable
                .iter()
                .map(|i| match alts[*i].text.as_str() {
                    "" => String::new(),
                    t => format!("pay {t}"),
                })
                .collect();
            let k = self.choose_mid_labeled(p, DecisionKind::ChooseOption { def }, options, labels);
            payable.get(k).copied().unwrap_or(payable[0])
        };
        let a = &alts[i];
        let c = &a.cost;
        let life = life_of(self, a);
        let energy = energy_of(self, a);
        let sources = sources_of(self, a);
        let req = req_of(self, a);
        let held = Held {
            life,
            ..Held::default()
        };
        let held = {
            let ps = self.player(p);
            let pays = |held: &Held| {
                let barred = held.barred(None);
                self.payable_barred(p, &sources, &ps.mana_pool, &req, ps.life, barred)
            };
            self.rest_held(p, c, src, 0, (None, None), &held, &pays)
                .unwrap_or(held)
        };
        self.pay_from_barred(p, &req, &sources, held.barred(None));
        // CR 701.67c: paying a waterbend cost ("Ward—Waterbend {4}").
        if c.waterbend {
            self.note_bend(p, crate::card::KeywordAction::Waterbend);
        }
        if life > 0 {
            self.pay_life(p, i32::try_from(life).unwrap_or(i32::MAX));
        }
        self.add_poison_by(p, a.poison, Some(p));
        // CR 701.9: the payer chooses what to discard, or it is chosen at
        // random (CR 701.9b).
        for _ in 0..c.discard {
            let cands = self.discard_candidates(p, c.discard_filter.as_ref(), src);
            if cands.is_empty() {
                break;
            }
            let card = if c.discard_random {
                cands[rand::Rng::random_range(&mut self.rng, 0..cands.len())]
            } else {
                let options: Vec<Choice> = cands
                    .iter()
                    .map(|id| Choice::Discard {
                        card: *id,
                        def: self.objects[*id].def,
                    })
                    .collect();
                let k = self.choose_mid(p, DecisionKind::Discard, options);
                cands.get(k).copied().unwrap_or(cands[0])
            };
            self.discard_card(p, card);
        }
        // "Sacrifice three permanents": the payer chooses each, then they
        // are sacrificed together.
        if let Some(crate::card::SacCost::Filter(f)) = &c.sacrifice {
            let mut picks: SmallVec<[ObjId; 4]> = SmallVec::new();
            for _ in 0..c.chosen_count() {
                let options: Vec<Choice> = self
                    .sacrifice_candidates(p, f, src, c.sacrifices_for(crate::card::PaidFor::Other))
                    .into_iter()
                    .filter(|id| !picks.contains(id))
                    .map(Choice::Sacrifice)
                    .collect();
                if options.is_empty() {
                    break;
                }
                let k = self.choose_mid(p, DecisionKind::Edict, options.clone());
                if let Some(Choice::Sacrifice(id)) = options.get(k).or(options.first()) {
                    picks.push(*id);
                }
            }
            let together = self.begin_together(picks.len());
            for id in picks {
                self.sacrifice(id);
            }
            self.end_together(together);
        }
        // Collect evidence, blight and the like.
        let rest = Cost {
            mana: crate::mana::ManaCost::default(),
            life: 0,
            discard: 0,
            discard_random: false,
            sacrifice: None,
            energy,
            ..c.clone()
        };
        self.pay_other_costs(p, &rest, src, None, None);
        true
    }

    /// "When this creature dies, you may pay {X}. If you do, return another
    /// target Zombie creature card with mana value X from your graveyard to
    /// the battlefield." (Relentless Dead): X is chosen as the ability
    /// resolves, after its target; a target "with mana value X" that
    /// doesn't have the X paid is no longer legal (CR 608.2b).
    #[cold]
    #[inline(never)]
    fn recheck_x_targets(&self, ctx: &mut EffectCtx, x: u32) {
        let Some(def) = self
            .objects
            .get(ctx.source)
            .map(|o| o.def)
            .or_else(|| self.lki.get(&ctx.source).map(|l| l.object.def))
        else {
            return;
        };
        let pays_x = |a: &AbilityDef| {
            a.all_effects()
                .iter()
                .any(|e| matches!(e, Effect::Pay { mana, .. } if mana.has_x()))
        };
        let specs: Vec<TargetSpec> = self
            .pool
            .get(def)
            .abilities
            .iter()
            .find_map(|a| match a {
                AbilityDef::Triggered(t) if t.targets.len() == ctx.targets.len() && pays_x(a) => {
                    Some(t.targets.clone())
                }
                _ => None,
            })
            .unwrap_or_default();
        for (i, spec) in specs.iter().enumerate() {
            let f = match self.pool.base_spec(*spec) {
                TargetSpec::Filtered(f)
                | TargetSpec::GraveyardCard { filter: f, .. }
                | TargetSpec::ExileCard { filter: f, .. } => self.pool.filter(f),
                _ => continue,
            };
            if !f.status.mana_value_x {
                continue;
            }
            let Some((cmp, n)) = f.mana_value else {
                continue;
            };
            let fits = match ctx.targets.get(i) {
                Some(Target::Object(id)) => self
                    .objects
                    .get(*id)
                    .is_some_and(|o| cmp.holds(self.mana_value(o), x + u32::from(n))),
                _ => true,
            };
            if !fits && let Some(l) = ctx.legal.get_mut(i) {
                *l = false;
            }
        }
    }

    /// "Each player exiles all creature cards from their graveyard, then
    /// sacrifices all creatures they control, then puts all cards they
    /// exiled this way onto the battlefield." (Living End): every player
    /// takes each step, in turn order, before any player takes the next
    /// (CR 101.4); what each moved "this way" stays their own. The players
    /// take a step at once (CR 101.4): what they put onto the battlefield
    /// enters as one event (`GameState::held_enters`, CR 603.6a, 614.12),
    /// and what they sacrifice is chosen first and then leaves as one
    /// event (CR 603.10a: Blood Artist sees it all die, and a Kalitas
    /// sacrificed with them still exiles an opponent's creatures; its
    /// Zombies, made as they die, aren't sacrificed).
    #[cold]
    #[inline(never)]
    fn each_player_steps(&mut self, ctx: &mut EffectCtx, players: &[PlayerId], effects: &[Effect]) {
        // Each player's own "this way" record and the resolution's
        // per-player words ("the revealed card", "it", "if they do").
        struct Theirs {
            moved: Vec<crate::state::Moved>,
            revealed: Vec<ObjId>,
            created: Option<ObjId>,
            created_tokens: SmallVec<[ObjId; 2]>,
            did: bool,
        }
        let base: Vec<crate::state::Moved> = self
            .this_way
            .as_ref()
            .map_or_else(Vec::new, |l| l.moved.clone());
        let n = base.len();
        let mut theirs: Vec<Theirs> = players
            .iter()
            .map(|_| Theirs {
                moved: base.clone(),
                revealed: ctx.revealed.clone(),
                created: ctx.created,
                created_tokens: ctx.created_tokens.clone(),
                did: ctx.did,
            })
            .collect();
        let swap = |st: &mut Self, ctx: &mut EffectCtx, t: &mut Theirs| {
            if let Some(l) = &mut st.this_way {
                std::mem::swap(&mut l.moved, &mut t.moved);
            }
            std::mem::swap(&mut ctx.revealed, &mut t.revealed);
            std::mem::swap(&mut ctx.created, &mut t.created);
            std::mem::swap(&mut ctx.created_tokens, &mut t.created_tokens);
            std::mem::swap(&mut ctx.did, &mut t.did);
        };
        let keep = self.held_keep;
        for e in effects {
            // The step before has happened.
            if !keep {
                self.release_enters();
            }
            self.held_keep = true;
            if let Effect::Sacrifice { what } = e {
                let mut chosen: SmallVec<[SmallVec<[Target; 2]>; 4]> = SmallVec::new();
                for (i, p) in players.iter().enumerate() {
                    ctx.controller = *p;
                    swap(self, ctx, &mut theirs[i]);
                    chosen.push(self.sacrificed_by(ctx, *what));
                    swap(self, ctx, &mut theirs[i]);
                }
                self.batch_from = self.next_timestamp;
                let together = self.begin_together(chosen.iter().map(SmallVec::len).sum());
                for (i, p) in players.iter().enumerate() {
                    ctx.controller = *p;
                    swap(self, ctx, &mut theirs[i]);
                    let mut any = false;
                    for t in &chosen[i] {
                        if let Some(id) = on_battlefield(self, *t) {
                            self.sacrifice(id);
                            any |= on_battlefield(self, *t).is_none();
                        }
                    }
                    if !any {
                        ctx.nothing_done();
                    }
                    swap(self, ctx, &mut theirs[i]);
                }
                self.end_together(together);
            } else {
                for (i, p) in players.iter().enumerate() {
                    ctx.controller = *p;
                    swap(self, ctx, &mut theirs[i]);
                    self.apply_effect(ctx, e);
                    swap(self, ctx, &mut theirs[i]);
                }
            }
            self.held_keep = keep;
        }
        if !keep {
            self.release_enters();
        }
        if let Some(last) = theirs.last_mut() {
            ctx.revealed = std::mem::take(&mut last.revealed);
            ctx.created = last.created;
            ctx.created_tokens = std::mem::take(&mut last.created_tokens);
            ctx.did = last.did;
        }
        if let Some(l) = &mut self.this_way {
            let mut all = base;
            for t in theirs {
                all.extend(t.moved.into_iter().skip(n));
            }
            l.moved = all;
        }
    }

    /// The opponents of `p` who can gain life: "a cost that involves having
    /// that player gain life can't be paid" for one who can't (CR 119.7).
    fn life_gainers(&self, p: PlayerId) -> SmallVec<[PlayerId; 4]> {
        self.players_in_game()
            .filter(|q| *q != p && !self.cant_gain_life(*q) && !self.life_cant_change(*q))
            .collect()
    }
}
