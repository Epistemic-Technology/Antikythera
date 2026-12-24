//! Cache verification (`state::verify`) for the cache the engine keeps
//! beside the characteristics: each player's mana sources.

use crate::ids::PlayerId;
use crate::state::GameState;

impl GameState {
    /// The first cached list of mana sources that differs from one worked
    /// out now, described; `None` if those that are current agree, or a
    /// priority listing holds the cache.
    pub(crate) fn mana_cache_difference(&self) -> Option<String> {
        // `mana_key`'s key.
        let cv = if self.top_static_sources > 0 {
            self.cversion ^ self.top_key().wrapping_mul(0x9E37_79B9_7F4A_7C15)
        } else {
            self.cversion
        };
        if cv == 0 {
            return None;
        }
        for p in 0..2u8 {
            let slot = usize::from(p);
            let cached = {
                let mut cache = self.mana_cache.try_borrow_mut().ok()?;
                let (kcv, taps, turn, _) = &cache[slot];
                if (*kcv, *taps, *turn) != (cv, self.tap_epoch[slot], self.turn_number) {
                    continue;
                }
                // Emptied, so that `mana_sources` works the list out again.
                std::mem::take(&mut cache[slot]).3
            };
            let fresh = self.mana_sources(PlayerId(p));
            if cached != fresh {
                return Some(format!(
                    "mana sources cache of {} differs from a fresh list\n  cached {cached:?}\n  fresh {fresh:?}\n",
                    PlayerId(p)
                ));
            }
        }
        None
    }
}
