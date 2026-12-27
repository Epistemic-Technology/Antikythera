//! Procedures that move Auras and Equipment (`Effect::Procedure`): each is
//! one or two cards' instruction, run as a whole.

use crate::card::{Modification, Procedure, Subtype, TargetSpec};
use crate::decision::Choice;
use crate::engine::casting::EffectCtx;
use crate::ids::{ObjId, PlayerId};
use crate::state::{Duration, GameState, OBJ_EXILE_ON_LEAVE, Target, Zone};

impl GameState {
    /// The procedures of this module. `it` is the object the text names.
    #[allow(clippy::too_many_lines)] // one arm per procedure
    pub(super) fn attachment_procedure(
        &mut self,
        ctx: &mut EffectCtx,
        what: Procedure,
        it: Option<ObjId>,
    ) {
        use Procedure as P;
        let me = ctx.controller;
        match what {
            P::SearchAuraOntoIt => {
                self.note_search(me, me);
                let cands: Vec<ObjId> = self
                    .searchable(me, me)
                    .into_iter()
                    .filter(|c| self.aura_could_enchant(*c, ctx.source, me))
                    .collect();
                if let Some(c) = self.pick_or_stop(me, &cands, Choice::Decline) {
                    if self.is_in(ctx.source, Zone::Battlefield) {
                        self.put_attached(c, me, ctx.source);
                    } else {
                        self.reveal_into_hand(vec![c]);
                    }
                }
                self.shuffle_library(me);
            }
            P::GatherAuras => {
                // Rulings: the Auras on the battlefield first, then the
                // cards. One that can't enchant it doesn't move (CR
                // 701.3b).
                let host = ctx.source;
                if !self.is_in(host, Zone::Battlefield) {
                    return;
                }
                let on: Vec<ObjId> = self
                    .battlefield
                    .iter()
                    .copied()
                    .filter(|a| {
                        self.objects[*a].attached_to != Some(host)
                            && self.aura_could_enchant(*a, host, self.objects[*a].controller)
                    })
                    .collect();
                for a in self.pick_any(me, on, usize::MAX) {
                    self.attach(a, host);
                }
                let cards: Vec<ObjId> = self
                    .hand_and_graveyard(me)
                    .into_iter()
                    .filter(|c| self.aura_could_enchant(*c, host, me))
                    .collect();
                let chosen = self.pick_any(me, cards, usize::MAX);
                self.put_all_attached(chosen.into_iter().map(|c| (c, host)).collect(), me);
            }
            P::SearchOtherCurse => self.search_other_curse(ctx, me),
            P::ReturnAurasToCreatures => {
                let mine: Vec<ObjId> = self.creatures_of(me).collect();
                let cards: Vec<ObjId> = self
                    .player(me)
                    .graveyard
                    .iter()
                    .rev()
                    .copied()
                    .filter(|c| mine.iter().any(|h| self.aura_could_enchant(*c, *h, me)))
                    .collect();
                let mut pairs = Vec::new();
                for c in self.pick_any(me, cards, usize::MAX) {
                    let hosts: Vec<ObjId> = mine
                        .iter()
                        .copied()
                        .filter(|h| self.aura_could_enchant(c, *h, me))
                        .collect();
                    if let Some(h) = self.pick_from(me, &hosts) {
                        pairs.push((c, h));
                    }
                }
                let new = self.put_all_attached(pairs, me);
                for id in &new {
                    self.objects[*id].marks |= OBJ_EXILE_ON_LEAVE;
                }
                // "those Auras" of the delayed trigger that follows.
                ctx.created = new.first().copied();
                ctx.created_tokens = new.into_iter().collect();
            }
            P::TokensEquipped => {
                for token in self.those_tokens(ctx) {
                    let equipment: Vec<ObjId> = self
                        .permanents_of(me)
                        .filter(|e| {
                            self.characteristics(*e)
                                .is_some_and(|c| c.has_subtype(Subtype::EQUIPMENT))
                        })
                        .collect();
                    if let Some(e) = self.pick_or_stop(me, &equipment, Choice::Decline) {
                        self.attach(e, token);
                    }
                }
            }
            P::AuraSwap => self.aura_swap(me, ctx.source),
            P::TokensEnchanted => {
                let mut pairs: Vec<(ObjId, ObjId)> = Vec::new();
                for token in self.those_tokens(ctx) {
                    let cards: Vec<ObjId> = self
                        .hand_and_graveyard(me)
                        .into_iter()
                        .filter(|c| {
                            !pairs.iter().any(|(p, _)| p == c)
                                && self.aura_could_enchant(*c, token, me)
                        })
                        .collect();
                    if let Some(c) = self.pick_or_stop(me, &cards, Choice::Decline) {
                        pairs.push((c, token));
                    }
                }
                self.put_all_attached(pairs, me);
            }
            P::EachAttachmentMoves => {
                let mine: Vec<ObjId> = self
                    .permanents_of(me)
                    .filter(|a| self.is_aura_or_equipment(*a))
                    .collect();
                for a in mine {
                    let hosts: Vec<ObjId> = self
                        .creatures_of(me)
                        .filter(|h| {
                            self.objects[a].attached_to != Some(*h) && self.could_attach(a, *h)
                        })
                        .collect();
                    if let Some(h) = self.pick_or_stop(me, &hosts, Choice::Decline) {
                        self.attach(a, h);
                    }
                }
            }
            P::TakeWhatWasAttached => {
                let Some(Target::Object(was)) = ctx.targets.first().copied() else {
                    return;
                };
                let things: Vec<ObjId> = self
                    .lki
                    .get(&was)
                    .map(|l| l.attached.iter().map(|a| a.id).collect::<Vec<_>>())
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|a| self.is_in(*a, Zone::Battlefield) && self.is_aura_or_equipment(*a))
                    .collect();
                for a in &things {
                    self.effect_on(
                        ctx,
                        *a,
                        smallvec::smallvec![Modification::Control],
                        Duration::Permanent,
                    );
                    self.control_effects += 1;
                }
                self.sync_control();
                if things.is_empty() {
                    return;
                }
                let hosts: Vec<ObjId> = self
                    .battlefield
                    .iter()
                    .copied()
                    .filter(|h| {
                        // One creature they can all be attached to; with
                        // none, they all stay unattached (its rulings).
                        *h != was
                            && self.is_creature_on_battlefield(*h)
                            && things.iter().all(|a| self.could_attach(*a, *h))
                    })
                    .collect();
                if let Some(h) = self.pick_from(me, &hosts) {
                    for a in things {
                        self.attach(a, h);
                    }
                }
            }
            P::AttachToSameType => {
                let Some(aura) = it.filter(|a| self.is_in(*a, Zone::Battlefield)) else {
                    return;
                };
                let Some(host) = self.objects[aura].attached_to else {
                    return;
                };
                let Some(was) = self.characteristics(host) else {
                    return;
                };
                let (creature, land) = (was.is_creature(), was.is_land());
                let hosts: Vec<ObjId> = self
                    .battlefield
                    .iter()
                    .copied()
                    .filter(|h| {
                        *h != host
                            && self.characteristics(*h).is_some_and(|c| {
                                (creature && c.is_creature()) || (land && c.is_land())
                            })
                            && self.could_attach(aura, *h)
                    })
                    .collect();
                if let Some(h) = self.pick_from(me, &hosts) {
                    self.attach(aura, h);
                }
            }
            P::EquipThis => {
                if !self.is_in(ctx.source, Zone::Battlefield) {
                    return;
                }
                let equipment: Vec<ObjId> = self
                    .permanents_of(me)
                    .filter(|e| {
                        self.objects[*e].attached_to != Some(ctx.source)
                            && self
                                .characteristics(*e)
                                .is_some_and(|c| c.has_subtype(Subtype::EQUIPMENT))
                    })
                    .collect();
                if let Some(e) = self.pick_or_stop(me, &equipment, Choice::Decline) {
                    self.attach(e, ctx.source);
                }
            }
            P::AttachToCreatureOrLand => {
                let Some(aura) = it.filter(|a| self.is_in(*a, Zone::Battlefield)) else {
                    return;
                };
                let hosts: Vec<ObjId> = self
                    .permanents_of(me)
                    .filter(|h| {
                        self.characteristics(*h)
                            .is_some_and(|c| c.is_creature() || c.is_land())
                            && self.could_attach(aura, *h)
                    })
                    .collect();
                if let Some(h) = self.pick_from(me, &hosts) {
                    self.attach(aura, h);
                }
            }
            P::ExileWithAuras => {
                let host = self
                    .objects
                    .get(ctx.source)
                    .and_then(|o| o.attached_to)
                    .or_else(|| self.lki.get(&ctx.source)?.object.attached_to);
                let Some(host) = host.filter(|h| self.is_in(*h, Zone::Battlefield)) else {
                    return;
                };
                let mut all = vec![host];
                all.extend(self.battlefield.iter().copied().filter(|a| {
                    self.objects[*a].attached_to == Some(host)
                        && self
                            .characteristics(*a)
                            .is_some_and(|c| c.has_subtype(Subtype::AURA))
                }));
                let together = self.begin_together(all.len());
                for (i, id) in all.into_iter().enumerate() {
                    let new = self.move_object(id, Zone::Exile, true);
                    if self.is_in(new, Zone::Exile) {
                        self.link_exile(ctx.source, new, false);
                    } else if i == 0 {
                        // A token (CR 111.7), or it went elsewhere: "if you
                        // do" can't follow.
                        ctx.did = false;
                    }
                    if i == 0 {
                        ctx.created = Some(new);
                    }
                }
                self.end_together(together);
            }
            P::ReturnWithAuras => {
                // The delayed trigger is about "that card".
                let Some(card) = ctx.trigger_obj.filter(|c| self.is_in(*c, Zone::Exile)) else {
                    return;
                };
                let others: Vec<ObjId> = self
                    .exiled_by(ctx.source, ctx.lent)
                    .filter(|c| *c != card)
                    .collect();
                let owner = self.objects[card].owner;
                let host = self.put_onto_battlefield(card, owner);
                if !self.is_in(host, Zone::Battlefield) {
                    return;
                }
                let mut auras = Vec::new();
                for c in others {
                    let owner = self.objects[c].owner;
                    if self.pool.get(self.objects[c].def).enchant().is_none() {
                        self.put_onto_battlefield(c, owner);
                    } else if self.aura_could_enchant(c, host, owner) {
                        auras.push((c, owner));
                    }
                }
                for (c, owner) in auras {
                    self.put_attached(c, owner, host);
                }
            }
            P::TakeItsEquipment => {
                // The creature that attacked, or what was attached to the
                // one that died as it left (CR 603.10a).
                let Some(host) = ctx.trigger_obj else {
                    return;
                };
                let things: Vec<ObjId> = if self.is_in(host, Zone::Battlefield) {
                    self.battlefield
                        .iter()
                        .copied()
                        .filter(|a| self.objects[*a].attached_to == Some(host))
                        .collect()
                } else {
                    self.lki
                        .get(&host)
                        .map(|l| l.attached.iter().map(|a| a.id).collect::<Vec<_>>())
                        .unwrap_or_default()
                };
                for e in things {
                    if self.is_in(ctx.source, Zone::Battlefield)
                        && self.is_in(e, Zone::Battlefield)
                        && self
                            .characteristics(e)
                            .is_some_and(|c| c.has_subtype(Subtype::EQUIPMENT))
                    {
                        self.attach(e, ctx.source);
                    }
                }
            }
            P::RemoveEnchantments => self.remove_enchantments(me),
            _ => unreachable!("not an attachment procedure"),
        }
    }

    /// "... search your library for a Curse card that doesn't have the
    /// same name as a Curse attached to enchanted player" (Curse of
    /// Misfortunes).
    fn search_other_curse(&mut self, ctx: &EffectCtx, me: PlayerId) {
        let Some(curse) = self.pool.subtype_lookup("Curse") else {
            return;
        };
        // "You may search ..., then shuffle.": one who can't search can't
        // choose to, and doesn't shuffle.
        if self.search_cap(me, me) == 0 {
            return;
        }
        let q = self.attached_player_of(ctx.source);
        let names: Vec<crate::card::NameId> = self
            .battlefield
            .iter()
            .filter(|a| q.is_some() && self.objects[**a].attached_player() == q)
            .filter_map(|a| self.characteristics(*a))
            .filter(|c| c.has_subtype(curse))
            .map(|c| c.name)
            .collect();
        let found = self.search_some(me, me, 1, |c| {
            c.subtypes.contains(&curse) && !names.contains(&c.name)
        });
        for c in found {
            // CR 303.4f, 303.4g: it stays where it is if it can't be
            // attached to that player.
            let fits = self.pool.get(self.objects[c].def).enchant() == Some(TargetSpec::Player);
            if let Some(q) = q.filter(|q| {
                fits && self.player(*q).lost.is_none() && !self.player_shielded_from_aura(*q, c, me)
            }) {
                self.aura_hosted = true;
                let new = self.put_onto_battlefield(c, me);
                self.aura_hosted = false;
                if self.is_in(new, Zone::Battlefield) {
                    self.enchant_as_entered(new, Some(Target::Player(q)));
                }
            }
        }
        self.shuffle_library(me);
    }

    /// Remove Enchantments: the player's own are returned, then "all other"
    /// ones are looked for as things are after that (CR 608.2c): a creature
    /// a returned Control Magic held is no longer the player's.
    fn remove_enchantments(&mut self, me: PlayerId) {
        let (back, _) = self.enchantments_on_side(me);
        self.move_all(back.clone(), Zone::Hand);
        self.sync_control();
        let (own, mut gone) = self.enchantments_on_side(me);
        // The player's own that the return only now brought in.
        gone.extend(own.into_iter().filter(|id| !back.contains(id)));
        self.destroy_together(gone, true);
    }

    /// The enchantments `me` controls and the Auras attached to permanents
    /// `me` controls or to attacking creatures: those `me` owns, and the
    /// others.
    fn enchantments_on_side(&self, me: PlayerId) -> (Vec<ObjId>, Vec<ObjId>) {
        self.battlefield
            .iter()
            .copied()
            .filter(|id| {
                let Some(c) = self.characteristics(*id) else {
                    return false;
                };
                let o = &self.objects[*id];
                o.controller == me && c.types.contains(crate::card::CardType::Enchantment)
                    || c.has_subtype(Subtype::AURA)
                        && o.attached_to.is_some_and(|h| {
                            self.objects.get(h).is_some_and(|h| h.controller == me)
                                || (self
                                    .combat
                                    .as_ref()
                                    .is_some_and(|c| c.attacker(h).is_some())
                                    && self.is_creature_on_battlefield(h))
                        })
            })
            .partition(|id| self.objects[*id].owner == me)
    }

    fn is_aura_or_equipment(&self, id: ObjId) -> bool {
        self.characteristics(id)
            .is_some_and(|c| c.has_subtype(Subtype::AURA) || c.has_subtype(Subtype::EQUIPMENT))
    }

    /// Whether the Aura or Equipment `a` could be attached to `host` (CR
    /// 701.3b).
    pub(super) fn could_attach(&self, a: ObjId, host: ObjId) -> bool {
        let aura = self
            .characteristics(a)
            .is_some_and(|c| c.has_subtype(Subtype::AURA));
        if aura {
            self.aura_could_enchant(a, host, self.objects[a].controller)
        } else {
            a != host && self.equipment_could_attach(a, host)
        }
    }

    /// `could_attach` for what may still be a card, to be put onto the
    /// battlefield attached to `host` under `p`'s control (CR 303.4f,
    /// 303.4i, 301.5c).
    pub(in crate::engine::casting) fn could_put_on(
        &self,
        a: ObjId,
        host: ObjId,
        p: PlayerId,
    ) -> bool {
        let o = &self.objects[a];
        if o.zone == Zone::Battlefield {
            return self.could_attach(a, host);
        }
        let c = self.zone_characteristics(a, o);
        if c.has_subtype(Subtype::AURA) {
            return self.aura_could_enchant(a, host, p);
        }
        self.is_creature_on_battlefield(host)
            && self.can_be_equipped(host)
            && !self.protected_from_attachment(&c, Some(a), host, p)
    }

    fn those_tokens(&self, ctx: &EffectCtx) -> Vec<ObjId> {
        ctx.earlier_tokens
            .iter()
            .chain(&ctx.created_tokens)
            .copied()
            .filter(|t| self.is_in(*t, Zone::Battlefield))
            .collect()
    }

    fn hand_and_graveyard(&self, p: PlayerId) -> Vec<ObjId> {
        let p = self.player(p);
        p.hand
            .iter()
            .chain(p.graveyard.iter().rev())
            .copied()
            .collect()
    }

    /// Put the Aura card `card` onto the battlefield under `p`'s control
    /// attached to `host` (CR 303.4f).
    fn put_attached(&mut self, card: ObjId, p: PlayerId, host: ObjId) -> Option<ObjId> {
        self.aura_hosted = true;
        let new = self.put_onto_battlefield(card, p);
        self.aura_hosted = false;
        if !self.is_in(new, Zone::Battlefield) {
            return None;
        }
        self.enchant_as_entered(new, Some(Target::Object(host)));
        Some(new)
    }

    /// Aura swap (CR 702.65a-b): `p` may exchange the Aura `aura` with an
    /// Aura card in their hand, which enters attached to what it enchanted.
    /// Nothing happens unless both halves can: the Aura still attached to
    /// something the card can enchant, and `p` its owner (CR 701.12).
    fn aura_swap(&mut self, p: PlayerId, aura: ObjId) {
        if !self.is_in(aura, Zone::Battlefield) || self.objects[aura].owner != p {
            return;
        }
        let Some(host) = self.objects[aura].attached_to else {
            return;
        };
        let cards: Vec<ObjId> = self
            .player(p)
            .hand
            .iter()
            .copied()
            .filter(|c| self.aura_could_enchant(*c, host, p))
            .collect();
        let Some(card) = self.pick_or_stop(p, &cards, Choice::Decline) else {
            return;
        };
        let together = self.begin_together(2);
        self.put_attached(card, p, host);
        self.move_object(aura, Zone::Hand, false);
        self.end_together(together);
    }

    /// `put_attached`, all at once.
    fn put_all_attached(&mut self, pairs: Vec<(ObjId, ObjId)>, p: PlayerId) -> Vec<ObjId> {
        let together = self.begin_together(pairs.len());
        let new = pairs
            .into_iter()
            .filter_map(|(c, h)| self.put_attached(c, p, h))
            .collect();
        self.end_together(together);
        if !self.held_keep {
            self.release_enters();
        }
        new
    }
}
