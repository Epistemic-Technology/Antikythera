//! Life gained, lost, set and exchanged as an effect resolves (CR 119), and
//! winning or losing the game by an effect (CR 104).

use super::on_battlefield;
use crate::card::{LifeTo, Modification, Num, PtValue, Recipient};
use crate::decision::{Choice, DecisionKind};
use crate::engine::casting::EffectCtx;
use crate::event::Event;
use crate::ids::PlayerId;
use crate::state::{Duration, GameState, Target};
use smallvec::SmallVec;

impl GameState {
    /// `Effect::GainLife`.
    pub(in crate::engine::casting) fn gain_life_effect(
        &mut self,
        ctx: &EffectCtx,
        amount: Num,
        who: Recipient,
    ) {
        let players: SmallVec<[PlayerId; 4]> = self
            .recipients(ctx, who)
            .into_iter()
            .filter_map(|t| match t {
                Target::Player(p) => Some(p),
                Target::Object(_) => None,
            })
            .collect();
        for (k, p) in players.iter().enumerate() {
            // A player named twice ("you and that player" when
            // that player is you, Angel of Destiny) gains once,
            // both amounts together, as one event (the ruling).
            if players[..k].contains(p) {
                continue;
            }
            let times = players.iter().filter(|q| *q == p).count();
            let n = self.eval_num(amount, ctx);
            self.gain_life(*p, n.saturating_mul(u32::try_from(times).unwrap_or(1)));
        }
    }

    /// `Effect::LoseLife`.
    pub(in crate::engine::casting) fn lose_life_effect(
        &mut self,
        ctx: &mut EffectCtx,
        amount: Num,
        who: Recipient,
    ) {
        let (mut due, mut lost) = (0u32, 0u32);
        for t in self.recipients(ctx, who) {
            if let Target::Player(p) = t {
                self.set_acting(Some(p));
                let n = match ctx.drew {
                    Some((q, drew, n)) if q == p && self.same_num(amount, drew, ctx) => n,
                    _ => self.eval_num(amount, ctx),
                };
                due = due.saturating_add(n);
                lost = lost.saturating_add(self.lose_life_counted(p, n));
            }
        }
        self.set_acting(None);
        // "Target opponent loses 1 life for each attacking creature
        // you control. You gain that much life."
        ctx.trigger_amount = lost;
        if due > 0 && lost == 0 {
            ctx.nothing_done();
        }
    }

    /// `p` loses `n` life; how much was lost, which "that much life" and
    /// "if you do" after it are about (CR 608.2c, 119.8; the rulings of
    /// extort): none if `p`'s life total can't change.
    fn lose_life_counted(&mut self, p: PlayerId, n: u32) -> u32 {
        let was = self.player(p).life;
        self.lose_life(p, n);
        u32::try_from(was - self.player(p).life).unwrap_or(0)
    }

    /// `Effect::LoseGame`.
    pub(in crate::engine::casting) fn lose_game_effect(&mut self, ctx: &EffectCtx, who: Recipient) {
        // CR 104.3e: "You lose the game."
        for t in self.recipients(ctx, who) {
            if let Target::Player(p) = t {
                self.lose_by_effect(p);
            }
        }
    }

    /// An effect says `p` loses the game (CR 104.3e).
    pub(in crate::engine) fn lose_by_effect(&mut self, p: PlayerId) {
        if self.player(p).lost.is_none() && !self.cant_lose(p) && !self.lose_instead(p) {
            let reason = crate::state::LossReason::Effect;
            self.player_mut(p).lost = Some(reason);
            self.emit(Event::PlayerLost { player: p, reason });
            self.cbump();
        }
    }

    /// `Effect::LoseHalfLife`.
    pub(in crate::engine::casting) fn lose_half_life_effect(
        &mut self,
        ctx: &mut EffectCtx,
        who: Recipient,
    ) {
        // CR 107.1a: rounded up.
        let mut lost = 0u32;
        for t in self.recipients(ctx, who) {
            if let Target::Player(p) = t {
                let life = self.player(p).life.max(0);
                let n = life - life / 2;
                lost = lost.saturating_add(self.lose_life_counted(p, n.unsigned_abs()));
            }
        }
        ctx.trigger_amount = lost;
    }

    /// `Effect::RedistributeLife`.
    pub(in crate::engine::casting) fn redistribute_life_effect(&mut self, ctx: &EffectCtx) {
        let ps: Vec<PlayerId> = self
            .players_in_game()
            .filter(|p| !self.life_cant_change(*p))
            .collect();
        if ps.len() < 2 {
            return;
        }
        let lives: Vec<i32> = ps.iter().map(|p| self.player(*p).life).collect();
        // Every assignment of the totals (n <= 4 in practice):
        // the identity first.
        let mut perms: Vec<Vec<usize>> = vec![(0..ps.len()).collect()];
        let mut i = 0;
        while i < perms.len() && perms.len() < 24 {
            let base = perms[i].clone();
            for a in 0..base.len() {
                for b in a + 1..base.len() {
                    let mut q = base.clone();
                    q.swap(a, b);
                    if !perms.contains(&q) {
                        perms.push(q);
                    }
                }
            }
            i += 1;
        }
        // CR 119.7: a player who can't gain life can't receive a higher
        // total. (The identity always stays.)
        let no_gain: Vec<bool> = ps.iter().map(|p| self.cant_gain_life(*p)).collect();
        perms.retain(|q| {
            q.iter()
                .enumerate()
                .all(|(at, from)| !no_gain[at] || lives[*from] <= lives[at])
        });
        let labels: Vec<String> = perms
            .iter()
            .map(|q| {
                q.iter()
                    .map(|j| lives[*j].to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .collect();
        let options: Vec<Choice> = (0..perms.len()).map(Choice::Mode).collect();
        let def = self.source_def(ctx);
        let k = self.choose_mid_labeled(
            ctx.controller,
            DecisionKind::ChooseOption { def },
            options,
            labels,
        );
        let chosen = perms[k.min(perms.len() - 1)].clone();
        for (at, p) in ps.iter().enumerate() {
            let diff = lives[chosen[at]] - lives[at];
            match diff.cmp(&0) {
                std::cmp::Ordering::Less => self.lose_life(*p, diff.unsigned_abs()),
                std::cmp::Ordering::Greater => self.gain_life(*p, diff.unsigned_abs()),
                std::cmp::Ordering::Equal => {}
            }
        }
    }

    /// `Effect::PayAnyLife`.
    pub(in crate::engine::casting) fn pay_any_life_effect(&mut self, ctx: &mut EffectCtx) {
        let p = ctx.controller;
        let have = u32::try_from(self.payable_life(p).max(0))
            .unwrap_or(0)
            .min(99);
        let options: Vec<Choice> = (0..=have).rev().map(Choice::X).collect();
        let k = self.choose_mid(p, DecisionKind::ChooseX { spell: ctx.source }, options);
        let paid = have.saturating_sub(u32::try_from(k).unwrap_or(0));
        self.pay_life(p, i32::try_from(paid).unwrap_or(0));
        ctx.x = paid;
        ctx.trigger_amount = paid;
        self.bump();
    }

    /// `Effect::ExchangeLife`.
    pub(in crate::engine::casting) fn exchange_life_effect(
        &mut self,
        ctx: &mut EffectCtx,
        with: Recipient,
    ) {
        ctx.did = false;
        let me = ctx.controller;
        let Some(them) = self
            .recipients(ctx, with)
            .into_iter()
            .find_map(|t| match t {
                Target::Player(o) if o != me && self.player(o).lost.is_none() => Some(o),
                _ => None,
            })
        else {
            return;
        };
        ctx.did = self.exchange_life_totals(me, them) == Some(me);
    }

    /// `a` and `b` exchange life totals (CR 701.12c): each gains or loses
    /// the life necessary to equal the other's former total. The player who
    /// lost life, or `None` if nothing changed.
    fn exchange_life_totals(&mut self, a: PlayerId, b: PlayerId) -> Option<PlayerId> {
        let (la, lb) = (self.player(a).life, self.player(b).life);
        let (loser, gainer, diff) = match la.cmp(&lb) {
            std::cmp::Ordering::Equal => return None,
            std::cmp::Ordering::Greater => (a, b, la - lb),
            std::cmp::Ordering::Less => (b, a, lb - la),
        };
        // CR 701.12a, 119.7-119.8: all of the exchange or none of it.
        if self.life_cant_change(loser)
            || self.life_cant_change(gainer)
            || self.cant_gain_life(gainer)
        {
            return None;
        }
        // The loss is life lost (CR 701.12c): its replacements and
        // floors apply (Bloodletter of Aclazotz).
        self.lose_life(loser, diff.unsigned_abs());
        self.gain_life(gainer, diff.unsigned_abs());
        Some(loser)
    }

    /// `Effect::ExchangeLifePt`.
    pub(in crate::engine::casting) fn exchange_life_pt_effect(
        &mut self,
        ctx: &EffectCtx,
        who: Recipient,
        with: Recipient,
        toughness: bool,
    ) {
        let Some(p) = self.recipients(ctx, who).into_iter().find_map(|t| match t {
            Target::Player(p) if self.player(p).lost.is_none() => Some(p),
            _ => None,
        }) else {
            return;
        };
        let Some(id) = self
            .recipients(ctx, with)
            .into_iter()
            .find_map(|t| on_battlefield(self, t))
        else {
            return;
        };
        let Some(c) = self.characteristics(id) else {
            return;
        };
        // A permanent that is no longer a creature has neither (CR 208.3),
        // so there is nothing to exchange (CR 701.12a).
        if !c.is_creature() {
            return;
        }
        let value = i32::from(if toughness { c.toughness } else { c.power });
        let life = self.player(p).life;
        // CR 701.12a, 701.12g: an exchange that can't happen completely
        // doesn't happen at all.
        if self.life_cant_change(p) || (life < value && self.cant_gain_life(p)) {
            return;
        }
        if life < value {
            self.gain_life(p, (value - life).unsigned_abs());
        } else if life > value {
            self.lose_life(p, (life - value).unsigned_abs());
        }
        let set = PtValue::Fixed(life);
        let part = if toughness {
            Modification::SetPt {
                power: PtValue::Unchanged,
                toughness: set,
            }
        } else {
            Modification::SetPt {
                power: set,
                toughness: PtValue::Unchanged,
            }
        };
        self.effect_on(ctx, id, smallvec::smallvec![part], Duration::Permanent);
    }

    /// `Effect::ExchangeLifeBetween`.
    pub(in crate::engine::casting) fn exchange_life_between_effect(
        &mut self,
        ctx: &EffectCtx,
        who: Recipient,
    ) {
        let ps: SmallVec<[PlayerId; 2]> = self
            .recipients(ctx, who)
            .into_iter()
            .filter_map(|t| match t {
                Target::Player(p) if self.player(p).lost.is_none() => Some(p),
                _ => None,
            })
            .collect();
        let [a, b, ..] = ps[..] else {
            return;
        };
        if a == b {
            return;
        }
        self.exchange_life_totals(a, b);
    }

    /// `Effect::LifeBecomesHalfStarting`.
    pub(in crate::engine::casting) fn life_becomes_half_starting_effect(
        &mut self,
        ctx: &EffectCtx,
        who: Recipient,
    ) {
        // CR 119.5: the life gained or lost to reach the total.
        let half = (self.starting_life + 1).div_euclid(2);
        for t in self.recipients(ctx, who) {
            if let Target::Player(p) = t {
                let life = self.player(p).life;
                if life < half {
                    self.gain_life(p, (half - life).unsigned_abs());
                } else if life > half {
                    self.lose_life(p, (life - half).unsigned_abs());
                }
            }
        }
    }

    /// `Effect::LifeBecomes`.
    pub(in crate::engine::casting) fn life_becomes_effect(
        &mut self,
        ctx: &EffectCtx,
        who: Recipient,
        to: LifeTo,
    ) {
        // CR 119.5: the life gained or lost to reach the total.
        let lives = || self.players_in_game().map(|p| self.player(p).life);
        let fixed = match to {
            crate::card::LifeTo::Starting => Some(self.starting_life),
            crate::card::LifeTo::HalfStartingDown => Some(self.starting_life.div_euclid(2)),
            crate::card::LifeTo::Highest => lives().max(),
            crate::card::LifeTo::Lowest => lives().min(),
            crate::card::LifeTo::Amount(_) => None,
        };
        let mut goals: SmallVec<[(PlayerId, i32); 4]> = SmallVec::new();
        for t in self.recipients(ctx, who) {
            if let Target::Player(p) = t {
                let goal = match (fixed, to) {
                    (Some(g), _) => g,
                    (None, crate::card::LifeTo::Amount(n)) => {
                        self.set_acting(Some(p));
                        i32::try_from(self.eval_num(n, ctx)).unwrap_or(i32::MAX)
                    }
                    (None, _) => continue,
                };
                goals.push((p, goal));
            }
        }
        self.set_acting(None);
        for (p, goal) in goals {
            let life = self.player(p).life;
            if life < goal {
                self.gain_life(p, (goal - life).unsigned_abs());
            } else if life > goal {
                self.lose_life(p, (life - goal).unsigned_abs());
            }
        }
    }

    /// `Effect::WinGame`.
    pub(in crate::engine::casting) fn win_game_effect(&mut self, ctx: &EffectCtx, who: Recipient) {
        // CR 104.2b: "You win the game."
        for t in self.recipients(ctx, who) {
            if let Target::Player(p) = t
                && self.player(p).lost.is_none()
            {
                self.win_game(p);
            }
        }
    }

    /// `Effect::DoubleLife`.
    pub(in crate::engine::casting) fn double_life_effect(
        &mut self,
        ctx: &EffectCtx,
        who: Recipient,
    ) {
        for t in self.recipients(ctx, who) {
            if let Target::Player(p) = t {
                // CR 701.10d: gain or lose so the total is twice
                // what it was.
                let life = self.player(p).life;
                if life > 0 {
                    self.gain_life(p, life.unsigned_abs());
                } else if life < 0 {
                    self.lose_life(p, life.unsigned_abs());
                }
            }
        }
    }
}
