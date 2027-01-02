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
//! The permanent's flags include its components' (`GameState::flags_of`),
//! so the board's source counts see them, and `grants_exist` holds while
//! any entry does, so an ability from under the top card is seen
//! wherever a granted one would be.

use smallvec::SmallVec;

use crate::card::{AbilityId, AbilitySet, CardRef, DefFlags, KeywordAction, Modification};
use crate::decision::{Choice, DecisionKind};
use crate::event::Event;
use crate::ids::ObjId;
use crate::state::{
    Affected, AltCast, CastInfo, ContinuousEffect, Copiable, Duration, GameState, Merged,
    OBJ_MERGED, Target, TokenSize, Zone,
};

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
        // CR 707.10f, 730.2: a copy of a mutating spell merges as a token
        // component, which ceases to exist once the merged permanent
        // leaves the battlefield (CR 704.5d).
        if self.objects[spell].cast.copy() {
            self.objects[spell].kind = crate::state::ObjKind::Token;
        }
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
        // The board counts follow the permanent's flags, which include its
        // components' (`GameState::flags_of`): out before, in after.
        self.count_permanent(perm, false);
        self.remove_from_zone_list(spell);
        {
            let s = &mut self.objects[spell];
            s.zone = Zone::PhasedOut;
            s.except = None;
            s.targets.clear();
            s.alt = AltCast::None;
            s.cast = CastInfo::default();
        }
        // CR 730.2h: a flip card has its other half's characteristics if
        // the permanent it merges with is flipped.
        self.objects[spell].def = self.shown_half(perm, self.objects[spell].card);
        let top = self.objects[perm].def;
        let i = self.merged_entry(perm, top);
        // A copy effect has given the permanent other values since it last
        // merged: those of the cards under it aren't part of them (CR
        // 613.2a).
        if self.merged[i].top != top {
            self.merged[i].masked = self.merged[i].cards.iter().copied().collect();
            self.merged[i].copied.clear();
        }
        if on_top {
            // The spell's card becomes the permanent's own (the topmost
            // component, CR 730.2a); what was is now a component under it.
            let (pc, pd, px, ps, pk) = {
                let o = &self.objects[perm];
                (o.card, o.def, o.except, o.sized, o.kind)
            };
            // CR 730.2e: a face-down permanent with a face-up component
            // on top is face up.
            if self.pool.is_face_down(pd) {
                self.face_down_count = self.face_down_count.saturating_sub(1);
            }
            let (sc, sd, sk) = {
                let s = &self.objects[spell];
                (s.card, s.def, s.kind)
            };
            {
                let p = &mut self.objects[perm];
                p.card = sc;
                p.def = sd;
                p.except = None;
                p.sized = TokenSize::PRINTED;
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
            self.face_status_below(perm, spell);
            // A copy effect that ends will end for the card that is now
            // under the top one. (One that lasts while something is attached
            // to the permanent stays noted for the permanent.)
            for copy in &mut self.temp_copies {
                if copy.obj == perm && copy.linked.is_none() {
                    copy.obj = spell;
                }
            }
            self.merged[i].cards.insert(0, spell);
        } else {
            self.merged[i].cards.push(spell);
        }
        self.read_components(i);
        let top = self.objects[perm].def;
        let m = &mut self.merged[i];
        m.top = top;
        m.mutations = m.mutations.saturating_add(1);
        let n = u32::from(m.mutations);
        self.join_abilities(i);
        self.objects[perm].marks |= OBJ_MERGED;
        self.count_permanent(perm, true);
        self.cbump();
        self.carry_spell_effects(spell, perm);
        let player = self.objects[perm].controller;
        self.emit(Event::Acted {
            player,
            obj: Some(perm),
            action: KeywordAction::Mutates,
            n,
        });
    }

    /// The definitions and flags of entry `i`'s components, as they are now.
    fn read_components(&mut self, i: usize) {
        let m = &self.merged[i];
        let (defs, excepts) = m
            .cards
            .iter()
            .filter(|c| !m.masked.contains(c))
            .filter_map(|c| self.objects.get(*c).map(|o| (o.def, o.except)))
            .chain(m.copied.iter().copied())
            .unzip();
        self.set_components(i, defs, excepts);
    }

    /// A copy effect on `id`, which had the definition `shown` by it, has
    /// ended: a merged permanent has the abilities of the cards under its
    /// top one with the values it has now, and none the effect gave it from
    /// under another's top card. `id` may be one of the cards under.
    pub(super) fn merged_copy_ended(&mut self, id: ObjId, shown: CardRef) {
        let Some(i) = self
            .merged
            .iter()
            .position(|m| m.perm == id || m.cards.contains(&id))
        else {
            return;
        };
        let perm = self.merged[i].perm;
        if perm == id {
            if self.merged[i].top != shown {
                return;
            }
            self.merged[i].top = self.objects[id].def;
        }
        self.count_permanent(perm, false);
        if perm == id {
            self.merged[i].copied.clear();
            self.merged[i].masked.clear();
        }
        self.read_components(i);
        self.join_abilities(i);
        self.count_permanent(perm, true);
        self.cbump();
    }

    /// Entry `i` has the abilities of `defs`, with the copy exceptions
    /// `excepts` (one for each).
    fn set_components(
        &mut self,
        i: usize,
        defs: SmallVec<[CardRef; 3]>,
        excepts: SmallVec<[Option<CardRef>; 3]>,
    ) {
        let flags = defs.iter().fold(DefFlags::default(), |f, d| {
            f.union(self.pool.get(*d).flags())
        });
        let flags = excepts
            .iter()
            .flat_map(|x| self.excepts(*x))
            .fold(flags, |f, x| f.union(self.pool.get(x).except_flags));
        let m = &mut self.merged[i];
        m.defs = defs;
        m.excepts = excepts;
        m.flags = flags;
    }

    /// CR 730.2f: the merged permanent `id` is turned face down, and each
    /// component under its top one with it. Within a change to its flags'
    /// count, as the next two.
    pub(super) fn turn_components_down(&mut self, id: ObjId) {
        let Some(i) = self.components_of(id) else {
            return;
        };
        let down = self.pool.face_down(false);
        for c in self.merged[i].cards.clone() {
            let Some(o) = self.objects.get(c) else {
                continue;
            };
            if self.pool.is_face_down(o.def) {
                continue;
            }
            // What it is face up, if not simply its card (CR 708.10).
            let def = self.pool.unchanged_text(o.def);
            let under = Copiable {
                def: self.pool.flip_card(def).unwrap_or(def),
                except: o.except,
                sized: o.sized,
            };
            if under != self.face_up_values(c) {
                self.face_status_mut(c).under = Some(under);
            }
            let o = &mut self.objects[c];
            o.def = down;
            o.except = None;
            o.sized = TokenSize::PRINTED;
        }
        self.read_components(i);
        self.join_abilities(i);
    }

    /// CR 730.2f: the merged permanent `id` is turned face up, as `top`,
    /// and each face-down component under its top one with it.
    pub(super) fn turn_components_up(&mut self, id: ObjId, top: CardRef) {
        let Some(i) = self.components_of(id) else {
            return;
        };
        for c in self.merged[i].cards.clone() {
            if !self
                .objects
                .get(c)
                .is_some_and(|o| self.pool.is_face_down(o.def))
            {
                continue;
            }
            let up = self.face_up_values(c);
            let def = self.staged(self.shown_half(id, up.def), id);
            if let Some(s) = self.face_statuses.iter_mut().find(|s| s.obj == c) {
                s.under = None;
            }
            let o = &mut self.objects[c];
            o.def = def;
            o.except = up.except;
            o.sized = up.sized;
        }
        self.read_components(i);
        if self.pool.is_face_down(self.merged[i].top) {
            self.merged[i].top = top;
        }
        self.join_abilities(i);
    }

    /// CR 730.2h: the merged permanent `id` (or a copy of one) has just
    /// been flipped: each flip card in it has its other half's
    /// characteristics.
    pub(super) fn flip_components(&mut self, id: ObjId) {
        let Some(i) = self.merged.iter().position(|m| m.perm == id) else {
            return;
        };
        self.count_permanent(id, false);
        self.merged[i].top = self.shown_half(id, self.merged[i].top);
        for c in self.merged[i].cards.clone() {
            if let Some(def) = self.objects.get(c).map(|o| self.shown_half(id, o.def)) {
                self.objects[c].def = def;
            }
        }
        let defs = self.merged[i]
            .defs
            .iter()
            .map(|d| self.shown_half(id, *d))
            .collect();
        let excepts = self.merged[i].excepts.clone();
        self.set_components(i, defs, excepts);
        for k in 0..self.merged[i].copied.len() {
            let def = self.shown_half(id, self.merged[i].copied[k].0);
            self.merged[i].copied[k].0 = def;
        }
        self.join_abilities(i);
        self.count_permanent(id, true);
        self.cbump();
    }

    /// The index of `id`'s entry in `GameState::merged`, if it has
    /// components (a copy of a merged permanent has none).
    fn components_of(&self, id: ObjId) -> Option<usize> {
        self.merged
            .iter()
            .position(|m| m.perm == id && !m.cards.is_empty())
    }

    /// The definition by which the face-down permanent `id` would have a
    /// morph or disguise ability face up (CR 702.37e, 702.168d): its own,
    /// or that of a component under its top one (CR 702.140e).
    pub(super) fn face_up_morph(&self, id: ObjId) -> Option<CardRef> {
        let up = self.face_up_def(id);
        let morph = |d: &CardRef| self.pool.get(*d).morph.is_some();
        if morph(&up) {
            return Some(up);
        }
        let m = self
            .merged
            .iter()
            .find(|m| m.perm == id && (m.top == up || self.pool.is_face_down(m.top)))?;
        if m.cards.is_empty() {
            return m.defs.iter().copied().find(morph);
        }
        m.cards
            .iter()
            .filter_map(|c| {
                let def = self.objects.get(*c)?.def;
                Some(if self.pool.is_face_down(def) {
                    self.face_up_def(*c)
                } else {
                    def
                })
            })
            .find(morph)
    }

    /// Whether each card of the permanent `id` is a permanent card: a
    /// face-down one with an instant or sorcery card in it can't be turned
    /// face up (CR 701.40g, 730.2g).
    pub(super) fn all_permanent_cards(&self, id: ObjId) -> bool {
        let under = self.components_of(id).map(|i| &self.merged[i].cards);
        std::iter::once(&id)
            .chain(under.into_iter().flatten())
            .all(|c| {
                self.objects
                    .get(*c)
                    .is_none_or(|o| self.pool.get(o.card).is_permanent_card())
            })
    }

    /// `def` as the permanent `id` has it: of a Class, that of its level,
    /// of a Case, whether it is solved (`GameState::designated`).
    pub(super) fn staged(&self, def: CardRef, id: ObjId) -> CardRef {
        let d = self.pool.get(def);
        let Some(last) = d.stages.len().checked_sub(1) else {
            return def;
        };
        let case = d.subtypes.iter().any(|s| s == "Case");
        d.stages[usize::from(self.stage_of(id, case)).min(last)]
    }

    fn stage_of(&self, id: ObjId, case: bool) -> u8 {
        self.designated
            .iter()
            .find(|d| d.0 == id && d.1 == case)
            .map_or(0, |d| d.2)
    }

    /// The permanent `id` gains a level or becomes solved (`case`; CR
    /// 716.2a, 719.3a), if it is at an earlier stage: it stays the same
    /// object, and whatever Class or Case it is, or has merged with or is
    /// a copy of for a while, is at that stage from now on. It has the
    /// designation though it is neither by now (CR 716.2b, 719.3b).
    pub(super) fn become_stage(&mut self, id: ObjId, stage: u8, case: bool) {
        if self
            .objects
            .get(id)
            .is_none_or(|o| o.zone != Zone::Battlefield)
            || self.stage_of(id, case) >= stage
        {
            return;
        }
        self.count_permanent(id, false);
        self.designated.retain(|d| (d.0, d.1) != (id, case));
        self.designated.push((id, case, stage));
        let was = self.objects[id].def;
        let now = self.staged(was, id);
        self.objects[id].def = now;
        self.carry_uses(id, was, now);
        if let Some(i) = self.merged.iter().position(|m| m.perm == id) {
            for c in self.merged[i].cards.clone() {
                if let Some(def) = self.objects.get(c).map(|o| o.def) {
                    self.objects[c].def = self.staged(def, id);
                }
            }
            let old = self.merged[i].defs.clone();
            let defs: SmallVec<[_; 3]> = old.iter().map(|d| self.staged(*d, id)).collect();
            for (from, to) in old.iter().zip(&defs) {
                self.carry_uses(id, *from, *to);
            }
            let excepts = self.merged[i].excepts.clone();
            self.set_components(i, defs, excepts);
            for k in 0..self.merged[i].copied.len() {
                let def = self.staged(self.merged[i].copied[k].0, id);
                self.merged[i].copied[k].0 = def;
            }
            self.merged[i].top = self.staged(self.merged[i].top, id);
            self.join_abilities(i);
        }
        self.count_permanent(id, true);
        self.cbump();
        self.emit(Event::StageChanged { obj: id, stage });
    }

    /// The Class or Case `id` had the definition `from` and has `to`,
    /// another stage of the same card: the abilities it has at both are
    /// the same ones, so what was used of them ("This ability triggers
    /// only once each turn.") stays used.
    pub(super) fn carry_uses(&mut self, id: ObjId, from: CardRef, to: CardRef) {
        if from == to {
            return;
        }
        let pool = std::sync::Arc::clone(&self.pool);
        let (old, new) = (&pool.get(from).ability_ids, &pool.get(to).ability_ids);
        // The abilities before the next level's come first, in one order.
        let same: SmallVec<[(AbilityId, AbilityId); 4]> = old
            .iter()
            .copied()
            .zip(new.iter().copied())
            .filter(|(a, b)| pool.ability(*a) == pool.ability(*b))
            .collect();
        let carry = |obj: ObjId, a: &mut AbilityId| {
            if obj == id
                && let Some((_, b)) = same.iter().find(|(x, _)| x == a)
            {
                *a = *b;
            }
        };
        self.activated_once
            .iter_mut()
            .for_each(|x| carry(x.0, &mut x.1));
        self.activated_ever
            .iter_mut()
            .for_each(|x| carry(x.0, &mut x.1));
        self.borrowed_uses
            .iter_mut()
            .for_each(|x| carry(x.by, &mut x.ability));
        self.limited_this_turn
            .iter_mut()
            .for_each(|x| carry(x.0, &mut x.1));
        self.done_this_turn
            .iter_mut()
            .for_each(|x| carry(x.0, &mut x.1));
        self.resolved_this_turn
            .iter_mut()
            .for_each(|x| carry(x.0, &mut x.1));
        self.grave_types_used
            .iter_mut()
            .for_each(|x| carry(x.0, &mut x.1));
        self.modes_chosen
            .iter_mut()
            .for_each(|x| carry(x.0, &mut x.1));
    }

    /// Entry `i`'s abilities, from its definitions.
    fn join_abilities(&mut self, i: usize) {
        let m = &self.merged[i];
        let given = m.excepts.iter().flat_map(|x| self.excepts(*x));
        let all: AbilitySet = std::iter::once(&m.top)
            .chain(&m.defs)
            .flat_map(|d| self.pool.get(*d).ability_ids.iter().copied())
            .chain(given.flat_map(|x| self.pool.get(x).except_ability_ids.iter().copied()))
            .collect();
        self.merged[i].abilities = all;
    }

    /// CR 702.140f: an effect that modifies the mutating creature spell
    /// modifies the permanent it merged with: its color (Purelace), the
    /// keywords and abilities it was given (Generator Servant's haste), a
    /// type the permission it was cast by adds (The Tomb of Aclazotz).
    fn carry_spell_effects(&mut self, spell: ObjId, perm: ObjId) {
        if !self.spell_colors.is_empty() {
            self.apply_spell_colors(spell, perm);
        }
        if !self.spell_grants.is_empty() {
            self.apply_spell_grants(spell, perm);
        }
        let added = self
            .grave_cast_spells
            .iter()
            .find(|(s, _)| *s == spell)
            .and_then(|(_, r)| r.subtype);
        if let Some(t) = added {
            let timestamp = self.tick();
            self.effects.push(ContinuousEffect {
                source: Some(perm),
                controller: self.objects[perm].controller,
                timestamp,
                duration: Duration::Permanent,
                affected: Affected::Objects(smallvec::smallvec![perm]),
                parts: smallvec::smallvec![Modification::AddSubtype(t)],
            });
            self.cbump();
        }
    }

    /// CR 730.2i: the double-faced components under the merged permanent
    /// `id`'s top one that can transform, each with its other face.
    pub(super) fn components_turning(&self, id: ObjId) -> SmallVec<[(ObjId, CardRef); 1]> {
        self.merged
            .iter()
            .find(|m| m.perm == id)
            .map(|m| {
                m.cards
                    .iter()
                    .filter_map(|c| {
                        self.objects.get(*c)?;
                        Some((*c, self.turns_to(*c)?))
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The permanent `id`'s top component turns to `top`, if it does, and
    /// those under it to the faces `under` gives (CR 730.2i): it keeps the
    /// abilities of the components under its top one (CR 702.140e).
    pub(super) fn turn_faces(
        &mut self,
        id: ObjId,
        top: Option<CardRef>,
        under: &[(ObjId, CardRef)],
    ) {
        self.count_permanent(id, false);
        let was = self.own_face(id);
        if let Some(top) = top {
            self.turn_component(id, top);
        }
        for (c, face) in under {
            self.turn_component(*c, *face);
        }
        if let Some(i) = self.merged.iter().position(|m| m.perm == id) {
            if !under.is_empty() {
                self.read_components(i);
            }
            if let Some(top) = top
                && self.merged[i].top == was
            {
                self.merged[i].top = top;
            }
            self.join_abilities(i);
        }
        self.count_permanent(id, true);
    }

    /// `id`, a permanent or a component of one, has `face` of its own card
    /// up: under a copy effect it doesn't show (CR 712.9).
    fn turn_component(&mut self, id: ObjId, face: CardRef) {
        if self.is_copy(id) {
            let s = self.face_status_mut(id);
            s.back_up = !s.back_up;
        } else {
            self.objects[id].def = face;
        }
    }

    /// The permanent `perm`'s top card is now a component under it, the
    /// object `below`: what was noted of that card's faces goes with it.
    /// That it is flipped or has turned over stays the permanent's.
    fn face_status_below(&mut self, perm: ObjId, below: ObjId) {
        let Some(was) = self.face_status(perm).copied() else {
            return;
        };
        let s = self.face_status_mut(perm);
        s.copy = false;
        s.back_up = false;
        s.single = false;
        s.under = None;
        let s = self.face_status_mut(below);
        s.copy = was.copy;
        s.back_up = was.back_up;
        s.single = was.single;
        s.under = was.under;
    }

    /// The index of `id`'s entry in `GameState::merged`, made (with no
    /// components, for definition `top`) if it has none.
    fn merged_entry(&mut self, id: ObjId, top: CardRef) -> usize {
        if let Some(i) = self.merged.iter().position(|m| m.perm == id) {
            return i;
        }
        self.merged.push(Merged {
            perm: id,
            cards: SmallVec::new(),
            defs: SmallVec::new(),
            excepts: SmallVec::new(),
            abilities: AbilitySet::default(),
            top,
            mutations: 0,
            flags: DefFlags::default(),
            copied: SmallVec::new(),
            masked: SmallVec::new(),
        });
        self.merged.len() - 1
    }

    /// Count (`add`) or uncount `id`'s flags in the board's source counts,
    /// if it is on the battlefield: around a change to what it merges.
    fn count_permanent(&mut self, id: ObjId, add: bool) {
        let Some(o) = self.objects.get(id) else {
            return;
        };
        if o.zone != Zone::Battlefield {
            return;
        }
        let (flags, legend) = (self.flags_of(o), self.legend_of(o));
        self.count_sources(flags, legend, add);
    }

    /// A copy of a merged permanent entering the battlefield as `new`
    /// (from `old`, CR 400.7) keeps its entry, now for `new`: called as
    /// `new` is made, before the board counts take it in.
    pub(super) fn merged_entering(&mut self, old: ObjId, new: ObjId) {
        if let Some(m) = self
            .merged
            .iter_mut()
            .find(|m| m.perm == old && m.cards.is_empty())
        {
            m.perm = new;
            self.objects[new].marks |= OBJ_MERGED;
            self.cbump();
        }
    }

    /// The object `old` left its zone: a merged permanent leaving the
    /// battlefield loses its entry and returns its components (the caller
    /// moves them where it went, CR 730.3); any other entry for `old`
    /// ends. The board counts took its flags out with the object's own
    /// (`merged_flags`).
    pub(super) fn merged_zone_change(&mut self, old: ObjId) -> SmallVec<[ObjId; 3]> {
        let Some(i) = self.merged.iter().position(|m| m.perm == old) else {
            return SmallVec::new();
        };
        let m = self.merged.swap_remove(i);
        self.cbump();
        m.cards
    }

    /// CR 730.3: the objects the other components of a merged permanent
    /// became as it left the battlefield, for an effect that found `id`,
    /// the object its top card became, by following the permanent there
    /// ("return it to the battlefield", "until this leaves the
    /// battlefield"): those still in the zone `id` is in. None for an
    /// object the effect targets where it is now.
    pub(super) fn merged_siblings(&self, targets: &[Target], id: ObjId) -> SmallVec<[ObjId; 3]> {
        if self.merged_left.is_empty() || targets.contains(&Target::Object(id)) {
            return SmallVec::new();
        }
        let Some(zone) = self.objects.get(id).map(|o| o.zone) else {
            return SmallVec::new();
        };
        self.merged_left
            .iter()
            .find(|(top, _)| *top == id)
            .map(|(_, s)| {
                s.iter()
                    .copied()
                    .filter(|c| self.objects.get(*c).is_some_and(|o| o.zone == zone))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Each object in `ts` that was the top of a permanent of several cards,
    /// with the others (`merged_siblings`).
    pub(super) fn merged_parts(
        &self,
        targets: &[Target],
        ts: impl Iterator<Item = Target>,
    ) -> Vec<(ObjId, SmallVec<[ObjId; 3]>)> {
        if self.merged_left.is_empty() {
            return Vec::new();
        }
        ts.filter_map(|t| match t {
            Target::Object(id) => Some((id, self.merged_siblings(targets, id))),
            Target::Player(_) => None,
        })
        .filter(|(_, siblings)| !siblings.is_empty())
        .collect()
    }

    /// `top` and its `siblings` (`merged_siblings`), found where the
    /// permanent they were had gone, have been exiled from there: an effect
    /// that finds the one it was then finds the others in exile too (CR
    /// 712.21c). The object `top` became, if it is in exile.
    #[cold]
    pub(super) fn exiled_merged_cards(&mut self, top: ObjId, siblings: &[ObjId]) -> Option<ObjId> {
        let there = |id: &ObjId| {
            self.current_object(*id)
                .filter(|new| self.is_in(*new, Zone::Exile))
        };
        let new = there(&top)?;
        let others: SmallVec<[ObjId; 3]> = siblings.iter().filter_map(there).collect();
        if !others.is_empty() {
            self.merged_left.retain(|(t, _)| *t != top && *t != new);
            self.merged_left.push((new, others));
        }
        Some(new)
    }

    /// `ts` with the siblings of each object in it (`merged_siblings`).
    /// One that `ts` names itself ("exile all graveyards") isn't repeated.
    pub(super) fn with_merged_siblings(
        &self,
        targets: &[Target],
        ts: SmallVec<[Target; 2]>,
    ) -> SmallVec<[Target; 2]> {
        if self.merged_left.is_empty() {
            return ts;
        }
        let mut out: SmallVec<[Target; 2]> = SmallVec::new();
        for &t in &ts {
            out.push(t);
            if let Target::Object(id) = t {
                out.extend(
                    self.merged_siblings(targets, id)
                        .into_iter()
                        .map(Target::Object)
                        .filter(|s| !ts.contains(s)),
                );
            }
        }
        out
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
        let Some((defs, excepts)) = src.map(|m| (m.defs.clone(), m.excepts.clone())) else {
            return;
        };
        // Whether it is flipped isn't copied (CR 110.5a, 707.3), nor its
        // level (CR 716.2): `to` keeps its own.
        let defs: SmallVec<[CardRef; 3]> = defs
            .iter()
            .map(|d| self.shown_half(to, self.pool.flip_card(*d).unwrap_or(*d)))
            .map(|d| self.staged(d, to))
            .collect();
        // A face-down permanent has them once it is face up (CR 708.10).
        let Some(top) = self.objects.get(to).map(|o| {
            if self.pool.is_face_down(o.def) {
                self.face_up_def(to)
            } else {
                o.def
            }
        }) else {
            return;
        };
        self.count_permanent(to, false);
        let i = self.merged_entry(to, top);
        self.merged[i].copied = defs.iter().copied().zip(excepts.iter().copied()).collect();
        self.merged[i].masked = self.merged[i].cards.iter().copied().collect();
        self.set_components(i, defs, excepts);
        self.merged[i].top = top;
        self.join_abilities(i);
        if self
            .objects
            .get(to)
            .is_some_and(|o| o.zone == Zone::Battlefield)
        {
            self.objects[to].marks |= OBJ_MERGED;
        }
        self.count_permanent(to, true);
        self.cbump();
    }
}
