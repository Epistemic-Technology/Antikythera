//! Coin flips, die rolls, clashes and other random outcomes as an effect
//! resolves (CR 705, 706).

use super::on_battlefield;
use crate::card::{DieRow, Effect, Recipient};
use crate::decision::{Choice, DecisionKind};
use crate::engine::casting::EffectCtx;
use crate::event::Event;
use crate::ids::ObjId;
use crate::state::{GameState, Target, Zone};

impl GameState {
    /// `Effect::FlipCoins`.
    pub(in crate::engine::casting) fn flip_coins_effect(&mut self, ctx: &mut EffectCtx, n: u8) {
        // CR 705.2: a flip with no call; each coin comes up heads
        // half the time.
        // "those coins come up heads" (Edgar, King of Figaro).
        let mut heads = 0u8;
        if self.first_flips_won(ctx.controller) {
            heads = n;
        } else {
            for _ in 0..n {
                if self.flip_one_coin(ctx.controller) {
                    heads += 1;
                }
            }
        }
        self.coins_heads = heads;
    }

    /// `Effect::FlipUntilLose`.
    pub(in crate::engine::casting) fn flip_until_lose_effect(&mut self, ctx: &mut EffectCtx) {
        // "Flip a coin until you lose a flip." Edgar, King of Figaro
        // wins only the first flip (one instruction's first coin).
        let mut wins = 0u32;
        let mut first = self.first_flips_won(ctx.controller);
        // A flip is lost half the time; the bound only guards a
        // broken random number generator.
        for _ in 0..10_000 {
            let win = first || self.flip_one_coin(ctx.controller);
            first = false;
            self.emit(Event::FlippedCoin {
                player: ctx.controller,
                won: win,
            });
            if !win {
                break;
            }
            wins += 1;
        }
        self.coins_heads = u8::try_from(wins).unwrap_or(u8::MAX);
    }

    /// `Effect::FlipUntilLoseOrStop`.
    pub(in crate::engine::casting) fn flip_until_lose_or_stop_effect(
        &mut self,
        ctx: &mut EffectCtx,
        tiers: &[Vec<Effect>],
    ) {
        // Fiery Gambit.
        let p = ctx.controller;
        let def = self.resolving_def(ctx);
        let mut wins = 0u32;
        let mut lost = false;
        let mut first = self.first_flips_won(p);
        for _ in 0..10_000 {
            let win = first || self.flip_one_coin(p);
            first = false;
            self.emit(Event::FlippedCoin {
                player: p,
                won: win,
            });
            if !win {
                lost = true;
                break;
            }
            wins += 1;
            let k = self.choose_mid_labeled(
                p,
                DecisionKind::ChooseOption { def },
                vec![Choice::Mode(0), Choice::Mode(1)],
                vec!["flip again".to_string(), "stop flipping".to_string()],
            );
            if k == 1 {
                break;
            }
        }
        self.coins_heads = u8::try_from(wins).unwrap_or(u8::MAX);
        ctx.did = !lost;
        // "If you lose a flip, Fiery Gambit has no effect."
        if lost {
            return;
        }
        for (i, tier) in tiers.iter().enumerate() {
            if wins as usize > i {
                for e in tier {
                    self.apply_effect(ctx, e);
                }
            }
        }
    }

    /// `Effect::DestroyOnTails`.
    pub(in crate::engine::casting) fn destroy_on_tails_effect(
        &mut self,
        ctx: &mut EffectCtx,
        to: Recipient,
    ) {
        // "flip a coin for each creature that isn't a Demon, Devil, or
        // Imp. Destroy each creature whose coin comes up tails."
        let ts = self.recipients(ctx, to);
        let all_heads = self.first_flips_won(ctx.controller);
        let mut tails: Vec<ObjId> = Vec::new();
        for t in ts {
            if let Some(id) = on_battlefield(self, t)
                && !all_heads
                && !self.flip_one_coin(ctx.controller)
            {
                tails.push(id);
            }
        }
        let together = self.begin_together(tails.len());
        for id in tails {
            self.destroy(id);
        }
        self.end_together(together);
    }

    /// `Effect::IfRolledAtLeast`.
    pub(in crate::engine::casting) fn if_rolled_at_least_effect(
        &mut self,
        ctx: &mut EffectCtx,
        n: u32,
        then: &[Effect],
    ) {
        if ctx.trigger_amount >= n {
            for e in then {
                self.apply_effect(ctx, e);
            }
        }
    }

    /// `Effect::SacrificeRandomUntilLand`.
    pub(in crate::engine::casting) fn sacrifice_random_until_land_effect(
        &mut self,
        ctx: &mut EffectCtx,
        who: Recipient,
    ) {
        // Tyrant of Discord: until a land is sacrificed this way.
        for t in self.recipients(ctx, who) {
            let Target::Player(p) = t else {
                continue;
            };
            for _ in 0..1000 {
                let perms: Vec<ObjId> = self.permanents_of(p).collect();
                if perms.is_empty() {
                    break;
                }
                let id = perms[rand::Rng::random_range(&mut self.rng, 0..perms.len())];
                let land = self.characteristics(id).is_some_and(|c| c.is_land());
                self.sacrifice(id);
                if land
                    || self
                        .objects
                        .get(id)
                        .is_some_and(|o| o.zone == Zone::Battlefield)
                {
                    break;
                }
            }
        }
    }

    /// `Effect::FlipDamageUntilHeads`.
    pub(in crate::engine::casting) fn flip_damage_until_heads_effect(
        &mut self,
        ctx: &mut EffectCtx,
        with: Recipient,
    ) {
        // Mana Clash: both coins heads on the same flip ends it.
        let you = ctx.controller;
        let Some(opp) = self
            .recipients(ctx, with)
            .into_iter()
            .find_map(|t| match t {
                Target::Player(p) => Some(p),
                Target::Object(_) => None,
            })
        else {
            return;
        };
        let mut first = [self.first_flips_won(you), self.first_flips_won(opp)];
        let source = ctx.source;
        for _ in 0..10_000 {
            let a = first[0] || self.flip_one_coin(you);
            let b = first[1] || self.flip_one_coin(opp);
            first = [false, false];
            if !a {
                self.deal_damage(source, Target::Player(you), 1, false);
            }
            if !b {
                self.deal_damage(source, Target::Player(opp), 1, false);
            }
            if (a && b) || self.result.is_some() {
                break;
            }
        }
    }

    /// `Effect::FlipCoin`.
    pub(in crate::engine::casting) fn flip_coin_effect(
        &mut self,
        ctx: &mut EffectCtx,
        won: &[Effect],
        lost: &[Effect],
        no_call: bool,
    ) {
        // CR 705.2: the flipper calls heads or tails; the call
        // matches the result half the time.
        let win = self.first_flips_won(ctx.controller) || self.flip_one_coin(ctx.controller);
        // A flip with no call is neither won nor lost (CR 705.2).
        if !no_call {
            self.emit(Event::FlippedCoin {
                player: ctx.controller,
                won: win,
            });
        }
        // "When you win the flip, ..." / "When you lose the flip,
        // ...": the branch's reflexive ability triggers (CR 603.12).
        ctx.did = true;
        for e in if win { won } else { lost } {
            self.apply_effect(ctx, e);
        }
        ctx.did = win;
    }

    /// `Effect::Clash`.
    pub(in crate::engine::casting) fn clash_effect(&mut self, ctx: &mut EffectCtx, won: &[Effect]) {
        // "Otherwise, that player gains control of enchanted
        // creature." (Captivating Glance): with no other player of
        // its own (a step trigger's is its controller), the
        // ability's "that player" is the opponent clashed with (CR
        // 701.23a).
        if ctx.trigger_player.is_none_or(|t| t == ctx.controller) {
            let p = ctx.controller;
            let mut opp = self.next_player(p);
            while opp != p && self.player(opp).lost.is_some() {
                opp = self.next_player(opp);
            }
            if opp != p {
                ctx.trigger_player = Some(opp);
            }
        }
        // "Otherwise, ..." follows whether the clash was won.
        ctx.did = self.clash(ctx.controller);
        if ctx.did {
            for e in won {
                self.apply_effect(ctx, e);
            }
        }
    }

    /// `Effect::RollDie`.
    pub(in crate::engine::casting) fn roll_die_effect(
        &mut self,
        ctx: &mut EffectCtx,
        sides: u8,
        rows: &[DieRow],
    ) {
        loop {
            let result = self.roll_die(ctx.controller, sides);
            // CR 706.3a: the row whose range holds the result.
            let Some(row) = rows.iter().find(|r| (r.lo..=r.hi).contains(&result)) else {
                break;
            };
            for e in &row.effects {
                self.apply_effect(ctx, e);
            }
            // "You may roll again." (Delina, Wild Mage).
            if !row.effects.contains(&Effect::RollAgain) {
                break;
            }
            let def = self.source_def(ctx);
            if self.choose_mid(
                ctx.controller,
                DecisionKind::YouMay { def },
                vec![Choice::Accept, Choice::Decline],
            ) != 0
            {
                break;
            }
        }
    }
}
