//! When the triggers of `card/one_off.rs` trigger (`TriggerSpec::OneOff`).

use crate::card::{AbilityDef, CardType, KeywordAction, ObjEvent, OneOffTrigger, TurnEvent};
use crate::event::Event;
use crate::ids::{ObjId, PlayerId};
use crate::state::{GameState, ObjKind, Target, Zone};
use crate::turn::Step;

impl GameState {
    /// The triggering object and player if `event` sets off `t` of
    /// `source`, controlled by `you`.
    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_lines)] // one arm per event
    pub(super) fn one_off_trigger(
        &self,
        t: OneOffTrigger,
        event: &Event,
        source: ObjId,
        you: PlayerId,
    ) -> Option<(Option<ObjId>, Option<PlayerId>)> {
        use OneOffTrigger as T;
        match (t, event) {
            // "a copy of a card won't trigger this ability" (Eye of the
            // Storm's ruling).
            (T::PlayerCastsInstantCard, Event::Cast { player, spell, .. }) => {
                let o = self.objects.get(*spell)?;
                let c = self.characteristics(*spell)?;
                (!o.cast.copy()
                    && (c.types.contains(CardType::Instant) || c.types.contains(CardType::Sorcery)))
                .then_some((Some(*spell), Some(*player)))
            }
            (T::CastsNamesake, Event::Cast { player, spell, .. }) => {
                (!self.objects.get(*spell)?.cast.copy()
                    && self.exiled_namesake(source, *spell).is_some())
                .then_some((Some(*spell), Some(*player)))
            }
            (T::PutsCountersAnywhere, Event::CountersAdded { obj, by, share, .. }) => {
                let o = self.objects.get(*obj)?;
                (*by == you
                    && *share != crate::event::CounterShare::Total
                    && o.zone == Zone::Battlefield)
                    .then_some((Some(*obj), Some(o.controller)))
            }
            (T::PutsCountersAnywhere, Event::PlayerCountersAdded { player, by, .. }) => {
                (*by == you).then_some((None, Some(*player)))
            }
            // The tally already counts this one.
            (
                T::InvestigatesFirst,
                Event::Acted {
                    player,
                    action: KeywordAction::Investigate,
                    ..
                },
            ) => (*player == you && self.tallied(TurnEvent::Investigated, you) == 1)
                .then_some((None, Some(you))),
            (
                T::CumulativePaid,
                Event::Acted {
                    player,
                    obj,
                    action: KeywordAction::PaysCumulativeUpkeep,
                    ..
                },
            )
            | (
                T::EchoPaid,
                Event::Acted {
                    player,
                    obj,
                    action: KeywordAction::PaysEcho,
                    ..
                },
            )
            | (
                T::Trains,
                Event::Acted {
                    player,
                    obj,
                    action: KeywordAction::Trains,
                    ..
                },
            ) => (*obj == Some(source)).then_some((*obj, Some(*player))),
            (T::ManaAbilityResolves, Event::ManaAbilityResolved { source: s, .. }) => {
                (*s == source).then_some((Some(*s), Some(you)))
            }
            (T::LabyrinthTargets, Event::Targeted { target, by }) => {
                let creature = *target != source
                    && self.is_in(*target, Zone::Battlefield)
                    && self.characteristics(*target)?.is_creature();
                let b = self.objects.get(*by)?;
                if !creature || b.kind != ObjKind::Ability {
                    return None;
                }
                // The land as it is, or as it last existed.
                let land = b.ability?.source;
                let (controller, c) = match self.objects.get(land) {
                    Some(o) if o.zone == Zone::Battlefield => {
                        (o.controller, self.characteristics(land)?)
                    }
                    _ => {
                        let l = self.lki.get(&land)?;
                        (l.object.controller, l.characteristics)
                    }
                };
                (controller == you
                    && c.is_land()
                    && self.name_of_or_lki(land) == "Labyrinth of Skophos")
                    .then(|| (Some(*target), Some(self.objects[*target].controller)))
            }
            (T::BackupTargets, Event::Targeted { target, by }) => {
                let yours = self
                    .objects
                    .get(*target)
                    .is_some_and(|o| o.zone == Zone::Battlefield && o.controller == you)
                    && self.characteristics(*target)?.is_creature();
                let b = self.objects.get(*by)?;
                let AbilityDef::Triggered(t) = self.pool.ability(b.ability?.ability) else {
                    return None;
                };
                let backup = t.effects.iter().any(|e| {
                    matches!(
                        e,
                        crate::card::Effect::Procedure {
                            what: crate::card::Procedure::BackupMark,
                            ..
                        }
                    )
                });
                (yours && backup).then_some((Some(*by), Some(b.controller)))
            }
            // CR 608.2h: a spell that has left the stack since is judged as
            // it last existed there.
            (T::YourSpellDamages | T::YourSpellDamagesOnce, Event::Damage { source: s, .. }) => {
                let spell = |o: &crate::state::GameObject| {
                    o.zone == Zone::Stack && o.kind != ObjKind::Ability && o.controller == you
                };
                match self.objects.get(*s) {
                    Some(o) => spell(o),
                    None => self.lki.get(s).is_some_and(|l| spell(&l.object)),
                }
                .then_some((Some(*s), Some(you)))
            }
            // Whether it was exactly 1 is known once all the life lost at
            // once is (`drop_inexact_losses`).
            (T::OpponentLosesOne, Event::LifeChange { player, delta, .. }) => {
                (*delta < 0 && *player != you).then_some((None, Some(*player)))
            }
            (T::CrewedFirst, Event::BecameCrewed { obj }) => (*obj == source
                && self
                    .object_events
                    .iter()
                    .any(|(o, w, n)| *o == source && *w == ObjEvent::Crewed && *n == 1))
            .then_some((Some(*obj), Some(you))),
            (T::NextSpellOrLoyalty, Event::Cast { player, spell, .. }) => {
                let c = self.characteristics(*spell)?;
                (*player == you
                    && (c.types.contains(CardType::Instant) || c.types.contains(CardType::Sorcery)))
                .then_some((Some(*spell), Some(you)))
            }
            (T::NextSpellOrLoyalty, Event::Activated { obj, .. }) => {
                let o = self.objects.get(*obj)?;
                let AbilityDef::Activated(ab) = self.pool.ability(o.ability?.ability) else {
                    return None;
                };
                (o.controller == you && ab.is_loyalty()).then_some((Some(*obj), Some(you)))
            }
            // The card `source` was, before it was played (CR 400.7).
            (T::PlaysThatCard, Event::LandPlayed { player, land, .. }) => {
                (*player == you && self.became(source, *land)).then_some((Some(*land), Some(you)))
            }
            (T::PlaysThatCard | T::CastsThatCard, Event::Cast { player, spell, .. }) => {
                (*player == you && self.became(source, *spell)).then_some((Some(*spell), Some(you)))
            }
            (
                T::PlaysExiledWith,
                Event::LandPlayed {
                    player, land: new, ..
                }
                | Event::Cast {
                    player, spell: new, ..
                },
            ) => (*player == you
                && self
                    .linked_exiles
                    .iter()
                    .any(|l| l.source == source && self.became(l.card, *new)))
            .then_some((Some(*new), Some(you))),
            (T::TargetsYourOthers, Event::Cast { player, spell, .. }) => {
                let c = self.characteristics(*spell)?;
                (*player == you
                    && (c.types.contains(CardType::Instant) || c.types.contains(CardType::Sorcery))
                    && !self.targeted_others(*spell, source, you).is_empty())
                .then_some((Some(*spell), Some(you)))
            }
            // CR 505.1a: each main phase after the first is a postcombat
            // one.
            (
                T::EnchantedSecondMain,
                Event::StepBegin {
                    step: Step::PostcombatMain,
                },
            ) => {
                let p = self.attached_player_of(source)?;
                (p == self.active_player).then_some((None, Some(p)))
            }
            // CR 120.10. The record is of the whole turn, so the condition
            // still holds as the ability resolves (CR 603.4).
            (T::GiantExcess, Event::ExcessDamage { obj, .. }) => {
                let c = self.characteristics_or_lki(*obj)?;
                let controller = self.object_or_lki(*obj)?.controller;
                ((c.is_creature() || c.is_planeswalker())
                    && controller != you
                    && self.giant_damage.contains(&(you, *obj)))
                .then_some((Some(*obj), Some(controller)))
            }
            // CR 508.1: those declared as attackers, all of them before
            // any attack trigger.
            // Once a declaration: on its first attacker's event.
            (T::TwoKeenAttack, Event::Attack { attacker, .. }) => {
                let combat = self.combat.as_ref()?;
                let mine = combat
                    .attackers
                    .iter()
                    .filter(|a| self.objects.get(a.id).is_some_and(|o| o.controller == you));
                if mine.clone().next()?.id != *attacker {
                    return None;
                }
                let keen = |id| self.characteristics(id).is_some_and(|c| c.is_keen());
                (mine.filter(|a| keen(a.id)).count() >= 2).then_some((None, Some(you)))
            }
            (T::ChosenPlayerDrawsName, Event::Draw { player, card }) => {
                let chosen = self.object_or_lki(source)?.chosen;
                (chosen.player() == Some(*player) && self.has_chosen_name(*card, chosen))
                    .then_some((Some(*card), Some(*player)))
            }
            (
                T::AllLandsIslands
                | T::AllLandsPlains
                | T::AllLandsSwamps
                | T::AllLandsMountains
                | T::AllLandsForests,
                Event::StepBegin { step: Step::End },
            ) => t
                .land()
                .is_some_and(|c| self.all_lands_are(c))
                .then_some((None, Some(self.active_player))),
            (T::AttacksWithOneOther, Event::Attack { attacker, .. }) => {
                if *attacker != source {
                    return None;
                }
                let mut others = self
                    .combat
                    .as_ref()?
                    .attackers
                    .iter()
                    .filter(|a| a.id != source);
                let other = others.next()?;
                others
                    .next()
                    .is_none()
                    .then_some((Some(other.id), Some(you)))
            }
            _ => None,
        }
    }

    /// "all lands on the battlefield are Islands" (Quicksilver Fountain):
    /// of the basic land type of `kind`.
    pub(super) fn all_lands_are(&self, kind: crate::mana::Color) -> bool {
        let kind = crate::card::Subtype::basic(kind);
        self.battlefield.iter().all(|id| {
            self.characteristics(*id)
                .is_none_or(|c| !c.is_land() || c.has_subtype(kind))
        })
    }

    /// The card exiled with `source` that has a name of `spell`'s (Spellweaver
    /// Helix): a split card has the names of both halves (CR 709.4a).
    pub(super) fn exiled_namesake(&self, source: ObjId, spell: ObjId) -> Option<ObjId> {
        let name = self.name_of_or_lki(spell);
        self.exiled_with(source).find(|c| {
            let def = self.pool.get(self.objects[*c].def);
            def.name == name
                || def.layout == crate::card::Layout::Split
                    && def.faces.iter().any(|f| self.pool.get(*f).name == name)
        })
    }

    /// Whether the card `old` was in its last zone moved to become `new`.
    fn became(&self, old: ObjId, new: ObjId) -> bool {
        self.lki
            .get(&old)
            .is_some_and(|l| l.moved_to == Some(new) && l.object.zone != Zone::Battlefield)
    }

    /// The permanents `you` control other than `source` that `spell`
    /// targets, or targeted as it left the stack (Orvar, the All-Form).
    pub(super) fn targeted_others(&self, spell: ObjId, source: ObjId, you: PlayerId) -> Vec<ObjId> {
        let targets = match self.objects.get(spell) {
            Some(o) => &o.targets,
            None => match self.lki.get(&spell) {
                Some(l) => &l.object.targets,
                None => return Vec::new(),
            },
        };
        let mut out: Vec<ObjId> = Vec::new();
        for t in targets {
            if let Target::Object(id) = t
                && *id != source
                && !out.contains(id)
                && self
                    .objects
                    .get(*id)
                    .is_some_and(|o| o.zone == Zone::Battlefield && o.controller == you)
            {
                out.push(*id);
            }
        }
        out
    }

    /// "Whenever one or more opponents each lose exactly 1 life": those
    /// waiting whose opponent lost more at once don't trigger (Ob Nixilis,
    /// Captive Kingpin's ruling).
    #[cold]
    #[inline(never)]
    pub(super) fn drop_inexact_losses(&mut self) {
        let pool = self.pool.clone();
        self.pending_triggers.retain(|p| {
            p.ability.trigger_amount == 1
                || !matches!(pool.ability(p.ability.ability), AbilityDef::Triggered(t)
                    if t.trigger
                        == crate::card::TriggerSpec::OneOff(OneOffTrigger::OpponentLosesOne))
        });
    }
}
