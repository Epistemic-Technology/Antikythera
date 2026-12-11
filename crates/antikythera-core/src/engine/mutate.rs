//! Mutate (CR 702.140) and merged permanents (CR 730).
//!
//! A mutating creature spell whose target is still legal as it resolves
//! doesn't enter the battlefield: it merges with the target, over or
//! under it, and the permanent stays the same object (CR 730.2c). The
//! permanent's own card is the topmost component; the components under
//! it are objects held out of every zone (`Zone::PhasedOut`, with no
//! `phased_out` entry, so nothing sees them) and listed, top first, in
//! the permanent's `GameState::merged` entry, whose definitions give it
//! their abilities as copiable values (CR 702.140e, 730.2a; see
//! `GameState::base_characteristics`). As it leaves the battlefield they
//! go where it goes (CR 730.3, `move_object_now`). A copy of it copies
//! those abilities too (an entry with no components).
//!
//! The entry's components' flags are counted in the board's source
//! counts while its permanent is on the battlefield (`Merged::counted`),
//! and `grants_exist` holds while any entry does, so an ability from
//! under the top card is seen wherever a granted one would be.

use smallvec::SmallVec;

use crate::card::{DefFlags, KeywordAction};
use crate::decision::{Choice, DecisionKind};
use crate::event::Event;
use crate::ids::ObjId;
use crate::state::{AltCast, CastInfo, GameState, Merged, OBJ_MERGED, Target, Zone};

impl GameState {
    /// CR 702.140b-c: a resolving mutating creature spell (`spell`'s
    /// definition is its card's `mutate_face`) whose target is legal
    /// merges with it, its controller choosing over or under; returns
    /// whether it did. With an illegal target it stops being a mutating
    /// spell (its definition is its card's again) and resolves as the
    /// creature spell it is: the caller goes on.
    pub(super) fn resolve_mutating(&mut self, spell: ObjId) -> bool {
        let o = &self.objects[spell];
        let card = o.card;
        let controller = o.controller;
        let spec = self.pool.get(o.def).cast_targets().first().copied();
        let target = o.targets.first().copied();
        let legal = match (spec, target) {
            (Some(s), Some(t)) => self.is_legal_target_for(controller, s, t, Some(spell)),
            _ => false,
        };
        self.objects[spell].def = card;
        self.cbump();
        let (true, Some(Target::Object(perm))) = (legal, target) else {
            return false;
        };
        self.emit(Event::Resolve { spell, def: card });
        let on_top = self.choose_mid(
            controller,
            DecisionKind::TopOrBottom { def: card },
            vec![Choice::Accept, Choice::Decline],
        ) == 0;
        self.merge_onto(spell, perm, on_top);
        true
    }

    /// CR 730.2: `spell` (a card or copy leaving the stack) merges with
    /// the permanent `perm`, over it (`on_top`) or under it. It enters no
    /// zone and the permanent hasn't just entered the battlefield (CR
    /// 730.2b); then "whenever this creature mutates" triggers (CR
    /// 702.140d).
    fn merge_onto(&mut self, spell: ObjId, perm: ObjId, on_top: bool) {
        self.remove_from_zone_list(spell);
        {
            let s = &mut self.objects[spell];
            s.zone = Zone::PhasedOut;
            s.def = s.card;
            s.except = None;
            s.targets.clear();
            s.alt = AltCast::None;
            s.cast = CastInfo::default();
        }
        let i = match self.merged.iter().position(|m| m.perm == perm) {
            Some(i) => i,
            None => {
                self.merged.push(Merged {
                    perm,
                    cards: SmallVec::new(),
                    defs: SmallVec::new(),
                    top: self.objects[perm].def,
                    mutations: 0,
                    flags: DefFlags::default(),
                    counted: false,
                });
                self.merged.len() - 1
            }
        };
        self.count_merged(i, false);
        if on_top {
            // The spell's card becomes the permanent's own (the topmost
            // component, CR 730.2a); what was is now a component under it.
            let (flags, legend) = {
                let o = &self.objects[perm];
                (self.flags_of(o), self.legend_of(o))
            };
            self.count_sources(flags, legend, false);
            let (pc, pd, px, ps, pk) = {
                let o = &self.objects[perm];
                (o.card, o.def, o.except, o.sized, o.kind)
            };
            // CR 730.2e: a face-down permanent with a face-up component
            // on top is face up.
            if self.pool.is_face_down(pd) {
                self.face_down_count = self.face_down_count.saturating_sub(1);
            }
            let (sc, sk) = {
                let s = &self.objects[spell];
                (s.card, s.kind)
            };
            {
                let p = &mut self.objects[perm];
                p.card = sc;
                p.def = sc;
                p.except = None;
                p.sized = 0;
                p.kind = sk;
            }
            {
                let s = &mut self.objects[spell];
                s.card = pc;
                s.def = pd;
                s.except = px;
                s.sized = ps;
                s.kind = pk;
            }
            let (flags, legend) = {
                let o = &self.objects[perm];
                (self.flags_of(o), self.legend_of(o))
            };
            self.count_sources(flags, legend, true);
            self.merged[i].cards.insert(0, spell);
        } else {
            self.merged[i].cards.push(spell);
        }
        let defs: SmallVec<[crate::card::CardRef; 3]> = self.merged[i]
            .cards
            .iter()
            .filter_map(|c| self.objects.get(*c).map(|o| o.def))
            .collect();
        let flags = defs.iter().fold(DefFlags::default(), |f, d| {
            f.union(self.pool.get(*d).flags())
        });
        let top = self.objects[perm].def;
        let m = &mut self.merged[i];
        m.defs = defs;
        m.flags = flags;
        m.top = top;
        m.mutations = m.mutations.saturating_add(1);
        let n = u32::from(m.mutations);
        self.objects[perm].marks |= OBJ_MERGED;
        self.count_merged(i, true);
        self.cbump();
        let player = self.objects[perm].controller;
        self.emit(Event::Acted {
            player,
            obj: Some(perm),
            action: KeywordAction::Mutates,
            n,
        });
    }

    /// Count (`add`) or uncount the flags of entry `i`'s components in
    /// the board's source counts: counted only while its permanent is on
    /// the battlefield.
    fn count_merged(&mut self, i: usize, add: bool) {
        let m = &self.merged[i];
        if add {
            if m.counted
                || !self
                    .objects
                    .get(m.perm)
                    .is_some_and(|o| o.zone == Zone::Battlefield)
            {
                return;
            }
            let flags = m.flags;
            self.merged[i].counted = true;
            self.count_sources(flags, false, true);
        } else if m.counted {
            let flags = m.flags;
            self.merged[i].counted = false;
            self.count_sources(flags, false, false);
        }
    }

    /// The object `old` became `new`, moving from `from` to `to`: a merged
    /// permanent leaving the battlefield loses its entry and returns its
    /// components (the caller moves them where it went, CR 730.3); a copy
    /// of one entering the battlefield keeps its entry, now for `new`; any
    /// other entry for `old` ends.
    pub(super) fn merged_zone_change(
        &mut self,
        old: ObjId,
        new: ObjId,
        from: Zone,
        to: Zone,
    ) -> SmallVec<[ObjId; 3]> {
        let Some(i) = self.merged.iter().position(|m| m.perm == old) else {
            return SmallVec::new();
        };
        if from != Zone::Battlefield && to == Zone::Battlefield && self.merged[i].cards.is_empty() {
            self.merged[i].perm = new;
            self.objects[new].marks |= OBJ_MERGED;
            self.count_merged(i, true);
            self.cbump();
            return SmallVec::new();
        }
        self.count_merged(i, false);
        let m = self.merged.swap_remove(i);
        self.cbump();
        m.cards
    }

    /// CR 707.2, 730.2a: `to` became (or is becoming) a copy of `of`; a
    /// merged permanent's abilities from under its top card are copiable
    /// values, so `to` has them too. Anything `to` had from an earlier
    /// copy ends (its components, if it is itself merged, stay).
    pub(super) fn inherit_merged(&mut self, of: ObjId, to: ObjId) {
        if self.merged.is_empty() || of == to {
            return;
        }
        let src = self.merged.iter().find(|m| {
            m.perm == of
                && self
                    .objects
                    .get(of)
                    .is_some_and(|o| o.def == m.top && o.marks & OBJ_MERGED != 0)
        });
        let Some((defs, flags)) = src.map(|m| (m.defs.clone(), m.flags)) else {
            return;
        };
        let Some(top) = self.objects.get(to).map(|o| o.def) else {
            return;
        };
        let i = match self.merged.iter().position(|m| m.perm == to) {
            Some(i) => {
                self.count_merged(i, false);
                i
            }
            None => {
                self.merged.push(Merged {
                    perm: to,
                    cards: SmallVec::new(),
                    defs: SmallVec::new(),
                    top,
                    mutations: 0,
                    flags: DefFlags::default(),
                    counted: false,
                });
                self.merged.len() - 1
            }
        };
        let m = &mut self.merged[i];
        m.defs = defs;
        m.flags = flags;
        m.top = top;
        let on_battlefield = self
            .objects
            .get(to)
            .is_some_and(|o| o.zone == Zone::Battlefield);
        if on_battlefield {
            self.objects[to].marks |= OBJ_MERGED;
            self.count_merged(i, true);
        }
        self.cbump();
    }
}
