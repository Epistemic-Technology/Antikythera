//! Text-changing effects (CR 612, layer 3): "Change the text of target
//! permanent by replacing all instances of one color word with another",
//! "All instances of color words in the text of spells and permanents are
//! changed to the chosen color word".
//!
//! Like a copy, an object whose text is changed has another definition
//! (`CardPool::with_text`), so that everything that reads its abilities
//! sees the new words; unlike a copy's, that definition isn't its copiable
//! values (CR 707.2), so what copies the object copies
//! `CardPool::unchanged_text`. `sync_text` brings definitions in line with
//! the effects in force wherever `sync_control` does the same for control.

use crate::card::{AbilityDef, CardRef, PlayerStaticKind, Recipient, Subtype, TextMap};
use crate::decision::{Choice, DecisionKind};
use crate::engine::casting::EffectCtx;
use crate::ids::{ObjId, Timestamp};
use crate::mana::Color;
use crate::state::{Chosen, Duration, GameState, ObjKind, Target, TextChange, Zone};

impl GameState {
    /// Give every object the text the text-changing effects in force leave
    /// it. Does nothing in a game without one.
    #[inline]
    pub(crate) fn sync_text(&mut self) {
        if self.text_active {
            self.sync_text_slow();
        }
    }

    #[cold]
    fn sync_text_slow(&mut self) {
        let objects = &self.objects;
        self.text_changes.retain(|t| {
            objects
                .get(t.obj)
                .is_some_and(|o| matches!(o.zone, Zone::Battlefield | Zone::Stack))
        });
        let statics = self.text_statics();
        let bare = self.graveyards_bare();
        let changed: Vec<(ObjId, CardRef)> = self
            .objects
            .iter()
            .filter(|(_, o)| o.kind != ObjKind::Ability && o.zone != Zone::Library)
            .filter_map(|(id, o)| {
                let want = self
                    .pool
                    .with_text(o.def, self.text_map(id, o.zone, &statics, bare));
                (want != o.def).then_some((id, want))
            })
            .collect();
        for (id, def) in changed {
            let (except, sized) = (self.objects[id].except, self.objects[id].sized);
            if self.objects[id].zone == Zone::Battlefield {
                self.show_def(id, def, except, sized);
            } else {
                self.objects[id].def = def;
                self.cbump();
            }
        }
        self.text_active = !(self.text_changes.is_empty() && statics.is_empty() && !bare);
    }

    /// The changes static abilities make, each with its timestamp. An
    /// ability that would be lost in a later layer still applies (CR
    /// 613.6), so the definitions are read.
    fn text_statics(&self) -> Vec<(Timestamp, TextMap)> {
        self.battlefield
            .iter()
            .filter_map(|id| {
                let o = &self.objects[*id];
                let Chosen::Color(c) = o.chosen else {
                    return None;
                };
                self.pool
                    .get(o.def)
                    .ability_ids
                    .iter()
                    .any(|a| {
                        matches!(
                            self.pool.ability(*a),
                            AbilityDef::PlayerStatic {
                                kind: PlayerStaticKind::ColorWordsChosen,
                                ..
                            }
                        )
                    })
                    .then_some((o.timestamp, TextMap::every_color(c)))
            })
            .collect()
    }

    /// "Cards in graveyards lose all abilities." (Yixlid Jailer; CR
    /// 613.1f). Unlike a text change it is itself an ability a later
    /// effect of its layer can take away.
    fn graveyards_bare(&self) -> bool {
        self.bares_graveyards_since().is_some()
    }

    /// The timestamp of the newest permanent whose ability makes cards in
    /// graveyards lose theirs.
    fn bares_graveyards_since(&self) -> Option<Timestamp> {
        self.battlefield
            .iter()
            .filter(|id| {
                self.pool
                    .get(self.objects[**id].def)
                    .ability_ids
                    .iter()
                    .any(|a| self.bares_graveyards(*a))
                    && self
                        .characteristics(**id)
                        .is_some_and(|c| c.abilities.iter().any(|a| self.bares_graveyards(*a)))
            })
            .map(|id| self.objects[*id].timestamp)
            .max()
    }

    /// `bares_graveyards_since`, looked for only in a game with a text
    /// change (`text_active`): an ability an effect with an older timestamp
    /// gives a graveyard card is lost (CR 613.1f, 613.7), a newer one's
    /// stays.
    #[inline]
    pub(in crate::engine) fn graveyards_bared_at(&self) -> Option<Timestamp> {
        if self.text_active {
            self.bares_graveyards_since()
        } else {
            None
        }
    }

    /// Whether the graveyard card `id` has lost the ability an effect gave
    /// it until end of turn (`grave_grant_times`; flashback by Snapcaster
    /// Mage, then Yixlid Jailer enters). A card given several counts by the
    /// last.
    #[inline]
    pub(in crate::engine) fn given_ability_lost(&self, id: ObjId) -> bool {
        self.graveyards_bared_at().is_some_and(|t| {
            self.grave_grant_times
                .iter()
                .rfind(|(c, _)| *c == id)
                .is_some_and(|(_, given)| *given < t)
        })
    }

    fn bares_graveyards(&self, a: crate::card::AbilityId) -> bool {
        matches!(
            self.pool.ability(a),
            AbilityDef::PlayerStatic {
                kind: PlayerStaticKind::GraveyardsBare,
                ..
            }
        )
    }

    /// All that is done to the text of `id`, in timestamp order (CR
    /// 613.7). A static change reaches spells and permanents; cards in
    /// other zones but the library take it too, so that what a spell cast
    /// from there could target is judged by the words it will have. One
    /// entering the battlefield from a graveyard has its abilities: "enters
    /// tapped" and "enters with counters" apply to it as it would exist on
    /// the battlefield (CR 614.12; Yixlid Jailer's ruling).
    fn text_map(
        &self,
        id: ObjId,
        zone: Zone,
        statics: &[(Timestamp, TextMap)],
        bare: bool,
    ) -> TextMap {
        let mut all = statics.to_vec();
        if matches!(zone, Zone::Battlefield | Zone::Stack) {
            all.extend(
                self.text_changes
                    .iter()
                    .filter(|t| t.obj == id)
                    .map(|t| (t.timestamp, t.map)),
            );
        }
        all.sort_by_key(|(t, _)| *t);
        let first = if bare && zone == Zone::Graveyard && !self.entering.contains(&id) {
            TextMap::bare()
        } else {
            TextMap::default()
        };
        all.into_iter().fold(first, |m, (_, next)| m.then(next))
    }

    /// `id`, now in `entering`, has back what it lacks only in a graveyard
    /// (`text_map`).
    #[cold]
    pub(super) fn text_entering(&mut self, id: ObjId) {
        let Some(o) = self.objects.get(id).filter(|o| o.zone == Zone::Graveyard) else {
            return;
        };
        let map = self.text_map(id, o.zone, &self.text_statics(), false);
        let def = self.pool.with_text(o.def, map);
        if def != o.def {
            self.objects[id].def = def;
            self.cbump();
        }
    }

    /// The definition an object moving to `to` with `def` has, by the
    /// static changes in force; a permanent spell keeps what was done to
    /// it.
    pub(super) fn text_moved(&self, def: CardRef, from: Zone, to: Zone) -> CardRef {
        if !self.text_active || to == Zone::Library {
            return def;
        }
        let statics = self.text_statics();
        let bare = to == Zone::Graveyard && self.graveyards_bare();
        if statics.is_empty() && !bare && from != Zone::Graveyard {
            return def;
        }
        let map = self.text_map(ObjId::default(), to, &statics, bare);
        self.pool.with_text(def, map)
    }

    /// CR 400.7a: what was done to the text of a permanent spell is done
    /// to the permanent.
    pub(super) fn text_follows(&mut self, spell: ObjId, permanent: ObjId) {
        for t in &mut self.text_changes {
            if t.obj == spell {
                t.obj = permanent;
            }
        }
    }

    /// `Effect::ChangeText`: the controller chooses the word and what
    /// replaces it as the effect happens, any color word or basic land
    /// type, in the text or not.
    pub(in crate::engine) fn change_text_effect(
        &mut self,
        ctx: &EffectCtx,
        to: Recipient,
        colors: bool,
        lands: bool,
        until_eot: bool,
    ) {
        for t in self.recipients(ctx, to) {
            let Target::Object(id) = t else { continue };
            if !self.objects.get(id).is_some_and(|o| {
                matches!(o.zone, Zone::Battlefield | Zone::Stack) && o.kind != ObjKind::Ability
            }) {
                continue;
            }
            // The words it has first, so that the first option does
            // something.
            let def = self.objects[id].def;
            let mut words: Vec<(bool, Color)> = Vec::new();
            for (on, land) in [(colors, false), (lands, true)] {
                if on {
                    words.extend(Color::ALL.map(|c| (land, c)));
                }
            }
            let differs = |(land, c): (bool, Color)| {
                let other = Color::ALL[usize::from(c == Color::ALL[0])];
                self.pool.with_text(def, TextMap::swap(land, c, other)) != def
            };
            words.sort_by_key(|w| !differs(*w));
            let name = |(land, c): (bool, Color)| {
                if land {
                    Choice::Subtype(Subtype::basic(c))
                } else {
                    Choice::Color(c)
                }
            };
            let kind = |land: bool| {
                if land {
                    DecisionKind::ChooseType
                } else {
                    DecisionKind::ChooseColor
                }
            };
            let options: Vec<Choice> = words.iter().map(|w| name(*w)).collect();
            let k = self.choose_mid(ctx.controller, kind(!colors), options);
            let Some((land, from)) = words.get(k).copied() else {
                continue;
            };
            let others: Vec<Color> = Color::ALL.into_iter().filter(|c| *c != from).collect();
            let options = others.iter().map(|c| name((land, *c))).collect();
            let k = self.choose_mid(ctx.controller, kind(land), options);
            let Some(into) = others.get(k).copied() else {
                continue;
            };
            let timestamp = self.tick();
            self.text_changes.push(TextChange {
                obj: id,
                map: TextMap::swap(land, from, into),
                timestamp,
                duration: if until_eot {
                    Duration::UntilEndOfTurn
                } else {
                    Duration::Permanent
                },
            });
            self.text_active = true;
            self.sync_text();
        }
    }
}
