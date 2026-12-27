//! Resolving spells and abilities (CR 608).

mod context;
pub(super) mod effects;

pub(in crate::engine) use context::{EffectCtx, Idle};
pub(in crate::engine) use effects::copy::{GRAVESTORM, NO_COPIES};
