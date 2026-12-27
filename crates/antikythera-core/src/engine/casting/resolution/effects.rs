//! Handlers for effects, one module for each family. `apply_effect_now`
//! (casting.rs) matches the effect and calls its handler; an arm of three lines
//! or fewer stays in that match.
//!
//! A handler is a method of `GameState` taking the resolving ability's
//! `EffectCtx` (`resolution/context.rs`), then the effect's fields:
//!
//! ```text
//! pub(in crate::engine::casting) fn x_effect(&mut self, ctx: &EffectCtx, to: Recipient)
//! ```
//!
//! It takes `&EffectCtx` if it only reads the context, and `&mut EffectCtx`
//! if it leaves in it what later instructions read: `did` ("if you do"),
//! `x`, `trigger_amount` ("that much"), `created`, `chosen`. A handler that
//! needs none of it takes no context. State that several families need
//! goes in `EffectCtx`, not in another argument.
//!
//! A helper that only one family calls is in that family's module, after
//! its handlers and private to it. One that several families or the
//! casting side call stays in casting.rs.

mod attachments;
mod board_procedures;
mod characteristics;
mod choices;
mod combat;
mod control;
pub(in crate::engine) mod copy;
mod counters;
mod damage;
mod destroy;
mod faces;
mod flow;
mod hand;
mod keyword_actions;
mod library;
mod life;
mod mana;
mod optional;
mod play;
mod procedures;
mod random;
mod retarget;
mod stack;
mod tokens;
mod turns;
mod whole;
mod zones;

use crate::ids::ObjId;
use crate::state::{GameState, Target, Zone};

/// `t`, if it is an object on the battlefield.
pub(in crate::engine::casting) fn on_battlefield(st: &GameState, t: Target) -> Option<ObjId> {
    match t {
        Target::Object(id) => st
            .objects
            .get(id)
            .is_some_and(|o| o.zone == Zone::Battlefield)
            .then_some(id),
        Target::Player(_) => None,
    }
}
