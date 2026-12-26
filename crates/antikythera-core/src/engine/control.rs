//! Control-changing effects (CR 613.1b, layer 2). Control is not a
//! characteristic: it lives in `GameObject::controller`, which the rest of
//! the engine reads directly. `sync_control` derives it from the owner plus
//! every control-changing effect in timestamp order, and is run whenever
//! such an effect can have started or stopped applying: when one is
//! created, when "until end of turn" effects end, and before state-based
//! actions are checked (so an Aura entering or leaving, or Humility
//! removing Control Magic's ability, takes effect before anyone gets
//! priority).

use smallvec::SmallVec;

use crate::card::{AbilityDef, Modification};
use crate::event::Event;
use crate::ids::{ObjId, PlayerId, Timestamp};
use crate::state::{Affected, GameState, Target, Zone};

/// One control-changing effect, as `sync_control` applies it.
struct ControlEffect {
    timestamp: Timestamp,
    /// What it applies to.
    targets: SmallVec<[ObjId; 2]>,
    who: Gains,
}

/// Who gains control.
#[derive(Clone, Copy)]
enum Gains {
    /// A resolved spell or ability's: settled as it was created.
    Player(PlayerId),
    /// A static ability's "you": the controller of the permanent it is on,
    /// which another control effect may decide.
    ControllerOf(ObjId),
}

impl Gains {
    /// The player, with permanents controlled as in `now`.
    fn player(self, now: &[(ObjId, PlayerId)]) -> Option<PlayerId> {
        match self {
            Gains::Player(p) => Some(p),
            Gains::ControllerOf(id) => now.iter().find(|(d, _)| *d == id).map(|(_, p)| *p),
        }
    }
}

/// The effect of `left` to apply next (CR 613.8b): the earliest that waits
/// for no other, those of a dependency loop not waiting for each other. An
/// effect whose "you" is the controller of a permanent depends on one that
/// would change that controller (CR 613.8a): Control Magic's on that of the
/// Confiscate enchanting it. `left` is in timestamp order and not empty.
fn next_control_effect(left: &[ControlEffect], now: &[(ObjId, PlayerId)]) -> usize {
    let depends = |a: usize, b: usize| {
        a != b
            && matches!(left[a].who, Gains::ControllerOf(src)
                if left[b].targets.contains(&src)
                    && left[b].who.player(now).is_some()
                    && left[b].who.player(now) != Gains::ControllerOf(src).player(now))
    };
    // What each waits for, directly or through others.
    let waits: Vec<Vec<usize>> = (0..left.len())
        .map(|a| {
            let mut found: Vec<usize> = Vec::new();
            let mut from = a;
            let mut next = 0;
            loop {
                for b in 0..left.len() {
                    if depends(from, b) && !found.contains(&b) {
                        found.push(b);
                    }
                }
                let Some(n) = found.get(next) else {
                    break found;
                };
                from = *n;
                next += 1;
            }
        })
        .collect();
    (0..left.len())
        .find(|a| waits[*a].iter().all(|b| waits[*b].contains(a)))
        .unwrap_or(0)
}

impl GameState {
    /// Bring every permanent's controller in line with the control-changing
    /// effects in force. Does nothing on boards without any.
    pub(crate) fn sync_control(&mut self) {
        self.sync_text();
        if self.control_sources == 0 && self.control_effects == 0 && !self.control_dirty {
            return;
        }
        self.sync_control_slow();
    }

    #[inline(never)]
    #[allow(clippy::too_many_lines)] // the effects, then each permanent
    fn sync_control_slow(&mut self) {
        self.control_dirty = false;
        debug_assert_eq!(
            self.control_sources as usize,
            self.battlefield
                .iter()
                .filter(|id| self.flags_of(&self.objects[**id]).has_control_static())
                .count(),
            "control source count out of sync with the battlefield"
        );
        let mut effects: Vec<ControlEffect> = Vec::new();
        for e in &self.effects {
            if !e.parts.contains(&Modification::Control) {
                continue;
            }
            // Spell effects lock their affected set when created (CR
            // 611.2c); a filter here would be a static ability's job.
            if let Affected::Objects(set) = &e.affected {
                effects.push(ControlEffect {
                    timestamp: e.timestamp,
                    targets: set.clone(),
                    who: Gains::Player(e.controller),
                });
            }
        }
        for id in &self.battlefield {
            let o = &self.objects[*id];
            if !self.flags_of(o).has_control_static() {
                continue;
            }
            // Read through current characteristics: an ability Humility
            // removed does not apply.
            let Some(c) = self.characteristics(*id) else {
                continue;
            };
            for a in &c.abilities {
                let AbilityDef::Static(sa) = self.pool.ability(*a) else {
                    continue;
                };
                if !sa.parts.contains(&Modification::Control) {
                    continue;
                }
                let targets: SmallVec<[ObjId; 2]> = if sa.affected.enchanted {
                    o.attached_to
                        .filter(|t| {
                            self.objects
                                .get(*t)
                                .is_some_and(|x| x.zone == Zone::Battlefield)
                        })
                        .into_iter()
                        .collect()
                } else {
                    self.battlefield
                        .iter()
                        .copied()
                        .filter(|t| {
                            let x = &self.objects[*t];
                            self.characteristics(*t).is_some_and(|tc| {
                                sa.affected.matches(
                                    *t,
                                    x.controller,
                                    &tc,
                                    Some(*id),
                                    Some(o.controller),
                                )
                            })
                        })
                        .collect()
                };
                effects.push(ControlEffect {
                    // CR 613.7e: an Aura's is from when it was last attached.
                    timestamp: self.effect_timestamp(*id),
                    targets,
                    who: Gains::ControllerOf(*id),
                });
            }
        }
        effects.sort_by_key(|e| e.timestamp);
        // CR 110.2a: a permanent's controller is the player it entered
        // under, before control effects; through phasing too (CR 702.26d).
        if !self.entered_under.is_empty() {
            let objects = &self.objects;
            self.entered_under.retain(|(id, _)| {
                objects
                    .get(*id)
                    .is_some_and(|o| matches!(o.zone, Zone::Battlefield | Zone::PhasedOut))
            });
        }
        let mut desired: Vec<(ObjId, PlayerId)> = self
            .battlefield
            .iter()
            .map(|id| {
                let base = self
                    .entered_under
                    .iter()
                    .find(|(e, _)| e == id)
                    .map_or(self.objects[*id].owner, |(_, p)| *p);
                (*id, base)
            })
            .collect();
        // Only an effect on the source of another can come before an earlier
        // one: without any (nearly always), timestamp order.
        let nested = effects.iter().any(|e| {
            matches!(e.who, Gains::ControllerOf(src)
                if effects.iter().any(|f| f.targets.contains(&src)))
        });
        // Each is applied once, so this ends whatever enchants what.
        while !effects.is_empty() {
            let i = if nested {
                next_control_effect(&effects, &desired)
            } else {
                0
            };
            let e = effects.remove(i);
            let Some(controller) = e.who.player(&desired) else {
                continue;
            };
            for id in &e.targets {
                if let Some(slot) = desired.iter_mut().find(|(d, _)| d == id) {
                    slot.1 = controller;
                }
            }
        }
        desired.retain(|(id, to)| self.objects[*id].controller != *to);
        // CR 603.10d: what triggers on control lost looks back to who
        // controlled its source before any of them changed.
        self.control_before = desired
            .iter()
            .map(|(id, _)| (*id, self.objects[*id].controller))
            .collect();
        for (id, to) in desired {
            let o = &mut self.objects[id];
            let from = o.controller;
            o.controller = to;
            self.control_changes
                .push((id, from, o.controlled_since_turn_start, to));
            // CR 302.6: not controlled continuously since the new
            // controller's turn began.
            o.controlled_since_turn_start = false;
            // CR 702.30a: its new controller owes its echo.
            o.marks |= crate::state::OBJ_ECHO_DUE;
            // CR 702.62a: haste "until you lose control of the spell or
            // the permanent it becomes".
            if o.alt == crate::state::AltCast::Suspend {
                o.alt = crate::state::AltCast::None;
            }
            if !self.stack.is_empty() {
                self.note_source_broke(id, crate::state::SourceBroke::Lost, Some(from));
            }
            // CR 506.4: a permanent that changes control leaves combat.
            self.remove_from_combat(id);
            self.stop_being_attacked(id);
            // "You control" filters read the controller.
            self.cbump();
            self.emit(Event::ControlChanged { obj: id, from, to });
            // CR 701.54a: a Ring-bearer is one "until ... another player
            // gains control of it", so not again if it comes back.
            for b in &mut self.desig.ring_bearer {
                if *b == Some(id) {
                    *b = None;
                }
            }
            // "for as long as you control this Saga" has ended, even if
            // control comes back (CR 611.2b; The Great Synthesis).
            if !self.player(from).hand_size_effects.is_empty() {
                self.player_mut(from)
                    .hand_size_effects
                    .retain(|(_, e)| *e != crate::state::HandSizeEffect::NoneWhile(id));
            }
            // "You may play that card for as long as you control this
            // creature" likewise (Gwen Stacy).
            if let Some(e) = &mut self.exile_casts {
                e.playable.retain(|pe| {
                    pe.until != crate::card::PlayUntil::WhileYouControlSource
                        || pe.source != id
                        || pe.player != from
                });
            }
            if !self.linked_exiles.is_empty() {
                self.grant_exile_looks(id, to);
            }
        }
        self.control_before.clear();
    }

    /// `id` is about to leave the battlefield: what it was blocking and
    /// blocked by, for effects that ask once it has gone (CR 608.2h).
    pub(super) fn note_combat_left(&mut self, id: ObjId) {
        let Some(c) = self.combat.as_mut() else {
            return;
        };
        let blockers = c.attacker(id).map(|a| a.blockers.clone());
        let blocked: SmallVec<[ObjId; 4]> = c
            .attackers
            .iter()
            .filter(|a| a.blockers.contains(&id))
            .map(|a| a.id)
            .collect();
        if blockers.is_some() || !blocked.is_empty() {
            c.gone.push(crate::state::GoneFromCombat {
                id,
                blockers: blockers.unwrap_or_default(),
                blocked,
            });
        }
    }

    /// CR 506.4: an attacking or blocking creature that has stopped being
    /// a creature, or has become a battle, leaves combat, and stays out if
    /// that ends (a God whose controller's devotion fell). So does an
    /// attacked planeswalker or battle that has stopped being one.
    pub(super) fn drop_noncreatures_from_combat(&mut self) {
        let Some(c) = self.combat.as_ref() else {
            return;
        };
        let gone: SmallVec<[ObjId; 4]> = c
            .creatures()
            .filter(|id| {
                self.objects
                    .get(*id)
                    .is_some_and(|o| o.zone == Zone::Battlefield)
                    && !self.is_fighting_creature(*id)
            })
            .collect();
        // One that is a creature now may still block (Spark Rupture).
        let mut attacked: SmallVec<[(ObjId, bool, bool); 1]> = SmallVec::new();
        let mut unattacked: SmallVec<[ObjId; 4]> = SmallVec::new();
        for a in &c.attackers {
            let Target::Object(id) = a.attacking else {
                continue;
            };
            if attacked.iter().any(|(o, ..)| *o == id) {
                continue;
            }
            let (Some(o), Some(ch)) = (
                self.objects.get(id).filter(|o| o.zone == Zone::Battlefield),
                self.characteristics(id),
            ) else {
                continue;
            };
            let now = (ch.is_planeswalker(), ch.is_battle());
            let was = c
                .attacked
                .iter()
                .find(|(o, ..)| *o == id)
                .map_or(now, |w| (w.1, w.2));
            // CR 506.4e: what was both and is only a planeswalker stays if
            // its controller is the player who protected it.
            let stays = match (was, now) {
                (_, (false, false))
                | ((true, false), (false, true))
                | ((false, true), (true, false)) => false,
                ((true, true), (true, false)) => o.controller != self.active_player,
                _ => true,
            };
            if stays {
                attacked.push((id, now.0, now.1));
            } else {
                unattacked.push(id);
            }
        }
        if let Some(c) = self.combat.as_mut() {
            c.attacked = attacked;
        }
        for id in gone {
            self.remove_from_combat(id);
        }
        for id in unattacked {
            self.stop_being_attacked(id);
        }
    }

    /// Whether `id` is a creature that can be attacking or blocking: not
    /// one that is a battle too (CR 506.3f, 506.4).
    pub(super) fn is_fighting_creature(&self, id: ObjId) -> bool {
        self.objects
            .get(id)
            .is_some_and(|o| o.zone == Zone::Battlefield)
            && self
                .characteristics(id)
                .is_some_and(|c| c.is_creature() && !c.is_battle())
    }

    /// CR 506.4c: `id`, a planeswalker or battle, leaves combat. What
    /// attacked it goes on attacking, but nothing (`Attacker::attacking`):
    /// unblocked, it deals no combat damage.
    pub(super) fn stop_being_attacked(&mut self, id: ObjId) {
        let Some(c) = self.combat.as_mut() else {
            return;
        };
        let mut any = false;
        for a in &mut c.attackers {
            if a.attacking == Target::Object(id) {
                a.attacking = Target::Object(ObjId::default());
                any = true;
            }
        }
        if any {
            self.combat_bump();
        }
    }

    /// CR 506.4: remove a creature from combat. An attacker it was blocking
    /// stays blocked (CR 509.1h), and what blocked it stays a blocking
    /// creature (CR 509.1g).
    pub(super) fn remove_from_combat(&mut self, id: ObjId) {
        let Some(c) = self.combat.as_mut() else {
            return;
        };
        // It and its blockers still attacked or blocked this combat.
        if let Some(i) = c.attackers.iter().position(|a| a.id == id) {
            let a = c.attackers.remove(i);
            c.left.push(id);
            c.left.extend(a.blockers.iter().copied());
            for b in &a.blockers {
                if !c.still_blocking.contains(b) {
                    c.still_blocking.push(*b);
                }
            }
            c.left_attackers.push(a);
        } else if c.attackers.iter().any(|a| a.blockers.contains(&id)) {
            c.left.push(id);
        }
        for a in &mut c.attackers {
            a.blockers.retain(|b| *b != id);
        }
        c.still_blocking.retain(|b| *b != id);
        // Filters on attacking and blocking creatures see the change (a
        // regenerated attacker is no longer attacking).
        self.combat_bump();
    }
}
