//! Handlers for effects, one module for each family. `apply_effect_now`
//! (casting.rs) matches the effect and calls its handler; an arm of three lines
//! or fewer stays in that match.
//!
//! A handler takes the effect's fields and the resolving ability's
//! `EffectCtx`, and leaves in the context what later instructions read:
//! `did` ("if you do"), `x`, `trigger_amount` ("that much").

mod characteristics;
mod choices;
mod combat;
mod control;
mod copy;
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
mod random;
mod stack;
mod tokens;
mod turns;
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
