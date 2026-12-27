//! Coin flips, die rolls, clashes and other random outcomes as an effect
//! resolves (CR 705, 706).

use super::on_battlefield;
use crate::card::{DieModifier, DieRow, Effect, Recipient};
use crate::decision::{Choice, DecisionKind};
use crate::engine::casting::EffectCtx;
use crate::event::Event;
use crate::ids::{ObjId, PlayerId};
use crate::state::{GameState, Target, Zone};
use smallvec::SmallVec;

impl GameState {
    /// `Effect::FlipCoins`.
    pub(in crate::engine::casting) fn flip_coins_effect(
        &mut self,
        ctx: &EffectCtx,
        n: u8,
        called: bool,
    ) {
        // CR 705.2: a flip with no call has no winner; each coin comes up heads
        // half the time.
        // "those coins come up heads" (Edgar, King of Figaro).
        let mut heads = 0u8;
        if self.first_flips_won(ctx.controller) {
            heads = n;
            for _ in 0..n {
                self.uncalled_flip_won(ctx.controller);
            }
        } else {
            for _ in 0..n {
                let won = self.flip_one_coin(ctx.controller);
                if called {
                    self.emit(Event::FlippedCoin {
                        player: ctx.controller,
                        won,
                    });
                }
                heads += u8::from(won);
            }
        }
        self.coins_heads = heads;
    }

    /// `Effect::FlipUntilLose`.
    pub(in crate::engine::casting) fn flip_until_lose_effect(&mut self, ctx: &EffectCtx) {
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
        ctx: &EffectCtx,
        to: Recipient,
    ) {
        // "flip a coin for each creature that isn't a Demon, Devil, or
        // Imp. Destroy each creature whose coin comes up tails."
        let creatures: Vec<ObjId> = self
            .recipients(ctx, to)
            .into_iter()
            .filter_map(|t| on_battlefield(self, t))
            .collect();
        // No creature, no coin flipped.
        if creatures.is_empty() {
            return;
        }
        let all_heads = self.first_flips_won(ctx.controller);
        let mut tails: Vec<ObjId> = Vec::new();
        for id in creatures {
            if all_heads {
                self.uncalled_flip_won(ctx.controller);
            } else if !self.flip_one_coin(ctx.controller) {
                tails.push(id);
            }
        }
        self.destroy_together(tails, true);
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
        ctx: &EffectCtx,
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
        ctx: &EffectCtx,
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
        for (p, won) in [(you, first[0]), (opp, first[1])] {
            if won {
                self.uncalled_flip_won(p);
            }
        }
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
            // Each repetition's damage is an event of its own.
            self.settle_damage();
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
        let first = self.first_flips_won(ctx.controller);
        let win = first || self.flip_one_coin(ctx.controller);
        // A flip with no call is neither won nor lost (CR 705.2), unless
        // an effect says it is won (CR 705.3).
        if !no_call || first {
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
        modifier: Option<DieModifier>,
        rows: &[DieRow],
    ) {
        loop {
            let natural = u32::from(self.roll_die(ctx.controller, sides));
            // CR 706.2b: the modifier makes the result.
            let result = match modifier {
                None => natural,
                Some(DieModifier::Plus(n)) => natural.saturating_add(self.eval_num(n, ctx)),
                Some(DieModifier::Minus(n)) => natural.saturating_sub(self.eval_num(n, ctx)),
            };
            // "Draw cards equal to the result."
            if rows.is_empty() {
                ctx.x = result;
            }
            let result = u8::try_from(result).unwrap_or(u8::MAX);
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

/// What only this family calls.
impl GameState {
    /// CR 705.3: a flip by `p` that only asks for heads or tails, so has
    /// no winner of its own (CR 705.2), is won because an effect says so
    /// ("those coins come up heads and you win those flips", Edgar, King
    /// of Figaro).
    pub(in crate::engine) fn uncalled_flip_won(&mut self, p: PlayerId) {
        self.emit(Event::FlippedCoin {
            player: p,
            won: true,
        });
    }

    /// The creature `id` explores (CR 701.44).
    /// Clash with an opponent (CR 701.23): `p` and an opponent each reveal
    /// the top card of their library, then each, starting with the active
    /// player (CR 101.4), puts theirs on the top or bottom. `p` wins if
    /// their card's mana value is greater than the opponent's (or the
    /// opponent revealed nothing, CR 701.23b, c).
    fn clash(&mut self, p: PlayerId) -> bool {
        let mut opp = self.next_player(p);
        while opp != p && self.player(opp).lost.is_some() {
            opp = self.next_player(opp);
        }
        let mut revealed: SmallVec<[(PlayerId, ObjId, u32); 2]> = SmallVec::new();
        for who in [p, opp] {
            if who == p && !revealed.is_empty() {
                continue;
            }
            if let Some(top) = self.player(who).library.last().copied() {
                let def = self.objects[top].def;
                self.emit(Event::Revealed { obj: top, def });
                revealed.push((who, top, self.mana_value(&self.objects[top])));
            }
        }
        let mine = revealed.iter().find(|r| r.0 == p).map(|r| r.2);
        let theirs = revealed.iter().find(|r| r.0 != p).map(|r| r.2);
        let won = match (mine, theirs) {
            (Some(m), Some(t)) => m > t,
            (Some(_), None) => opp != p,
            (None, _) => false,
        };
        // "Whenever you clash" (CR 701.23): both players clash; each won
        // if their card's mana value was higher.
        let theirs_won = match (mine, theirs) {
            (Some(m), Some(t)) => t > m,
            (None, Some(_)) => true,
            _ => false,
        };
        revealed.sort_by_key(|r| r.0 != self.active_player);
        for (who, card, _) in revealed {
            let def = self.objects[card].def;
            let top = self.choose_mid(
                who,
                DecisionKind::TopOrBottom { def },
                vec![Choice::Accept, Choice::Decline],
            ) == 0;
            if !top {
                let lib = &mut self.player_mut(who).library;
                if let Some(i) = lib.iter().position(|c| *c == card) {
                    let c = lib.remove(i);
                    lib.insert(0, c);
                }
            }
        }
        // CR 701.23d: abilities that trigger on clashing trigger after it.
        for (who, w) in [(p, won), (opp, theirs_won)] {
            self.emit(Event::Acted {
                player: who,
                obj: None,
                action: crate::card::KeywordAction::Clash,
                n: u32::from(w),
            });
            if w {
                self.emit(Event::Acted {
                    player: who,
                    obj: None,
                    action: crate::card::KeywordAction::ClashWon,
                    n: 1,
                });
            }
            // No opponent to clash with: only the controller clashed.
            if opp == p {
                break;
            }
        }
        won
    }
}
