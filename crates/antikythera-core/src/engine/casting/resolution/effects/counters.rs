//! Counters put on and taken off as an effect resolves (CR 122).
//! docs/development/adding-a-mechanic.md follows `RemoveCounters` through
//! the compiler to here.

use super::on_battlefield;
use crate::card::{CounterKind, Num, REMOVE_ALL, Recipient};
use crate::engine::casting::EffectCtx;
use crate::state::{GameState, Target, Zone};

impl GameState {
    /// `Effect::RemoveCounters`: `count` counters of `kind` (`REMOVE_ALL`:
    /// every one) from each of `to`, on the battlefield, suspended, or the
    /// source in exile. Sets `ctx.did` to whether any came off and, for
    /// `REMOVE_ALL`, `ctx.x` to how many.
    pub(in crate::engine::casting) fn remove_counters_effect(
        &mut self,
        ctx: &mut EffectCtx,
        kind: CounterKind,
        count: Num,
        to: Recipient,
    ) {
        // "Remove a bait counter from this Equipment. If you do,
        // ...": with none to remove, it isn't done (CR 608.2c).
        let mut removed = false;
        // "Remove all charge counters from this artifact. Add one
        // mana of any color for each charge counter removed this
        // way." (Coalition Relic): how many came off is the X of
        // what follows.
        let all = count == Num::N(REMOVE_ALL);
        let mut total = 0;
        for t in self.recipients(ctx, to) {
            if let Some(id) = on_battlefield(self, t) {
                let before = self.objects[id].counters(CounterKind::Any);
                let n = self.eval_num(count, ctx);
                if kind == CounterKind::Any && !all {
                    // "Remove X counters from target permanent"
                    // (Thornmantle Striker): each of a kind the
                    // controller chooses (CR 122.8).
                    self.remove_counters_chosen(ctx, id, None, n, false);
                } else {
                    self.remove_counters(id, kind, n);
                }
                let after = self
                    .objects
                    .get(id)
                    .map_or(0, |o| o.counters(CounterKind::Any));
                total += before.saturating_sub(after);
                removed |= after < before;
            } else if let Some(id) = self.suspended_target(t).or_else(|| {
                // "remove an egg counter from it" (Darigaaz
                // Reincarnated): an ability of a card in exile
                // removing counters from that card.
                (to == Recipient::Source
                    && t == Target::Object(ctx.source)
                    && self
                        .objects
                        .get(ctx.source)
                        .is_some_and(|o| o.zone == Zone::Exile))
                .then_some(ctx.source)
            }) {
                // "Remove two time counters from target permanent
                // or suspended card."
                let n = self.eval_num(count, ctx);
                let before = self.objects[id].counters(CounterKind::Any);
                self.remove_exiled_counters(id, kind, n);
                removed |= self
                    .objects
                    .get(id)
                    .is_some_and(|o| o.counters(CounterKind::Any) < before);
            }
        }
        if all {
            ctx.x = total;
            // "remove all +1/+1 counters from Ashling, and it deals
            // that much damage ..." (Ashling the Pilgrim): outside a
            // triggered ability, "that much" is the number removed.
            if ctx.trigger_obj.is_none() && ctx.trigger_player.is_none() && ctx.trigger_amount == 0
            {
                ctx.trigger_amount = total;
            }
        }
        ctx.did = removed;
    }
}
