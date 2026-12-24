//! Cache verification: with it on, every use of the characteristics cache
//! is checked against a layer pass made from scratch, and the first
//! difference stops the game with a report (docs/architecture/game-state.md,
//! "The cache").
//!
//! Turn it on with `AKY_VERIFY_CACHE=1` in the environment or
//! `set_verify_cache(true)`. Off, it costs nothing on a cache hit: while it
//! is on the cache is stored under a key no state has (`VERIFY_KEY` set), so
//! every lookup takes the miss path, and only that path asks whether
//! verification is on.

use std::fmt::Write as _;
use std::sync::atomic::{AtomicU8, Ordering};

use super::{Characteristics, Derived, GameState};
use crate::ids::ObjId;

/// Set in the cache's key while verification is on, so that the hit path's
/// comparison with `GameState::cversion` fails.
pub(crate) const VERIFY_KEY: u64 = 1 << 63;

/// 0: not read from the environment yet; 1: off; 2: on.
static MODE: AtomicU8 = AtomicU8::new(0);

/// Whether cached characteristics are checked against a fresh layer pass.
/// Asked only where a layer pass is about to run anyway.
#[cold]
#[inline(never)]
pub fn verify_cache() -> bool {
    match MODE.load(Ordering::Relaxed) {
        0 => {
            let on =
                std::env::var_os("AKY_VERIFY_CACHE").is_some_and(|v| v != "0" && !v.is_empty());
            MODE.store(if on { 2 } else { 1 }, Ordering::Relaxed);
            on
        }
        m => m == 2,
    }
}

/// Turns cache verification on or off for the whole process, overriding
/// `AKY_VERIFY_CACHE`.
pub fn set_verify_cache(on: bool) {
    MODE.store(if on { 2 } else { 1 }, Ordering::Relaxed);
}

/// What verification remembers about the cache it guards.
#[derive(Copy, Clone, Default, Debug)]
pub(crate) struct VerifyMark {
    /// `GameState::version` when the cache was filled.
    filled_version: u64,
    /// The length of the event log then.
    filled_log: usize,
    /// `GameState::version` at the last check that passed.
    verified_version: u64,
    /// Lookups since the cache was filled.
    hits: u32,
}

thread_local! {
    /// Whether a check is running on this thread: the fresh values it
    /// works out ask for characteristics themselves.
    static CHECKING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// One lookup in this many is checked even though the state's `version`
/// has not moved since the last check, to catch a change that bumped
/// nothing at all.
const SAME_VERSION_SAMPLE: u32 = 64;

impl GameState {
    /// With verification on: makes the characteristics cache current (under
    /// its verification key) and checks it against a fresh layer pass,
    /// once for each `version` of the state it is read at and for a sample
    /// of the other reads.
    ///
    /// # Panics
    /// With a report of the first difference, if the cache is stale.
    #[cold]
    #[inline(never)]
    pub(crate) fn verified_cache(&self) {
        let key = self.cversion | VERIFY_KEY;
        let current = matches!(&*self.cache.0.borrow(), Some((v, _)) if *v == key)
            && (self.top_static_sources == 0 || self.cache.2.get() == self.top_key());
        if !current {
            let (derived, board_only) = crate::layers::compute_battlefield_noting(self);
            self.cache.7.set(board_only);
            *self.cache.0.borrow_mut() = Some((key, derived));
            if self.top_static_sources > 0 {
                self.cache.2.set(self.top_key());
            }
            self.cache.6.set(VerifyMark {
                filled_version: self.version,
                filled_log: self.log.len(),
                verified_version: self.version,
                hits: 0,
            });
            self.check_side_caches();
            return;
        }
        let mut mark = self.cache.6.get();
        mark.hits = mark.hits.wrapping_add(1);
        let due =
            mark.verified_version != self.version || mark.hits.is_multiple_of(SAME_VERSION_SAMPLE);
        // A pass under way (an entering permanent's, a card's off the
        // battlefield) may read the cache; a check would start another.
        if !due || crate::layers::in_pass() || CHECKING.with(std::cell::Cell::get) {
            self.cache.6.set(mark);
            return;
        }
        mark.verified_version = self.version;
        self.cache.6.set(mark);
        let fresh = crate::layers::compute_battlefield(self);
        if let Some(report) = self.cache_difference(&fresh) {
            panic!("{report}");
        }
        self.check_side_caches();
    }

    /// The first difference between the cached characteristics and
    /// `fresh`, described; `None` if they agree on every permanent.
    fn cache_difference(&self, fresh: &Derived) -> Option<String> {
        let cache = self.cache.0.borrow();
        let (_, cached) = cache.as_ref()?;
        let mut first: Option<(ObjId, Option<Characteristics>, Option<Characteristics>)> = None;
        let mut differing = 0usize;
        for id in &self.battlefield {
            let obj = &self.objects[*id];
            let was = match cached {
                Derived::Printed => Some(self.printed(obj.def)),
                Derived::Battlefield(map) => map.get(id).copied(),
            };
            let now = match fresh {
                Derived::Printed => Some(self.base_characteristics(obj)),
                Derived::Battlefield(map) => map.get(id).copied(),
            };
            if was != now {
                differing += 1;
                first.get_or_insert((*id, was, now));
            }
        }
        let (id, was, now) = first?;
        let obj = &self.objects[id];
        let mut out = String::from("characteristics cache differs from a fresh layer pass\n");
        let _ = writeln!(
            out,
            "  object: {} ({id:?}), controlled by {}",
            self.obj_name(obj),
            obj.controller
        );
        match (was, now) {
            (Some(w), Some(n)) => {
                for (name, a, b) in characteristic_fields(&w, &n) {
                    if a != b {
                        let _ = writeln!(out, "  {name}: cached {a}, fresh {b}");
                    }
                }
            }
            (w, n) => {
                let _ = writeln!(out, "  cached {w:?}, fresh {n:?}");
            }
        }
        if differing > 1 {
            let _ = writeln!(out, "  ({differing} permanents differ; this is the first)");
        }
        out.push_str(&self.since_filled());
        Some(out)
    }

    /// For a report: when the cache was filled, where the game is now, and
    /// the events between, one of which should have invalidated it.
    fn since_filled(&self) -> String {
        let mark = self.cache.6.get();
        let mut out = String::new();
        let _ = writeln!(
            out,
            "  cache filled at version {}, read at version {} (cversion {}), turn {}, {:?}",
            mark.filled_version, self.version, self.cversion, self.turn_number, self.step
        );
        if !self.logging {
            out.push_str("  the event log is off: run with logging for the events between\n");
        } else if let Some(events) = self.log.get(mark.filled_log..) {
            out.push_str(
                "  events since the cache was filled (one changed a characteristic without a cbump):\n",
            );
            if events.is_empty() {
                out.push_str("    none: a change that emits no event\n");
            }
            for e in events {
                let _ = writeln!(out, "    {e:?}");
            }
        }
        out
    }

    /// The other caches keyed on `cversion`, each against a fresh answer.
    fn check_side_caches(&self) {
        if crate::layers::in_pass() || CHECKING.with(|c| c.replace(true)) {
            return;
        }
        let report = self
            .player_statics_difference()
            .or_else(|| self.cda_difference())
            .or_else(|| self.mana_cache_difference());
        CHECKING.with(|c| c.set(false));
        if let Some(mut report) = report {
            report.push_str(&self.since_filled());
            panic!("{report}");
        }
    }

    fn player_statics_difference(&self) -> Option<String> {
        let cached = self.cache.4.borrow();
        if cached.0 != self.cversion + 1 {
            return None;
        }
        let fresh = self.player_static_ids_fresh();
        (cached.1 != fresh).then(|| {
            format!(
                "player-static sources cache differs from a fresh scan\n  cached {:?}\n  fresh {fresh:?}\n",
                cached.1
            )
        })
    }

    fn cda_difference(&self) -> Option<String> {
        let cached = self.cache.5.borrow().clone();
        for (version, id, p, t) in cached {
            let Some(obj) = self.objects.get(id) else {
                continue;
            };
            if version != self.version || obj.zone == super::Zone::Battlefield {
                continue;
            }
            let fresh = crate::layers::off_battlefield_pt(self, id, obj.controller);
            if fresh != Some((p, t)) {
                return Some(format!(
                    "off-battlefield power and toughness cache differs from a fresh pass\n  object: {} ({id:?})\n  cached {p}/{t}, fresh {fresh:?}\n",
                    self.obj_name(obj)
                ));
            }
        }
        None
    }
}

/// The characteristics of `a` and `b` by name, as text, pairwise.
fn characteristic_fields(
    a: &Characteristics,
    b: &Characteristics,
) -> [(&'static str, String, String); 10] {
    let d = |x: &dyn std::fmt::Debug| format!("{x:?}");
    [
        ("definition", d(&a.def), d(&b.def)),
        ("colors", d(&a.colors), d(&b.colors)),
        ("supertypes", d(&a.supertypes), d(&b.supertypes)),
        ("types", d(&a.types), d(&b.types)),
        ("subtypes", d(&a.subtypes), d(&b.subtypes)),
        ("power", d(&a.power), d(&b.power)),
        ("toughness", d(&a.toughness), d(&b.toughness)),
        ("keywords", d(&a.keywords), d(&b.keywords)),
        ("abilities", d(&a.abilities), d(&b.abilities)),
        ("name", d(&a.name), d(&b.name)),
    ]
}
