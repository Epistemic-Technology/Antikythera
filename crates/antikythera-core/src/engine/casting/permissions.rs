//! Whether a player may cast a spell, play a card, or activate an ability
//! now (CR 601.3, 602.5, 305.1): timing and flash, the zone it would be
//! cast from, and the permissions permanents and effects give (the top of
//! a library, exile, a cast without paying). `priority_options` and
//! `activation_options` (`casting.rs`) list what these allow; `CastWay`
//! (`cast_way.rs`) records the permission a cast used. Permissions a
//! permanent gives cards in a hand or graveyard are in `grants`.

use super::ways::Weighed;
use super::{CostBasis, EffectCtx, Sources, Spend, without};
use crate::card::{AbilityDef, AbilityId, ActivatedKeyword, Keyword, Layout, SacCost};
use crate::decision::{Choice, GRANTED_PROTOTYPED, GRANTED_WHOLE};
use crate::ids::{ObjId, PlayerId};
use crate::state::{AltCast, BorrowedUse, GameState, StaticKinds, Zone};
use smallvec::SmallVec;

/// One permission to play the top card of a library
/// (`GameState::top_permissions`).
#[derive(Copy, Clone, Debug)]
#[allow(clippy::struct_excessive_bools)] // one per clause of the text
pub(in crate::engine) struct TopPerm {
    /// The permanent and ability giving it; `None` for one given until end
    /// of turn (`Effect::TopPermission`).
    pub src: Option<(ObjId, crate::card::AbilityId)>,
    /// "Once each turn": used up as a spell is cast by it.
    pub once: bool,
    /// "you may cast it as though it had flash".
    pub flash: bool,
    /// "pay life equal to its mana value rather than pay its mana cost".
    pub life: bool,
    /// "If you cast a creature spell this way, that creature enters with
    /// an additional +1/+1 counter on it."
    pub counter: bool,
    /// "by removing a counter from a creature you control in addition to
    /// paying their other costs".
    pub remove: bool,
    /// The least X with which the spell is one it covers: more than 0 where
    /// only X makes its mana value great enough ("spells with mana value 4
    /// or greater", Glarb, Calamity's Augur; CR 202.3e, 601.3).
    pub least_x: u32,
}

/// What permanents let a player do with one exiled card
/// (`GameState::exiled_permissions`).
#[derive(Clone, Debug)]
pub(in crate::engine) struct ExiledPermission {
    pub card: ObjId,
    /// Play it as a land.
    pub land: bool,
    /// The faces it may be cast as: itself, an Adventure or Omen, a split
    /// card's halves, a modal double-faced card's back.
    pub faces: SmallVec<[crate::card::CardRef; 3]>,
    /// The spell it is bestowed or prototyped, if it may be cast so (CR
    /// 702.103b, 718.3b).
    pub other: Option<crate::card::CardRef>,
    /// It may be cast face down (CR 702.37c).
    pub face_down: bool,
    /// "... and you may cast them as though they had flash".
    pub flash: bool,
}

impl ExiledPermission {
    fn none(card: ObjId) -> Self {
        ExiledPermission {
            card,
            land: false,
            faces: SmallVec::new(),
            other: None,
            face_down: false,
            flash: false,
        }
    }

    fn any(&self) -> bool {
        self.land || !self.faces.is_empty() || self.other.is_some() || self.face_down
    }
}

/// How a permission to cast a spell without paying its mana cost is used
/// (`GameState::free_cast_permission`).
#[derive(Copy, Clone, Debug)]
pub(in crate::engine) enum FreeUse {
    /// Nothing to record: any number of spells, or the next spell's
    /// permission, which casting the spell uses up.
    Any,
    /// A once-each-turn permission of this source and ability, recorded as
    /// used (`activated_once`).
    Once(ObjId, crate::card::AbilityId),
    /// One that names no zone, for a card another permission lets its
    /// player cast from where it is: that one is used too.
    Elsewhere,
}

/// The "can't" rules in force for one player at one priority (CR 101.2):
/// `GameState::prohibitions` finds them, `GameState::prohibited` judges a
/// priority action by them.
#[allow(clippy::struct_excessive_bools)] // one per rule
pub(in crate::engine) struct Prohibitions {
    /// "Can't play lands" this turn (`PlayerRuleKind::CantPlayLands`).
    lands_rule: bool,
    /// "Can't cast creature spells" this turn.
    creatures_rule: bool,
    /// "... they can't play cards from their hand" (Memory Vessel).
    no_hand: bool,
    /// A ban by name, by kind of spell or by zone may be in force.
    names: bool,
    /// "You can't play lands." (a static ability).
    lands_banned: bool,
    /// Can't play cards from the hand; can't cast spells from elsewhere
    /// (`play_from_bans`).
    hand_ban: bool,
    other_ban: bool,
    /// Can't cast spells now (`cast_forbidden`).
    cast_forbidden: bool,
    /// A spell with split second is on the stack (CR 702.61a).
    split_second: bool,
    /// Some player-level static ability is in play.
    statics: bool,
}

impl Prohibitions {
    /// Whether any rule may forbid something: without one, a listing is
    /// left as it is.
    #[inline]
    fn any(&self) -> bool {
        self.lands_rule
            || self.creatures_rule
            || self.no_hand
            || self.names
            || self.hand_ban
            || self.other_ban
            || self.cast_forbidden
            || self.split_second
            || self.statics
    }
}

/// A permission to play a card in exile with a counter on it
/// (`GameState::counter_plays`): the source, its ability and that ability's
/// terms, then whether it covers lands and whether it covers spells.
pub(super) type CounterPlay = (
    ObjId,
    crate::card::AbilityId,
    crate::card::PlayExiledMore,
    bool,
    bool,
);

impl GameState {
    /// The "can't" rules in force for `p` now (CR 101.2), found once for a
    /// priority listing; `prohibited` judges a choice by them.
    pub(in crate::engine) fn prohibitions(&self, p: PlayerId) -> Prohibitions {
        let rules = !self.player_rules.is_empty();
        let (hand_ban, other_ban) = if self.player_static_sources > 0 {
            self.play_from_bans(p)
        } else {
            (false, false)
        };
        let names = self.player_static_sources > 0
            || !self.name_rules.is_empty()
            || !self.hand_only_casts.is_empty()
            || !self.cast_bans.is_empty();
        Prohibitions {
            lands_rule: rules && self.player_rule(p, crate::card::PlayerRuleKind::CantPlayLands),
            creatures_rule: rules
                && self.player_rule(p, crate::card::PlayerRuleKind::CantCastCreatureSpells),
            no_hand: !self.rules.is_empty()
                && self.rule_in_force(crate::card::RuleKind::NoPlayFromHand),
            names,
            lands_banned: names && self.lands_banned(p),
            hand_ban,
            other_ban,
            cast_forbidden: self.cast_forbidden(p),
            split_second: self.split_second_on_stack(),
            statics: self.player_static_sources > 0,
        }
    }

    /// CR 101.2, 601.3: whether a "can't" rule that reads the spell keeps
    /// `p` from casting `card` from the zone it is in as a spell with
    /// `face`'s characteristics (CR 712.11c, 715.3a: the face being cast):
    /// "Players can't cast noncreature spells from graveyards or exile."
    /// (Soulless Jailer), "... from anywhere other than their hands",
    /// "Spells with the chosen name can't be cast." (Meddling Mage), "You
    /// can't cast noncreature spells.". The one test of these, for a
    /// priority action (`prohibited`) and for a cast an effect allows
    /// (`exile_castable_as`). `x_zero`: cast a way that makes X 0.
    pub(in crate::engine) fn spell_banned(
        &self,
        p: PlayerId,
        card: ObjId,
        face: crate::card::CardRef,
        x_zero: bool,
    ) -> bool {
        self.cast_from_banned_as(card, face)
            || self.cast_from_hand_only(card, p)
            || ((self.player_static_sources > 0
                || !self.name_rules.is_empty()
                || !self.cast_bans.is_empty())
                && (self.name_cant_be_cast(face, p) || self.spell_cant_be_cast(face, p, x_zero)))
    }

    /// Whether the priority action `c` casts a spell with {X} in its mana
    /// cost, `face`, a way that doesn't pay that cost: X is 0 (CR 107.3b).
    fn choice_x_zero(&self, p: PlayerId, c: &Choice, face: crate::card::CardRef) -> bool {
        self.pool.get(face).mana_cost.has_x()
            && self.way_of(p, c).is_some_and(|w| {
                w.alt.x_is_zero() && !(w.alt == AltCast::Granted && self.granted_emerge(w.card))
            })
    }

    /// The card the priority action `c` casts and the characteristics it
    /// is cast with (`CardRef`), which is what a rule about spells of a
    /// kind judges: the face or half chosen (CR 709.3a, 712.11c, 715.3a),
    /// the back face for disturb (712.8c), the Aura for bestow (702.103b),
    /// the prototype's mana cost, color, power, and toughness (718.3b),
    /// the 2/2 face down (708.2a). `None` for what casts no card.
    pub(in crate::engine) fn spell_cast_by(
        &self,
        c: &Choice,
    ) -> Option<(ObjId, crate::card::CardRef)> {
        let (id, face) = match *c {
            Choice::CastFace { card, face } if self.land_face(card, face).is_some() => return None,
            Choice::CastFaceAlt {
                card,
                face: GRANTED_WHOLE,
            } => (card, None),
            Choice::CastFaceAlt {
                card,
                face: GRANTED_PROTOTYPED,
            } => {
                let d = self.pool.get(self.objects.get(card)?.def);
                (card, Some(d.prototype_face?))
            }
            Choice::CastFace { card, face }
            | Choice::CastFaceAlt { card, face }
            | Choice::CastFaceFree { card, face }
            | Choice::CastHarmonize {
                card,
                face: Some(face),
                ..
            } => {
                let d = self.pool.get(self.objects.get(card)?.def);
                (card, Some(*d.faces.get(usize::from(face))?))
            }
            Choice::CastHarmonize { card, .. } => (card, None),
            Choice::Cast(id)
            | Choice::CastEvoke(id)
            | Choice::CastDash(id)
            | Choice::CastFree(id)
            | Choice::CastPermitted(id)
            | Choice::CastFlashback(id)
            | Choice::CastOffered { card: id, .. }
            | Choice::CastWarp(id)
            | Choice::CastSneak(id)
            | Choice::CastWebSlinging(id)
            | Choice::CastImpending(id) => (id, None),
            // Of a split card, its aftermath half.
            Choice::CastEscaped(id) => (id, self.aftermath_face(id)),
            Choice::CastBestow(id)
            | Choice::CastMutate(id)
            | Choice::CastOverload(id)
            | Choice::CastAwaken(id)
            | Choice::CastDisturb(id)
            | Choice::CastFreePrototyped(id)
            | Choice::CastAlt(id)
            | Choice::CastFaceDown(id) => {
                let o = self.objects.get(id)?;
                let d = self.pool.get(o.def);
                let face = match c {
                    Choice::CastBestow(_) => d.bestow_face,
                    Choice::CastMutate(_) => d.mutate_face,
                    Choice::CastOverload(_) => d.overload_face,
                    Choice::CastAwaken(_) => d.awaken_face,
                    Choice::CastDisturb(_) => d.faces.first().copied(),
                    Choice::CastFreePrototyped(_) => d.prototype_face,
                    // By its own alternative cost; one a permanent gives,
                    // or life off the library's top, casts the card.
                    Choice::CastAlt(_)
                        if d.alt_cost.is_some()
                            && (o.zone != Zone::Library
                                || !self.top_permissions(o.owner, id).iter().any(|t| t.life)) =>
                    {
                        d.prototype_face.or(d.cleave_face)
                    }
                    Choice::CastFaceDown(_) => Some(self.pool.face_down(matches!(
                        d.morph.as_deref(),
                        Some((_, crate::card::MorphKind::Disguise))
                    ))),
                    _ => None,
                };
                (id, face)
            }
            _ => return None,
        };
        let o = self.objects.get(id)?;
        // CR 702.127a: a split card in the graveyard is its aftermath half.
        let face = match face {
            None if o.zone == Zone::Graveyard && matches!(c, Choice::Cast(_)) => self
                .aftermath_index(id)
                .and_then(|i| self.pool.get(o.def).faces.get(usize::from(i)).copied()),
            f => f,
        };
        Some((id, face.unwrap_or(o.def)))
    }

    /// Leave out of a priority listing what a "can't" rule forbids `p`.
    #[inline]
    pub(in crate::engine) fn retain_permitted(&self, p: PlayerId, options: &mut Vec<Choice>) {
        // Nothing listed, nothing to forbid: at such a priority (most of
        // them: another player's turn, no instant in hand) the rules
        // aren't looked for.
        if options.is_empty() {
            return;
        }
        // What was just begun and reversed as illegal (CR 733.1).
        if self.any_just_reversed() {
            options.retain(|c| !self.just_reversed(c));
        }
        let pro = self.prohibitions(p);
        if pro.any() {
            options.retain(|c| !self.prohibited(p, &pro, c));
        }
    }

    /// Whether a "can't" rule forbids `p` the priority action `c` now
    /// (`prohibited`, finding the rules in force first): for a caller
    /// with one choice to judge.
    pub(in crate::engine) fn choice_prohibited(&self, p: PlayerId, c: &Choice) -> bool {
        let pro = self.prohibitions(p);
        pro.any() && self.prohibited(p, &pro, c)
    }

    /// CR 305.2b, 305.3, 101.2: whether `p` may play the land `card` as a
    /// spell or ability that lets them resolves: on their own turn, with a
    /// land play left, and no "can't" rule against it ("Players can't play
    /// lands", a banned name).
    pub(in crate::engine) fn may_play_land_resolving(&self, p: PlayerId, card: ObjId) -> bool {
        self.active_player == p
            && self.may_play_another_land(p)
            && !self.choice_prohibited(p, &Choice::PlayLand(card))
    }

    /// `may_play_land_resolving` for one land face of `card`: `land` is its
    /// front, or the back of a modal double-faced card (`land_back`; CR
    /// 712.12), which has a name of its own to be banned.
    pub(in crate::engine) fn may_play_land_face_resolving(
        &self,
        p: PlayerId,
        card: ObjId,
        land: crate::card::CardRef,
    ) -> bool {
        if self.objects.get(card).is_some_and(|o| o.def == land) {
            return self.may_play_land_resolving(p, card);
        }
        self.active_player == p
            && self.may_play_another_land(p)
            && !self.choice_prohibited(p, &Choice::CastFace { card, face: 0 })
    }

    /// Whether one of the rules `pro` forbids `p` the priority action `c`:
    /// playing a land, casting a spell by any way, or activating an
    /// ability. The one implementation of these prohibitions; a priority
    /// listing is filtered by it (`retain_permitted`).
    #[allow(clippy::too_many_lines)] // one block per rule
    fn prohibited(&self, p: PlayerId, pro: &Prohibitions, c: &Choice) -> bool {
        // Suspending a card takes being able to begin to cast it, so what
        // would keep it from being cast counts (CR 116.2f, 702.62c), split
        // second too (ruling on Teferi, Mage of Zhalfir).
        if let Choice::Suspend(id) = c {
            return self.prohibited(p, pro, &Choice::Cast(*id));
        }
        let objects = &self.objects;
        let in_hand = |id: &ObjId| self.in_own_hand(*id, p);
        // A "can't" effect on `p` this turn: land plays ("can't play
        // lands", CR 305.1) and casting creature spells ("can't cast
        // creature spells"; a face-down spell is a creature spell, CR
        // 708.4, and a bestowed one an Aura, CR 702.103b).
        if pro.lands_rule || pro.creatures_rule {
            let (lands, creatures) = (pro.lands_rule, pro.creatures_rule);
            let allowed = match c {
                Choice::PlayLand(_) => !lands,
                Choice::CastFace { card, face } if self.land_face(*card, *face).is_some() => !lands,
                c => {
                    !(creatures
                        && self.spell_cast_by(c).is_some_and(|(id, face)| {
                            let o = &self.objects[id];
                            if face == o.def {
                                self.card_types(o).contains(crate::card::CardType::Creature)
                            } else {
                                self.pool
                                    .get(face)
                                    .types_elsewhere()
                                    .contains(crate::card::CardType::Creature)
                            }
                        }))
                }
            };
            if !allowed {
                return true;
            }
        }
        // "... they can't play cards from their hand" (Memory Vessel).
        if pro.no_hand {
            let allowed = match c {
                Choice::PlayLand(id)
                | Choice::Cast(id)
                | Choice::CastEvoke(id)
                | Choice::CastDash(id)
                | Choice::CastFree(id)
                | Choice::CastFreePrototyped(id)
                | Choice::CastPermitted(id)
                | Choice::CastFlashback(id)
                | Choice::CastEscaped(id)
                | Choice::CastOffered { card: id, .. }
                | Choice::CastWarp(id)
                | Choice::CastSneak(id)
                | Choice::CastWebSlinging(id)
                | Choice::CastImpending(id)
                | Choice::CastHarmonize { card: id, .. }
                | Choice::CastAlt(id)
                | Choice::CastFaceDown(id)
                | Choice::CastBestow(id)
                | Choice::CastMutate(id)
                | Choice::CastOverload(id)
                | Choice::CastAwaken(id) => !in_hand(id),
                Choice::CastFace { card, .. }
                | Choice::CastFaceAlt { card, .. }
                | Choice::CastFaceFree { card, .. } => !in_hand(card),
                _ => true,
            };
            if !allowed {
                return true;
            }
        }
        // "Spells with the chosen name can't be cast." (CR 201.3); "lands
        // with the chosen name can't be played" (Conjurer's Ban).
        if pro.names {
            let unplayable = |def: crate::card::CardRef| {
                pro.lands_banned || !self.name_rules.is_empty() && self.name_cant_be_played(def, p)
            };
            let allowed = match c {
                // "Permanent cards in graveyards can't enter the battlefield."
                // (Soulless Jailer): playing a land puts it there (CR
                // 116.2a), so it can't be played (CR 101.2).
                Choice::PlayLand(id) => !self
                    .objects
                    .get(*id)
                    .is_some_and(|o| unplayable(o.def) || self.enter_banned(*id)),
                Choice::CastFace { card, face } if self.land_face(*card, *face).is_some() => {
                    !self.objects.get(*card).is_some_and(|o| {
                        self.enter_banned(*card)
                            || self
                                .pool
                                .get(o.def)
                                .faces
                                .get(usize::from(*face))
                                .is_some_and(|f| unplayable(*f))
                    })
                }
                // CR 708.2a, 708.4: a face-down spell is a colorless
                // creature spell with no name and mana value 0, and is
                // judged as that: no ban by name reaches it, while "You
                // can't cast creature spells." (Steel Golem), a ban by
                // mana value (Void Winnower: 0 is even) and a ban on
                // casting from its zone (Grafdigger's Cage, off the
                // top of the library) do.
                Choice::CastFaceDown(_) => !self.spell_cast_by(c).is_some_and(|(id, face)| {
                    self.cast_from_banned_as(id, face)
                        || self.cast_from_hand_only(id, p)
                        || ((self.player_static_sources > 0 || !self.cast_bans.is_empty())
                            && self.spell_cant_be_cast(face, p, false))
                }),
                c => !self.spell_cast_by(c).is_some_and(|(id, face)| {
                    self.spell_banned(p, id, face, self.choice_x_zero(p, c, face))
                }),
            };
            if !allowed {
                return true;
            }
        }
        // "Your opponents can't cast spells from anywhere other than their
        // hands.", "You can't play lands or cast spells from your hand."
        // (CR 601.3, 305.1).
        if pro.hand_ban || pro.other_ban {
            let (hand, other) = (pro.hand_ban, pro.other_ban);
            let banned =
                |id: &ObjId| objects.contains_key(*id) && if in_hand(id) { hand } else { other };
            let allowed = match c {
                Choice::PlayLand(id) => !(hand && in_hand(id)),
                Choice::CastFace { card, face } if self.land_face(*card, *face).is_some() => {
                    !(hand && in_hand(card))
                }
                Choice::Cast(id)
                | Choice::CastEvoke(id)
                | Choice::CastDash(id)
                | Choice::CastFree(id)
                | Choice::CastFreePrototyped(id)
                | Choice::CastPermitted(id)
                | Choice::CastFlashback(id)
                | Choice::CastEscaped(id)
                | Choice::CastOffered { card: id, .. }
                | Choice::CastWarp(id)
                | Choice::CastSneak(id)
                | Choice::CastWebSlinging(id)
                | Choice::CastImpending(id)
                | Choice::CastHarmonize { card: id, .. }
                | Choice::CastAlt(id)
                | Choice::CastFaceDown(id)
                | Choice::CastBestow(id)
                | Choice::CastMutate(id)
                | Choice::CastOverload(id)
                | Choice::CastAwaken(id)
                | Choice::CastDisturb(id) => !banned(id),
                Choice::CastFace { card, .. }
                | Choice::CastFaceAlt { card, .. }
                | Choice::CastFaceFree { card, .. } => !banned(card),
                _ => true,
            };
            if !allowed {
                return true;
            }
        }
        // "Your opponents can't cast spells during your turn.", "Each
        // player can't cast more than one spell each turn." (CR 101.2).
        if pro.cast_forbidden {
            let allowed = match c {
                Choice::CastFace { card, face } => self.land_face(*card, *face).is_some(),
                Choice::Cast(_)
                | Choice::CastEvoke(_)
                | Choice::CastDash(_)
                | Choice::CastFree(_)
                | Choice::CastFreePrototyped(_)
                | Choice::CastPermitted(_)
                | Choice::CastFlashback(_)
                | Choice::CastEscaped(_)
                | Choice::CastOffered { .. }
                | Choice::CastWarp(_)
                | Choice::CastSneak(_)
                | Choice::CastImpending(_)
                | Choice::CastWebSlinging(_)
                | Choice::CastHarmonize { .. }
                | Choice::CastAlt(_)
                | Choice::CastBestow(_)
                | Choice::CastMutate(_)
                | Choice::CastOverload(_)
                | Choice::CastAwaken(_)
                | Choice::CastFaceAlt { .. }
                | Choice::CastFaceFree { .. }
                | Choice::CastDisturb(_)
                | Choice::CastFaceDown(_) => false,
                _ => true,
            };
            if !allowed {
                return true;
            }
        }
        // CR 702.61a: with a split second spell on the stack, no spells
        // are cast and no abilities other than mana abilities activated;
        // special actions remain (CR 702.61b), and passing.
        if pro.split_second
            && !matches!(c, Choice::Activate { ability, .. }
                if matches!(self.pool.ability(*ability),
                    AbilityDef::Activated(a) if a.is_mana_ability()))
            && !matches!(
                c,
                Choice::TurnFaceUp(_)
                    | Choice::Unlock { .. }
                    | Choice::IgnoreSearchBan(_)
                    | Choice::Foretell(_)
                    | Choice::Plot(_)
                    | Choice::TapForMana { .. }
                    | Choice::Pass
            )
        {
            return true;
        }
        // "Your opponents can't play land cards from graveyards." (Tomik,
        // Distinguished Advokist).
        pro.statics
            && matches!(c, Choice::PlayLand(id)
                if self.objects.get(*id).is_some_and(|o| o.zone == Zone::Graveyard))
            && self.player_statics().any(|(who, k)| {
                who != p && k == crate::card::PlayerStaticKind::OpponentsNoGraveyardLands
            })
    }

    /// CR 702.61a: whether a spell with split second is on the stack (not
    /// an ability of a card that has it: Quagnoth's discard trigger).
    #[inline]
    pub(in crate::engine) fn split_second_on_stack(&self) -> bool {
        !self.stack.is_empty()
            && self.stack.iter().any(|s| {
                self.objects.get(*s).is_some_and(|o| {
                    if o.ability.is_some() {
                        return false;
                    }
                    self.pool
                        .get(o.def)
                        .keywords
                        .contains(crate::card::Keyword::SplitSecond)
                        // "Instant and sorcery spells you control have
                        // split second."
                        || (((self.pool.stack_grants && self.cost_change_sources > 0)
                            || !self.spell_gains.is_empty())
                            && self
                                .stack_spell_keywords(*s)
                                .contains(crate::card::Keyword::SplitSecond))
                })
            })
    }

    /// For the legality check (`engine/legality.rs`): whether a timing
    /// rule or a prohibition (`choice_prohibited`) keeps `p` from playing
    /// the land `id`, or casting the card `id` for its mana cost, from
    /// their hand now, whatever they could pay and target.
    pub(in crate::engine) fn hand_action_barred(&self, p: PlayerId, id: ObjId) -> bool {
        let def = self.pool.get(self.objects[id].def);
        let sorcery_timing = self.sorcery_time(p, None);
        if def.is_land() {
            return !sorcery_timing
                || !self.may_play_another_land(p)
                || self.choice_prohibited(p, &Choice::PlayLand(id));
        }
        // A split card is cast as one of its halves (CR 709.3); a card
        // with no mana cost can't be cast for it (CR 202.1b).
        def.layout == crate::card::Layout::Split
            || def.no_mana_cost
            || self.graveyard_only_elsewhere(def, id)
            // Carrying a cast out pays what it can of an additional cost:
            // whether it can be paid is the offer's test alone.
            || !self.additional_payable(p, &def.additional, id)
            || !self.timing_ok(p, def, id, sorcery_timing)
            || self.cast_just_reversed(id)
            || self.choice_prohibited(p, &Choice::Cast(id))
    }

    /// Offers the ways of its own to cast `p`'s playable card `id` besides
    /// its mana cost: evoke, "rather than pay this spell's mana cost", dash
    /// and the like. They go with any permission to cast the card that
    /// doesn't say how it is paid for (CR 118.9a, 601.2b), from exile or the
    /// top of a library as from the hand; warp only `from_hand` (CR
    /// 702.185a).
    #[inline(never)]
    #[allow(clippy::too_many_arguments)] // the parts precomputed once per listing
    pub(super) fn own_way_options(
        &self,
        p: PlayerId,
        id: ObjId,
        from_hand: bool,
        sorcery_timing: bool,
        sources: &Sources,
        changers: &[ObjId],
        options: &mut Vec<Choice>,
    ) {
        let def = self.pool.get(self.objects[id].def);
        if !def.other_casts || (!from_hand && def.is_land()) {
            return;
        }
        // Listed already, by another permission.
        if !from_hand
            && options.iter().any(|c| match c {
                Choice::CastAlt(x) => *x == id && def.alt_cost.is_some(),
                Choice::CastOffered { card: x, .. }
                | Choice::CastEvoke(x)
                | Choice::CastDash(x)
                | Choice::CastWebSlinging(x)
                | Choice::CastImpending(x)
                | Choice::CastBestow(x)
                | Choice::CastMutate(x)
                | Choice::CastOverload(x)
                | Choice::CastAwaken(x)
                | Choice::CastSneak(x) => *x == id,
                _ => false,
            })
        {
            return;
        }
        // CR 702.74a: cast for the evoke cost instead, with the card's
        // usual timing (flash: Briarhorn).
        if def.evoke.is_some()
            && self.permanent_timing_ok(p, def, id, sorcery_timing)
            && self.basis_payable(
                &CostBasis {
                    evoked: true,
                    ..self.offer_basis(p, id, def, AltCast::None)
                },
                sources,
                changers,
            )
            && self.targets_available(p, def.unkicked_cast_targets(), Some(id))
        {
            options.push(Choice::CastEvoke(id));
        }
        // CR 118.9: an alternative cost of the card's own.
        if def.alt_cost.is_some()
            && self.alt_castable(p, def, id, sorcery_timing, sources, changers)
        {
            options.push(Choice::CastAlt(id));
        }
        if def.offering.is_some() {
            self.offering_options(p, id, sources, changers, options);
        }
        // CR 702.109a: cast for the dash cost instead.
        if def.dash.is_some()
            && self.permanent_timing_ok(p, def, id, sorcery_timing)
            && self.alt_payable(p, id, def, AltCast::Dash, sources, changers)
            && self.targets_available(p, def.unkicked_cast_targets(), Some(id))
        {
            options.push(Choice::CastDash(id));
        }
        // CR 702.185a: cast for the warp cost instead.
        if from_hand
            && def.warp.is_some()
            && self.warp_castable(p, def, id, sorcery_timing, sources, changers)
        {
            options.push(Choice::CastWarp(id));
        }
        // CR 702.190a: cast for the sneak cost during its controller's
        // declare blockers step, an unblocked attacker to return.
        if def.sneak.is_some() && self.sneak_castable(p, def, id, sources) {
            options.push(Choice::CastSneak(id));
        }
        // CR 702.188a: cast for the web-slinging cost, a tapped
        // creature to return.
        if def.web_slinging.is_some()
            && self.web_slinging_castable(p, def, id, sorcery_timing, sources)
        {
            options.push(Choice::CastWebSlinging(id));
        }
        // CR 702.176a: cast for the impending cost.
        if def.impending.is_some()
            && self.permanent_timing_ok(p, def, id, sorcery_timing)
            && self.alt_payable(p, id, def, AltCast::Impending, sources, changers)
            && self.targets_available(p, def.unkicked_cast_targets(), Some(id))
        {
            options.push(Choice::CastImpending(id));
        }
        // CR 702.103a: cast for the bestow cost, as an Aura spell.
        if let Some(face) = def.bestow_face
            && self.bestow_castable(p, def, face, id, sorcery_timing, sources, changers)
        {
            options.push(Choice::CastBestow(id));
        }
        // CR 702.140a: cast for the mutate cost, as a mutating
        // creature spell.
        if let Some(face) = def.mutate_face
            && self.mutate_castable(p, def, face, id, sorcery_timing, sources, changers)
        {
            options.push(Choice::CastMutate(id));
        }
        // CR 702.96a: cast for the overload cost, without targets.
        if let Some(face) = def.overload_face
            && self.overload_castable(p, def, face, id, sorcery_timing, sources, changers)
        {
            options.push(Choice::CastOverload(id));
        }
        // CR 702.113a: cast for the awaken cost.
        if let Some(face) = def.awaken_face
            && self.awaken_castable(p, def, face, id, sorcery_timing, sources, changers)
        {
            options.push(Choice::CastAwaken(id));
        }
    }

    /// `own_way_options` by a permission that covers only some spells: the
    /// ways `ok` allows, asked of the bestowed Aura or the prototype a way
    /// casts (CR 702.103b, 718.3b), `None` for the card's own
    /// characteristics (CR 601.3e).
    #[allow(clippy::too_many_arguments)] // the parts precomputed once per listing
    pub(super) fn own_ways_where(
        &self,
        p: PlayerId,
        id: ObjId,
        sorcery_timing: bool,
        sources: &Sources,
        changers: &[ObjId],
        options: &mut Vec<Choice>,
        ok: impl Fn(Option<crate::card::CardRef>) -> bool,
    ) {
        let def = self.pool.get(self.objects[id].def);
        if !def.other_casts {
            return;
        }
        let mut ways = Vec::new();
        self.own_way_options(p, id, false, sorcery_timing, sources, changers, &mut ways);
        ways.retain(|c| {
            let face = match c {
                Choice::CastBestow(_) => def.bestow_face,
                Choice::CastAlt(_) => def.prototype_face,
                _ => None,
            };
            !options.contains(c) && ok(face)
        });
        options.append(&mut ways);
    }

    /// Every way to cast `p`'s card `id`, outside their hand, by a
    /// permission to cast or play it that leaves its costs open (CR 601.2b,
    /// 601.3): as the card itself, as another face that is a spell of its
    /// own (CR 709.3, 712.11b, 715.3, 720.3), and each for the alternative
    /// costs the card or a permanent gives it (CR 118.9a). Not what only a
    /// card in a hand or a graveyard has: fused halves (CR 702.102a), warp
    /// (CR 702.185a), an aftermath half (CR 702.127a). `allows`: whether the
    /// permission covers the spell with the characteristics of that face
    /// (CR 601.3e), `None` for the card's own. Casting it face down and
    /// playing it as a land are the caller's to offer.
    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)] // the parts precomputed once per listing
    pub(in crate::engine) fn every_way_options(
        &self,
        p: PlayerId,
        id: ObjId,
        sorcery_timing: bool,
        sources: &Sources,
        changers: &[ObjId],
        allows: impl Fn(Option<crate::card::CardRef>) -> bool,
        options: &mut Vec<Choice>,
    ) {
        let main = self.objects[id].def;
        let def = self.pool.get(main);
        for face in self.effect_cast_faces(id) {
            let (way, covered) = if face == main {
                (Choice::Cast(id), None)
            } else {
                let i = def.faces.iter().position(|f| *f == face).unwrap_or(0);
                let face_way = Choice::CastFace {
                    card: id,
                    face: u8::try_from(i).unwrap_or(0),
                };
                (face_way, Some(face))
            };
            let d = self.pool.get(face);
            // CR 702.127a: an aftermath half has its own way.
            if d.is_land()
                || (covered.is_some() && d.keywords.contains(Keyword::Aftermath))
                || options.contains(&way)
                || !allows(covered)
            {
                continue;
            }
            let castable = || self.castable(p, d, id, sorcery_timing, sources, changers);
            if covered.map_or_else(castable, |f| self.as_face(id, f, castable)) {
                options.push(way);
            }
        }
        // Without paying its mana cost, by a permission that names no zone
        // (Fires of Invention).
        if self.casts_free(p) {
            let face = |i: usize| def.prototype_face.or_else(|| def.faces.get(i).copied());
            self.free_elsewhere_options(
                p,
                id,
                sorcery_timing,
                |i| allows(i.and_then(face)),
                options,
            );
        }
        if self.pool.alt_grants && !changers.is_empty() {
            self.granted_alt_faces(
                p,
                id,
                sorcery_timing,
                sources,
                changers,
                |i| !(def.layout == Layout::Split && i >= 2) && allows(Some(def.faces[i])),
                options,
            );
            if def.layout != Layout::Split {
                self.granted_alt_options(
                    p,
                    def,
                    id,
                    sorcery_timing,
                    sources,
                    changers,
                    |prototyped| allows(def.prototype_face.filter(|_| prototyped)),
                    options,
                );
            }
        }
        if !def.is_land() {
            self.own_ways_where(p, id, sorcery_timing, sources, changers, options, allows);
        }
    }

    /// CR 118.9a, 601.3e: the ways of its own to cast `top`, the top card
    /// of `p`'s library, by a permission that covers the spell each would
    /// be and leaves the cost open. X is 0 then, so a permission that needs
    /// more doesn't do.
    #[cold]
    #[inline(never)]
    pub(super) fn top_way_options(
        &self,
        p: PlayerId,
        top: ObjId,
        sorcery_timing: bool,
        sources: &Sources,
        changers: &[ObjId],
        options: &mut Vec<Choice>,
    ) {
        // `CastAlt` of a library card is paying life when a permission says
        // so (`way_of`).
        let life = self.top_permissions(p, top).iter().any(|t| t.life);
        let by = |face, flash: bool| {
            self.top_permissions_as(p, top, face)
                .iter()
                .any(|t| !t.life && t.least_x == 0 && (t.flash || !flash))
        };
        // At instant speed too, by a permission that gives flash.
        for flash in [false, true] {
            if flash && sorcery_timing {
                break;
            }
            let mut ways = Vec::new();
            self.own_ways_where(
                p,
                top,
                sorcery_timing || flash,
                sources,
                changers,
                &mut ways,
                |face| by(face, flash),
            );
            ways.retain(|c| {
                !(options.contains(c)
                    || life && matches!(c, Choice::CastAlt(_))
                    || matches!(*c, Choice::CastFaceAlt { card, face }
                        if self.top_face_for_life(p, card, face)))
            });
            options.append(&mut ways);
        }
    }

    /// Whether `Choice::CastFaceAlt` of `card`'s other face number `face`
    /// means paying life for it: `card` is on top of `p`'s library, with a
    /// permission to (Bolas's Citadel; CR 118.9, 715.3).
    pub(in crate::engine) fn top_face_for_life(&self, p: PlayerId, card: ObjId, face: u8) -> bool {
        let o = &self.objects[card];
        o.zone == Zone::Library
            && self
                .pool
                .get(o.def)
                .faces
                .get(usize::from(face))
                .is_some_and(|f| {
                    self.top_permissions_as(p, card, Some(*f))
                        .iter()
                        .any(|t| t.life)
                })
    }

    /// CR 702.103a: whether `p` could cast the card `id` for its bestow
    /// cost, as the Aura `face` targeting a creature.
    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)] // the parts precomputed once per listing
    pub(super) fn bestow_castable(
        &self,
        p: PlayerId,
        def: &crate::card::CardDef,
        face_ref: crate::card::CardRef,
        id: ObjId,
        sorcery_timing: bool,
        sources: &Sources,
        changers: &[ObjId],
    ) -> bool {
        let face = self.pool.get(face_ref);
        // CR 702.103b: only what it is bestowed says whether it can be
        // cast: flash given to creature spells (Prophet of Kruphix) doesn't
        // cover it, flash given to Aura spells does (CR 601.3b).
        if def.bestow.is_none() || !self.permanent_timing_ok(p, face, id, sorcery_timing) {
            return false;
        }
        // "Bestow—{R}, Collect evidence 6." (Detective's Phoenix).
        (def.bestow_evidence == 0 || self.evidence_payable(p, u32::from(def.bestow_evidence), id))
            && self.alt_payable(p, id, face, AltCast::Bestow, sources, changers)
            // Judged as the Aura spell it will be, not a creature (CR
            // 702.103b): protection from creatures doesn't stop it.
            && self.as_face(id, face_ref, || {
                self.targets_available(p, face.unkicked_cast_targets(), Some(id))
            })
    }

    /// CR 702.140a: whether `p` could cast the card `id` (in their hand,
    /// or their graveyard with "You may cast this card from your
    /// graveyard using its mutate ability") for its mutate cost now, as
    /// the mutating creature spell `face`, with a target for it.
    #[allow(clippy::too_many_arguments)] // the parts precomputed once per listing
    #[cold]
    #[inline(never)]
    pub(super) fn mutate_castable(
        &self,
        p: PlayerId,
        def: &crate::card::CardDef,
        face_ref: crate::card::CardRef,
        id: ObjId,
        sorcery_timing: bool,
        sources: &Sources,
        changers: &[ObjId],
    ) -> bool {
        if def.mutate.is_none() || !self.permanent_timing_ok(p, def, id, sorcery_timing) {
            return false;
        }
        let face = self.pool.get(face_ref);
        self.alt_payable(p, id, face, AltCast::Mutate, sources, changers)
            && self.targets_available(p, face.unkicked_cast_targets(), Some(id))
    }

    /// Whether `p` could cast the card `id` for its overload cost now
    /// (CR 702.96a): as the spell `face`, which has no targets.
    #[allow(clippy::too_many_arguments)] // the parts precomputed once per listing
    #[cold]
    #[inline(never)]
    pub(super) fn overload_castable(
        &self,
        p: PlayerId,
        def: &crate::card::CardDef,
        face_ref: crate::card::CardRef,
        id: ObjId,
        sorcery_timing: bool,
        sources: &Sources,
        changers: &[ObjId],
    ) -> bool {
        if def.overload.is_none() || !self.timing_ok(p, def, id, sorcery_timing) {
            return false;
        }
        let face = self.pool.get(face_ref);
        self.alt_payable(p, id, face, AltCast::Overload, sources, changers)
    }

    /// CR 702.113a: whether `p` could cast `def` for its awaken cost now,
    /// with a land they control to target and the spell's own targets.
    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)] // the parts precomputed once per listing
    pub(super) fn awaken_castable(
        &self,
        p: PlayerId,
        def: &crate::card::CardDef,
        face_ref: crate::card::CardRef,
        id: ObjId,
        sorcery_timing: bool,
        sources: &Sources,
        changers: &[ObjId],
    ) -> bool {
        if def.awaken.is_none() || !self.timing_ok(p, def, id, sorcery_timing) {
            return false;
        }
        let face = self.pool.get(face_ref);
        self.targets_available(p, face.cast_targets(), Some(id))
            && self.alt_payable(p, id, face, AltCast::Awaken, sources, changers)
    }

    /// CR 702.146a: whether `p` could cast `def` (the card `id`, in their
    /// graveyard) transformed for its disturb cost now: the back face's
    /// timing and targets.
    #[cold]
    #[inline(never)]
    pub(super) fn disturb_castable(
        &self,
        p: PlayerId,
        def: &crate::card::CardDef,
        id: ObjId,
        sorcery_timing: bool,
        sources: &Sources,
        changers: &[ObjId],
    ) -> bool {
        let (Some(_), Some(face_ref)) = (&def.disturb, def.faces.first().copied()) else {
            return false;
        };
        let face = self.pool.get(face_ref);
        if !self.timing_ok(p, face, id, sorcery_timing) {
            return false;
        }
        // Judged as its back face, which the spell is (CR 712.8c).
        self.as_face(id, face_ref, || {
            self.targets_available(p, face.cast_targets(), Some(id))
        }) && self.alt_payable(p, id, face, AltCast::Disturb, sources, changers)
    }

    /// CR 702.180a: the ways `p` may cast `id` from their graveyard for
    /// its harmonize cost now, its own or (`given`) one given to it: tapping
    /// no creature, or one untapped creature they control (its power off the
    /// generic mana, and it no longer a mana source), each if the rest can
    /// be paid. A split card is cast as one half, and a card given harmonize
    /// also as another face it has (CR 709.3, 712.11b).
    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)] // the parts precomputed once per listing
    pub(super) fn harmonize_options(
        &self,
        p: PlayerId,
        id: ObjId,
        given: bool,
        sorcery_timing: bool,
        sources: &Sources,
        changers: &[ObjId],
        options: &mut Vec<Choice>,
    ) {
        let def = self.pool.get(self.objects[id].def);
        let split = def.layout == Layout::Split && def.faces.len() >= 2;
        if !split {
            self.harmonize_face_options(
                p,
                (id, None, given && def.harmonize.is_some()),
                sorcery_timing,
                sources,
                changers,
                options,
            );
        }
        if !given
            || !matches!(
                def.layout,
                Layout::Split | Layout::Adventure | Layout::Omen | Layout::ModalDfc
            )
        {
            return;
        }
        for (i, f) in def.faces.iter().take(2).enumerate() {
            if self.pool.get(*f).is_land() {
                continue;
            }
            self.as_face(id, *f, || {
                self.harmonize_face_options(
                    p,
                    (id, u8::try_from(i).ok(), false),
                    sorcery_timing,
                    sources,
                    changers,
                    options,
                );
            });
        }
    }

    /// `harmonize_options` for the card as one face (its number; `None`: the
    /// card itself), and whether for a cost given to it beside its own.
    #[allow(clippy::too_many_arguments)] // as `harmonize_options`
    fn harmonize_face_options(
        &self,
        p: PlayerId,
        (id, face, given): (ObjId, Option<u8>, bool),
        sorcery_timing: bool,
        sources: &Sources,
        changers: &[ObjId],
        options: &mut Vec<Choice>,
    ) {
        let main = self.pool.get(self.objects[id].def);
        let def = match face {
            Some(i) => self.pool.get(main.faces[usize::from(i)]),
            None => main,
        };
        let alt = if given {
            AltCast::GrantedHarmonize
        } else {
            AltCast::Harmonize
        };
        // CR 118.6: a cost given to it is its mana cost.
        if (given || def.harmonize.is_none()) && def.no_mana_cost
            || !self.timing_ok(p, def, id, sorcery_timing)
            || !self.additional_payable(p, &def.additional, id)
        {
            return;
        }
        let targets_ok = match def.modes() {
            Some(modes) => modes
                .iter()
                .any(|m| self.as_spell(Some(id), || self.mode_targets_available(p, m, Some(id)))),
            None => self.targets_available(p, def.unkicked_cast_targets(), Some(id)),
        };
        if !targets_ok {
            return;
        }
        // As it is cast: exiled as it leaves the stack (CR 702.180a).
        let b = CostBasis {
            flashback: true,
            ..self.offer_basis(p, id, def, alt)
        };
        let way = |tap: Option<ObjId>| Choice::CastHarmonize {
            card: id,
            tap,
            face,
            given,
        };
        if self.basis_payable(&b, sources, changers) {
            options.push(way(None));
        }
        let tappers: Vec<(ObjId, i16)> = self
            .creatures_of(p)
            .filter(|c| !self.objects[*c].tapped)
            .filter_map(|c| Some((c, self.characteristics(c)?.power)))
            .collect();
        for (c, power) in tappers {
            let less = u32::try_from(power).unwrap_or(0);
            if self.basis_payable(&CostBasis { less, ..b }, &without(sources, &[c]), changers) {
                options.push(way(Some(c)));
            }
        }
    }

    /// Whether `p` could cast `def` (the card `id`, or one of its faces)
    /// now for its mana cost: timing, the cost payment will charge
    /// (`basis_payable`), and targets (CR 601.2).
    #[inline]
    pub(super) fn castable(
        &self,
        p: PlayerId,
        def: &crate::card::CardDef,
        id: ObjId,
        sorcery_timing: bool,
        sources: &Sources,
        changers: &[ObjId],
    ) -> bool {
        self.castable_with(p, def, id, sorcery_timing, sources, changers, 0)
    }

    /// `castable`, with an X of at least `x`.
    #[allow(clippy::too_many_arguments)] // the castable arguments and X
    fn castable_with(
        &self,
        p: PlayerId,
        def: &crate::card::CardDef,
        id: ObjId,
        sorcery_timing: bool,
        sources: &Sources,
        changers: &[ObjId],
        x: u32,
    ) -> bool {
        // CR 118.6: no mana cost is a cost that can't be paid.
        if def.no_mana_cost || self.graveyard_only_elsewhere(def, id) {
            return false;
        }
        if !self.timing_ok(p, def, id, sorcery_timing) {
            return false;
        }
        let b = CostBasis {
            x,
            ..self.offer_basis(p, id, def, AltCast::None)
        };
        if !self.basis_payable(&b, sources, changers) {
            return false;
        }
        // A spree or tiered spell's mode, with its targets, was judged
        // with its cost (CR 702.172a, 702.183a).
        if (!def.spree.is_empty() || !def.tiered.is_empty()) && def.modes().is_some() {
            return true;
        }
        self.way_targets_available(&b) && self.x_targets_payable(&b, sources, changers)
    }

    /// "You may cast this card from your graveyard, but not from anywhere
    /// else." (Haakon, Stromgald Scourge): `id` is elsewhere.
    fn graveyard_only_elsewhere(&self, def: &crate::card::CardDef, id: ObjId) -> bool {
        def.graveyard_cast.as_ref().is_some_and(|g| g.only)
            && self
                .objects
                .get(id)
                .is_some_and(|o| o.zone != Zone::Graveyard)
    }

    /// `castable` for a card given flashback {0} until end of turn: its
    /// usual timing, cast with flashback without paying its mana cost.
    #[cold]
    #[inline(never)]
    pub(super) fn free_flashback_castable(
        &self,
        p: PlayerId,
        def: &crate::card::CardDef,
        id: ObjId,
        sorcery_timing: bool,
        sources: &Sources,
        changers: &[ObjId],
    ) -> bool {
        if !self.timing_ok(p, def, id, sorcery_timing) {
            return false;
        }
        let b = CostBasis {
            flashback: true,
            ..self.offer_basis(p, id, def, AltCast::Free)
        };
        self.basis_payable(&b, sources, changers) && self.way_targets_available(&b)
    }

    #[cold]
    #[inline(never)]
    pub(super) fn face_down_option(
        &self,
        p: PlayerId,
        id: ObjId,
        sorcery_timing: bool,
        sources: &Sources,
        options: &mut Vec<Choice>,
    ) {
        // CR 702.37c, 708.4: a 2/2 creature spell for {3}, taxed as one.
        // (`offer_basis` knows the face-down definition).
        let face = self.pool.get(self.pool.face_down(false));
        // CR 601.3b: a flash permission is judged on the spell as it
        // would be cast, a colorless creature spell with no name.
        if !self.permanent_timing_ok(p, face, id, sorcery_timing) {
            return;
        }
        let b = self.offer_basis(p, id, face, AltCast::None);
        if self.basis_payable(&b, sources, &self.cost_changers()) {
            options.push(Choice::CastFaceDown(id));
        }
    }

    /// CR 712.11b, 712.12: a modal double-faced card's back face, played
    /// as a land with the land play's timing and allowance, or cast as a
    /// spell judged by that face alone (CR 712.11c).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn back_face_option(
        &self,
        p: PlayerId,
        id: ObjId,
        back: crate::card::CardRef,
        sorcery_timing: bool,
        sources: &Sources,
        changers: &[ObjId],
        options: &mut Vec<Choice>,
    ) {
        let face = self.pool.get(back);
        let ok = if face.is_land() {
            sorcery_timing && self.may_play_another_land(p)
        } else {
            self.as_face(id, back, || {
                self.castable(p, face, id, sorcery_timing, sources, changers)
            })
        };
        if ok {
            options.push(Choice::CastFace { card: id, face: 0 });
        }
    }

    /// CR 722.3c: the prepared permanents' controller may cast a copy of
    /// each one's prepare spell, offered as casting that face of it.
    #[cold]
    #[inline(never)]
    pub(super) fn prepared_options(
        &self,
        p: PlayerId,
        sorcery_timing: bool,
        sources: &Sources,
        changers: &[ObjId],
        options: &mut Vec<Choice>,
    ) {
        for id in self.permanents_of(p) {
            if !self.objects[id].prepared() {
                continue;
            }
            let Some(face) = self.prepare_spell(id) else {
                continue;
            };
            let def = self.pool.get(face);
            if self.castable(p, def, id, sorcery_timing, sources, changers) {
                options.push(Choice::CastFace { card: id, face: 0 });
            }
            // CR 118.9: the copy for an alternative cost a permanent gives
            // (Fist of Suns).
            if self.pool.alt_grants
                && !changers.is_empty()
                && self.as_face(id, face, || {
                    self.granted_alt_castable(p, def, id, sorcery_timing, sources, changers)
                })
            {
                options.push(Choice::CastFaceAlt { card: id, face: 0 });
            }
        }
    }

    /// Suspend (CR 702.62a: whenever the card could be cast), foretell
    /// (CR 702.143a: any time during its owner's turn), and plot (CR
    /// 702.170a: at sorcery speed) from the hand.
    #[cold]
    #[inline(never)]
    pub(super) fn exile_actions(
        &self,
        p: PlayerId,
        id: ObjId,
        sorcery_timing: bool,
        sources: &Sources,
        options: &mut Vec<Choice>,
    ) {
        let def = self.pool.get(self.objects[id].def);
        if let Some((n, cost)) = def.suspend.as_deref()
            && self.timing_ok(p, def, id, sorcery_timing)
            && self.payable_for(
                p,
                sources,
                // "Suspend X—{X}{G}{G}. X can't be 0." (`n` 0): X of 1.
                &self.special_cost(p, cost.requirements(u32::from(*n == 0))),
                Spend::Special(crate::card::SpendWays::default()),
            )
        {
            options.push(Choice::Suspend(id));
        }
        if def.foretell.is_some()
            && (p == self.active_player || self.foretell_any_turn(p))
            && self.payable_for(
                p,
                sources,
                &self.foretell_cost(p).requirements(0),
                Spend::Foretell,
            )
        {
            options.push(Choice::Foretell(id));
        }
        // CR 702.170a: plot, any time its owner could cast a sorcery.
        if let Some(cost) = def.plot.as_deref()
            && sorcery_timing
            && self.payable_for(
                p,
                sources,
                &self.plot_requirements(p, cost),
                Spend::Special(crate::card::SpendWays::default()),
            )
        {
            options.push(Choice::Plot(id));
        }
    }

    /// Permanents with a static ability that changes what spells cost.
    /// CR 601.3, 305.1: the permissions `p` has to play `card`, the top
    /// card of their library: from permanents they control
    /// (`AbilityDef::PlayFromTop`, while its condition holds) and until end
    /// of turn (`Effect::TopPermission`). A once-each-turn permission
    /// already used this turn is left out.
    pub(in crate::engine) fn top_permissions(
        &self,
        p: PlayerId,
        card: ObjId,
    ) -> SmallVec<[TopPerm; 2]> {
        self.top_permissions_as(p, card, None)
    }

    /// The top cards `p` may have a permission to play now: their own
    /// library's, and those of `shared_tops`; and the cards in the hands of
    /// `shared_hands`, played by the same rules.
    /// The one at `at`, so that a listing without any makes no list.
    #[inline]
    pub(in crate::engine) fn top_to_play(&self, p: PlayerId, at: usize) -> Option<ObjId> {
        if self.top_play_sources == 0 && self.top_grants.is_empty() && self.one_offs.is_none() {
            return None;
        }
        self.tops_to_play(p).get(at).copied()
    }

    #[inline(never)]
    fn tops_to_play(&self, p: PlayerId) -> SmallVec<[ObjId; 2]> {
        let mut out = SmallVec::new();
        if self.top_play_sources > 0 || !self.top_grants.is_empty() {
            out.extend(self.player(p).library.last().copied());
        }
        for (who, q) in self.shared_tops() {
            if *who == p && *q != p {
                out.extend(self.player(*q).library.last().copied());
            }
        }
        for (who, q) in self.shared_hands() {
            if *who == p && *q != p {
                out.extend(self.player(*q).hand.iter().copied());
            }
        }
        out
    }

    /// `top_permissions` for `card` cast as `face`, one of its other faces
    /// (CR 715.3, 709.3: an Adventure or a split half is judged by the
    /// characteristics the spell would have, effects on the player's
    /// spells included, CR 601.3e).
    pub(in crate::engine) fn top_permissions_as(
        &self,
        p: PlayerId,
        card: ObjId,
        face: Option<crate::card::CardRef>,
    ) -> SmallVec<[TopPerm; 2]> {
        // Another player's library (Xanathar, Guild Kingpin): any card.
        // Another player's hand (Sen Triplets): any card too.
        if !self.shared_tops().is_empty() && self.shared_top(p, card)
            || !self.shared_hands().is_empty() && self.shared_hand_card(p, card)
        {
            return smallvec::smallvec![TopPerm {
                src: None,
                once: false,
                flash: false,
                life: false,
                counter: false,
                remove: false,
                least_x: 0,
            }];
        }
        if (self.top_play_sources == 0 && self.top_grants.is_empty())
            || self.player(p).library.last() != Some(&card)
        {
            return SmallVec::new();
        }
        let o = &self.objects[card];
        let def = self.pool.get(face.unwrap_or(o.def));
        let chars = match face {
            Some(f) => self.spell_chars(f, p),
            None => self.zone_characteristics(card, o),
        };
        let mv = match face {
            Some(_) => self.pool.mana_value_cost(def).mana_value(),
            None => self.mana_value(o),
        };
        self.top_permissions_for(p, card, def, &chars, mv)
    }

    /// The least X the player may choose for `spell`, being cast from the
    /// top of their library for its mana cost (`TopPerm::least_x`).
    pub(in crate::engine) fn top_cast_least_x(&self, spell: ObjId) -> u32 {
        let o = &self.objects[spell];
        let def = self.pool.get(o.def);
        if self.top_play_sources == 0 && self.top_grants.is_empty()
            || !def.mana_cost.has_x()
            || o.alt != AltCast::None
            || o.cast.cast_from() != Some(Zone::Library)
        {
            return 0;
        }
        let chars = self.base_characteristics(o);
        self.top_permissions_for(o.controller, spell, def, &chars, def.mana_cost.mana_value())
            .iter()
            .filter(|t| !t.life)
            .map(|t| t.least_x)
            .min()
            .unwrap_or(0)
    }

    /// The permissions for `p` to play `card` from the top of their library
    /// as `def`, with the characteristics `chars` and mana value `mv` (X
    /// counted as 0).
    #[allow(clippy::too_many_lines)] // one check per kind of permission
    fn top_permissions_for(
        &self,
        p: PlayerId,
        card: ObjId,
        def: &crate::card::CardDef,
        chars: &crate::state::Characteristics,
        mv: u32,
    ) -> SmallVec<[TopPerm; 2]> {
        let mut out = SmallVec::new();
        let land = def.is_land();
        let cost = &def.mana_cost;
        // "spells with flash" (Errant and Giada): one given to the card too
        // (Teferi, Mage of Zhalfir; CR 702.1d).
        let given;
        let chars = if self.cost_change_sources > 0 && self.card_given_flash(p, def, card) {
            let mut c = *chars;
            c.keywords = c.keywords.with(Keyword::Flash);
            given = c;
            &given
        } else {
            chars
        };
        // The least X it fits with.
        let fits = |lands: bool,
                    spells: Option<&crate::card::ObjFilter>,
                    src: Option<ObjId>,
                    lands_filtered: bool,
                    life: bool|
         -> Option<u32> {
            let spell_fits = || {
                let f = spells.filter(|f| {
                    f.matches(card, p, chars, src, Some(p))
                        && GameState::card_quals_ok(&f.status, def)
                })?;
                // The mana value isn't a characteristic `matches` sees.
                let Some((cmp, n)) = f.mana_value else {
                    return Some(0);
                };
                let n = u32::from(n);
                // X is 0 if its mana cost isn't paid (CR 107.3b).
                let most = if cost.has_x() && !life { n } else { 0 };
                (0..=most).find(|x| cmp.holds(mv + cost.mana_value_x(*x) - cost.mana_value(), n))
            };
            if land {
                // "play historic lands" (Crystal Skull, Isu Spyglass).
                (lands && (!lands_filtered || spell_fits().is_some())).then_some(0)
            } else {
                spell_fits()
            }
        };
        for (who, g) in &self.top_grants {
            if *who == p
                && let Some(least_x) = fits(g.lands, g.spells.as_ref(), None, false, g.life)
            {
                out.push(TopPerm {
                    src: None,
                    once: false,
                    flash: false,
                    life: g.life,
                    counter: false,
                    remove: false,
                    least_x,
                });
            }
        }
        if self.top_play_sources == 0 {
            return out;
        }
        for src in &self.battlefield {
            let s = &self.objects[*src];
            if s.controller != p || !self.flags_of(s).has_top_play() {
                continue;
            }
            for a in self.printed_in_force(*src) {
                let AbilityDef::PlayFromTop {
                    lands,
                    spells,
                    once,
                    more,
                } = self.pool.ability(*a)
                else {
                    continue;
                };
                // "creature spells of the chosen type" (Realmwalker).
                let spells = spells.as_ref().map(|f| {
                    if f.same.is_some() {
                        // "if it shares a card type with a card exiled with
                        // this creature" (Cemetery Illuminator).
                        std::borrow::Cow::Owned(self.with_same_of(f, Some(*src)))
                    } else if f.chosen {
                        std::borrow::Cow::Owned(f.with_chosen(s.chosen, &self.pool))
                    } else {
                        std::borrow::Cow::Borrowed(f)
                    }
                });
                if let Some(least_x) = fits(
                    *lands,
                    spells.as_deref(),
                    Some(*src),
                    more.lands_filtered,
                    more.life,
                ) && !(*once && self.activated_once.contains(&(*src, *a)))
                    && (!more.remove_counter || self.has_countered_creature(p))
                    && more
                        .condition
                        .is_none_or(|c| self.condition_now(self.pool.condition(c), p, *src))
                {
                    out.push(TopPerm {
                        src: Some((*src, *a)),
                        once: *once,
                        flash: more.flash,
                        life: more.life,
                        counter: more.counter,
                        remove: more.remove_counter && !land,
                        least_x,
                    });
                }
            }
        }
        out
    }

    /// Whether `p` controls a creature with a counter on it.
    fn has_countered_creature(&self, p: PlayerId) -> bool {
        self.battlefield.iter().any(|id| {
            let o = &self.objects[*id];
            o.controller == p
                && o.counters.iter().any(|(_, n)| *n > 0)
                && self.characteristics(*id).is_some_and(|c| c.is_creature())
        })
    }

    /// CR 601.3: whether `p` may cast `top`, the top card of their library,
    /// now by one of `perms` (`top_permissions`): paying its mana cost by a
    /// permission that doesn't ask for life (with flash if one gives it,
    /// CR 702.8a), else paying life equal to its mana value (CR 118.9,
    /// 119.4; `AltCast::PayLife`). The way `cast_way_of` casts it.
    #[allow(clippy::too_many_arguments)] // the castable arguments and the face
    pub(in crate::engine) fn top_castable(
        &self,
        p: PlayerId,
        top: ObjId,
        perms: &[TopPerm],
        face: Option<crate::card::CardRef>,
        sorcery_timing: bool,
        sources: &Sources,
        changers: &[ObjId],
    ) -> bool {
        let def = self.pool.get(face.unwrap_or(self.objects[top].def));
        if perms.iter().any(|t| !t.life) {
            let flash = perms.iter().any(|t| !t.life && t.flash);
            let x = perms.iter().filter(|t| !t.life).map(|t| t.least_x).min();
            let timing = sorcery_timing || flash;
            return self.castable_with(p, def, top, timing, sources, changers, x.unwrap_or(0));
        }
        self.top_life_castable(p, top, perms, face, sorcery_timing, sources, changers)
    }

    /// `top_castable` by the permissions among `perms` that pay life
    /// equal to its mana value (CR 118.9, 119.4; `AltCast::PayLife`).
    #[allow(clippy::too_many_arguments)] // the castable arguments and the face
    pub(in crate::engine) fn top_life_castable(
        &self,
        p: PlayerId,
        top: ObjId,
        perms: &[TopPerm],
        face: Option<crate::card::CardRef>,
        sorcery_timing: bool,
        sources: &Sources,
        changers: &[ObjId],
    ) -> bool {
        let def = self.pool.get(face.unwrap_or(self.objects[top].def));
        let perms: SmallVec<[&TopPerm; 2]> = perms.iter().filter(|t| t.life).collect();
        let mv = match face {
            Some(_) => self.pool.mana_value_cost(def).mana_value(),
            None => self.mana_value(&self.objects[top]),
        };
        self.timing_ok(p, def, top, sorcery_timing || perms.iter().any(|t| t.flash))
            && self.payable_cost_life(p) >= i32::try_from(mv).unwrap_or(i32::MAX)
            && self.alt_payable(p, top, def, AltCast::PayLife, sources, changers)
            && ((!def.spree.is_empty() || !def.tiered.is_empty()) && def.modes().is_some()
                || self.way_targets_available(&self.offer_basis(p, top, def, AltCast::PayLife)))
    }

    /// Whether `p` attacked with a Rogue this turn (Robber of the Rich).
    #[cold]
    pub(super) fn attacked_with_rogue(&self, p: PlayerId, source: ObjId) -> bool {
        let Some(rogue) = self.pool.subtype_lookup("Rogue") else {
            return false;
        };
        let mut subtypes = crate::card::SubtypeSet::default();
        subtypes.push(rogue);
        let attacked = crate::card::StaticCondition::Happened {
            count: crate::card::TurnCount {
                filter: Some(Box::new(crate::card::ObjFilter {
                    subtypes,
                    ..crate::card::ObjFilter::default()
                })),
                ..crate::card::TurnCount::of(
                    crate::card::TurnEvent::Attacked,
                    crate::card::TurnWho::You,
                )
            },
            cmp: crate::card::Cmp::AtLeast,
            n: 1,
        };
        self.condition_now(&attacked, p, source)
    }

    /// Whether anything lets `p` cast some spells without paying their mana
    /// costs now: a static permission, or one for their next spell.
    #[inline]
    pub(in crate::engine) fn casts_free(&self, p: PlayerId) -> bool {
        (self.static_in_play(StaticKinds::CAST_FREE) && self.may_cast_free(p))
            || self.next_spell_free.iter().any(|(who, ..)| *who == p)
    }

    /// Whether any permanent gives `p` a static permission to cast spells
    /// from their hand without paying their mana costs
    /// (`AbilityDef::CastFree`), before looking at the cards.
    #[cold]
    #[inline(never)]
    pub(in crate::engine) fn may_cast_free(&self, p: PlayerId) -> bool {
        // An emblem's too ("You may cast spells from your hand without
        // paying their mana costs.", Tamiyo, Field Researcher; CR 114.4).
        self.battlefield.iter().chain(self.emblems.iter()).any(|src| {
            let s = &self.objects[*src];
            self.flags_of(s).has_player_static()
                && self.printed_in_force(*src).iter().any(|a| {
                    matches!(self.pool.ability(*a), AbilityDef::CastFree { limit, .. }
                        if s.controller == p || *limit == crate::card::FreeCastLimit::FirstEachPlayer)
                })
        })
    }

    /// The ways a static permission lets `p` cast `card` without paying its
    /// mana cost: as it is, and as a prototyped spell (CR 718.3).
    #[cold]
    #[inline(never)]
    pub(super) fn free_cast_options(&self, p: PlayerId, card: ObjId, options: &mut Vec<Choice>) {
        if self.free_cast_permission(p, card, None).is_some()
            && self.exile_castable(p, card, AltCast::Free)
        {
            options.push(Choice::CastFree(card));
        }
        if let Some(f) = self.pool.get(self.objects[card].def).prototype_face
            && self.free_cast_permission(p, card, Some(f)).is_some()
            && self.exile_castable_as(p, card, AltCast::Free, f)
        {
            options.push(Choice::CastFreePrototyped(card));
        }
    }

    /// CR 702.48a: the ways `p` may cast `id` now sacrificing a permanent
    /// for its offering, any time they could cast an instant: for its mana
    /// cost, free by a static permission, or for an alternative cost a
    /// permanent gives it (CR 118.9d), each if some permanent of the quality
    /// leaves the rest payable.
    #[cold]
    #[inline(never)]
    fn offering_options(
        &self,
        p: PlayerId,
        id: ObjId,
        sources: &Sources,
        changers: &[ObjId],
        options: &mut Vec<Choice>,
    ) {
        let def = self.pool.get(self.objects[id].def);
        if !self.timing_ok(p, def, id, true) || self.graveyard_only_elsewhere(def, id) {
            return;
        }
        for how in [AltCast::None, AltCast::Free, AltCast::Granted] {
            let allowed = match how {
                AltCast::Free => self.free_cast_permission(p, id, None).is_some(),
                // Not beside a cost that takes a permanent of its own.
                AltCast::Granted => {
                    self.granted_alt(p, def, id, changers, false)
                        .is_some_and(|(_, _, c, _)| {
                            c.sacrifice.is_none()
                                && c.energy <= self.player(p).energy
                                && self.additional_payable(p, c, id)
                        })
                }
                _ => true,
            };
            let basis = CostBasis {
                weighed: Weighed::Offering,
                ..self.offer_basis(p, id, def, how)
            };
            if allowed
                && self.basis_payable(&basis, sources, changers)
                && self.way_targets_available(&basis)
            {
                options.push(Choice::CastOffered { card: id, how });
            }
        }
    }

    /// The other faces of `card` a static permission lets `p` cast without
    /// paying their mana costs, each judged alone: an Adventure or Omen, a
    /// split card's halves (from the hand fused too, CR 702.102a), a modal
    /// double-faced card's back (CR 709.3, 712.11b, 715.3, 720.3a).
    #[cold]
    #[inline(never)]
    pub(super) fn free_face_options(
        &self,
        p: PlayerId,
        card: ObjId,
        sorcery_timing: bool,
        options: &mut Vec<Choice>,
    ) {
        let main = self.objects[card].def;
        let faces = &self.pool.get(main).faces;
        for face in self.effect_cast_faces(card) {
            if face != main
                && let Some(i) = faces.iter().position(|f| *f == face)
                && self.free_cast_permission(p, card, Some(face)).is_some()
                && self.timing_ok(p, self.pool.get(face), card, sorcery_timing)
                && self.exile_castable_as(p, card, AltCast::Free, face)
            {
                options.push(Choice::CastFaceFree {
                    card,
                    face: u8::try_from(i).unwrap_or(0),
                });
            }
        }
    }

    /// The permission that lets `p` cast `card` from their hand without
    /// paying its mana cost now (CR 601.2b, 118.9): a static ability
    /// (`AbilityDef::CastFree`) or "the next ... spell you cast this turn"
    /// (`Effect::NextSpellFree`). Inside, the source and ability of a
    /// once-each-turn permission, to be recorded as used. Cast as `face`
    /// (its prototype), only that spell's characteristics count (CR 718.3a).
    #[allow(clippy::too_many_lines)] // one check per part of a permission
    pub(in crate::engine) fn free_cast_permission(
        &self,
        p: PlayerId,
        card: ObjId,
        face: Option<crate::card::CardRef>,
    ) -> Option<FreeUse> {
        use crate::card::FreeCastLimit;
        let o = self.objects.get(card)?;
        // "from your hand or the top of your library" (One with the
        // Multiverse): the top card only by such a permission.
        let top = o.zone == Zone::Library && self.player(p).library.last() == Some(&card);
        let hand = o.zone == Zone::Hand && o.owner == p;
        // A permission that names no zone ("You may cast Dragon spells
        // without paying their mana costs."): any the player may cast the
        // card from. An exiled, graveyard or sideboard card is asked about only where
        // something lets them.
        let elsewhere = match o.zone {
            Zone::Exile => true,
            Zone::Graveyard => o.owner == p,
            // Outside the game (Wish).
            Zone::Command => self.player(p).outside.contains(&card),
            Zone::Library => {
                top && self
                    .top_permissions_as(p, card, face)
                    .iter()
                    .any(|t| !t.life && t.least_x == 0)
            }
            _ => false,
        };
        if !(hand || top || elsewhere) {
            return None;
        }
        let (chars, mv) = match face {
            Some(f) => {
                let cost = self.pool.mana_value_cost(self.pool.get(f));
                (self.spell_chars(f, p), cost.mana_value())
            }
            None => (self.zone_characteristics(card, o), self.mana_value(o)),
        };
        let def = self.pool.get(face.unwrap_or(o.def));
        for (who, f, _) in &self.next_spell_free {
            if *who == p
                && (hand || elsewhere)
                && GameState::card_covered(f, card, p, &chars, mv, def, None, p)
            {
                return Some(if hand {
                    FreeUse::Any
                } else {
                    FreeUse::Elsewhere
                });
            }
        }
        if !self.static_in_play(StaticKinds::CAST_FREE) {
            return None;
        }
        // One used only once each turn, if no other does.
        let mut once = None;
        for src in self.battlefield.iter().chain(self.emblems.iter()) {
            let s = &self.objects[*src];
            if !self.flags_of(s).has_player_static() {
                continue;
            }
            for a in self.printed_in_force(*src) {
                let AbilityDef::CastFree {
                    spells,
                    from_hand,
                    max,
                    limit,
                    from_top,
                } = self.pool.ability(*a)
                else {
                    continue;
                };
                let here = hand || top && *from_top;
                if !here && (!elsewhere || *from_hand) {
                    continue;
                }
                let ok_player = match limit {
                    FreeCastLimit::Always => s.controller == p,
                    FreeCastLimit::OnceYourTurns => {
                        s.controller == p
                            && self.active_player == p
                            && !self.activated_once.contains(&(*src, *a))
                    }
                    FreeCastLimit::FirstEachPlayer => {
                        self.active_player == p
                            && self.tallied(crate::card::TurnEvent::Cast, p) == 0
                    }
                };
                if !ok_player {
                    continue;
                }
                if !GameState::card_covered(
                    spells,
                    card,
                    p,
                    &chars,
                    mv,
                    def,
                    Some(*src),
                    s.controller,
                ) {
                    continue;
                }
                if let Some(m) = max {
                    let ctx = EffectCtx::new(*src, s.controller);
                    if mv > self.eval_count(m, &ctx) {
                        continue;
                    }
                }
                if *limit == FreeCastLimit::OnceYourTurns {
                    once = once.or(Some(FreeUse::Once(*src, *a)));
                } else if here {
                    return Some(FreeUse::Any);
                } else {
                    return Some(FreeUse::Elsewhere);
                }
            }
        }
        once
    }

    /// The options to cast the exiled or graveyard card `card`, which `p`
    /// may cast from there for its mana cost, without paying it instead by
    /// a permission that names no zone (Fires of Invention; CR 118.9a).
    /// `allows`: whether they may cast that face of it (`None`: the card
    /// itself).
    #[cold]
    #[inline(never)]
    pub(super) fn free_elsewhere_options(
        &self,
        p: PlayerId,
        card: ObjId,
        sorcery_timing: bool,
        allows: impl Fn(Option<usize>) -> bool,
        options: &mut Vec<Choice>,
    ) {
        let def = self.pool.get(self.objects[card].def);
        let mut ways = Vec::new();
        if !def.is_land()
            && def.layout != Layout::Split
            && self.timing_ok(p, def, card, sorcery_timing)
        {
            self.free_cast_options(p, card, &mut ways);
        }
        if !def.faces.is_empty() {
            self.free_face_options(p, card, sorcery_timing, &mut ways);
        }
        ways.retain(|c| {
            let face = match c {
                Choice::CastFaceFree { face, .. } => Some(usize::from(*face)),
                Choice::CastFreePrototyped(_) => Some(0),
                _ => None,
            };
            allows(face) && !options.contains(c)
        });
        options.append(&mut ways);
    }

    /// CR 607.2a, 601.3: the cards exiled with permanents `p` controls
    /// that those permanents let `p` play (`AbilityDef::PlayExiled`).
    #[cold]
    #[inline(never)]
    pub(in crate::engine) fn exiled_permissions(
        &self,
        p: PlayerId,
    ) -> SmallVec<[ExiledPermission; 2]> {
        let mut out: SmallVec<[ExiledPermission; 2]> = SmallVec::new();
        for l in &self.linked_exiles {
            let Some(o) = self.objects.get(l.card) else {
                continue;
            };
            if o.zone != Zone::Exile {
                continue;
            }
            let mut perm = ExiledPermission::none(l.card);
            for a in &self.linked_play_abilities(p, l) {
                let AbilityDef::PlayExiled {
                    lands,
                    spells,
                    your_turn,
                    owned,
                    more,
                    ..
                } = self.pool.ability(*a)
                else {
                    continue;
                };
                if (*your_turn && self.active_player != p) || (*owned && o.owner != p) {
                    continue;
                }
                // "Once each turn, you may cast a spell ... from among cards
                // exiled with Maralen this turn".
                if (more.this_turn && l.turn != self.turn_number)
                    || (more.once && self.activated_once.contains(&(l.source, *a)))
                {
                    continue;
                }
                // "As long as there are seven or more cards in your
                // graveyard, you may cast the exiled card" (CR 611.3a).
                if let Some(c) = more.condition
                    && !self.condition_for(self.pool.condition(c), p, l.source, None)
                {
                    continue;
                }
                self.permit_exiled(p, l.source, *lands, spells.as_ref(), more.flash, &mut perm);
            }
            if perm.any() && !out.iter().any(|e| e.card == l.card) {
                out.push(perm);
            }
        }
        if self.counter_play_sources > 0 {
            self.counter_permissions(p, &mut out);
        }
        out
    }

    /// Adds to `perm` what one permission of `source`'s, for lands
    /// (`lands`) and for `spells`, lets `p` do with its card: each face it
    /// may be cast as is judged as the spell that face would be (CR 709.3b,
    /// 712.11c, 715.3a).
    fn permit_exiled(
        &self,
        p: PlayerId,
        source: ObjId,
        lands: bool,
        spells: Option<&crate::card::ObjFilter>,
        flash: bool,
        perm: &mut ExiledPermission,
    ) {
        perm.land |= lands;
        let Some(filter) = spells else {
            return;
        };
        // "a spell with mana value less than or equal to the number of
        // Elves and Faeries you control": the source's count now.
        let bounded = filter.status.bound.map(|bound| {
            let mut filled = filter.clone();
            let count = self.eval_num_of(bound.n, source, p);
            GameState::fill_bound(&mut filled, count);
            filled
        });
        let filter = bounded.as_ref().unwrap_or(filter);
        let card = perm.card;
        let o = &self.objects[card];
        // CR 702.37c: judged as the face-down spell it would be.
        if self.pool.get(o.def).morph.is_some() {
            let face = self.pool.face_down(false);
            let def = self.pool.get(face);
            if GameState::card_covered(
                filter,
                card,
                p,
                &self.spell_chars(face, p),
                0,
                def,
                Some(source),
                p,
            ) {
                perm.face_down = true;
                perm.flash |= flash;
            }
        }
        let other = self.pool.get(o.def).other_spell_face();
        for face in self.effect_cast_faces(card).into_iter().chain(other) {
            let (chars, mv) = if face == o.def {
                (self.card_characteristics(o), self.mana_value(o))
            } else {
                (
                    self.spell_chars(face, p),
                    self.pool.get(face).mana_cost.mana_value(),
                )
            };
            let def = self.pool.get(face);
            if !def.is_land()
                && GameState::card_covered(filter, card, p, &chars, mv, def, Some(source), p)
            {
                if other == Some(face) {
                    perm.other = other;
                } else if !perm.faces.contains(&face) {
                    perm.faces.push(face);
                }
                // "... and you may cast them as though they had flash".
                perm.flash |= flash;
            }
        }
    }

    /// "During your turn, you may play cards you don't own with stash
    /// counters on them from exile" (Tinybones, Bauble Burglar; CR 601.3):
    /// the exiled cards, in any player's exile, with a counter of the
    /// permission's kind, that the permanents `p` controls let `p` play
    /// (`PlayExiledMore::counter`), added to `out` as `exiled_permissions`
    /// lists them.
    #[cold]
    #[inline(never)]
    fn counter_permissions(&self, p: PlayerId, out: &mut SmallVec<[ExiledPermission; 2]>) {
        for s in self.permanents_of(p) {
            let sdef = self.pool.get(self.objects[s].def);
            if !sdef.flags().has_counter_play() {
                continue;
            }
            for a in self.printed_in_force(s) {
                let AbilityDef::PlayExiled {
                    lands,
                    spells,
                    your_turn,
                    owned,
                    more,
                    ..
                } = self.pool.ability(*a)
                else {
                    continue;
                };
                let Some(kind) = more.counter else {
                    continue;
                };
                if *your_turn && self.active_player != p
                    || more.once && self.activated_once.contains(&(s, *a))
                {
                    continue;
                }
                for q in self.players_in_game() {
                    for &card in &self.player(q).exile {
                        let o = &self.objects[card];
                        if o.counters(kind) == 0
                            || (*owned && o.owner != p)
                            || (more.not_owned && o.owner == p)
                            || (more.by_you && !self.exiled_by.contains(&(card, p)))
                        {
                            continue;
                        }
                        let i = out.iter().position(|e| e.card == card).unwrap_or_else(|| {
                            out.push(ExiledPermission::none(card));
                            out.len() - 1
                        });
                        self.permit_exiled(p, s, *lands, spells.as_ref(), more.flash, &mut out[i]);
                    }
                }
            }
        }
    }

    /// Whether a permission to play cards exiled with a permanent or with
    /// a counter on them (`exiled_permissions`) is what lets `p` cast the
    /// exiled `card` as another of its faces, `face`: no permission of an
    /// effect to play the card (`ExileCasts::playable`) does.
    pub(in crate::engine) fn linked_face_cast(
        &self,
        p: PlayerId,
        card: ObjId,
        face: crate::card::CardRef,
    ) -> bool {
        (!self.linked_exiles.is_empty() || self.counter_play_sources > 0)
            && !self.exile_casts.as_ref().is_some_and(|e| {
                e.playable
                    .iter()
                    .any(|pe| pe.card == card && pe.player == p)
            })
            && self
                .exiled_permissions(p)
                .iter()
                .any(|e| e.card == card && e.faces.contains(&face))
    }

    /// The riders of the permissions by a counter (`counter_permissions`)
    /// that let `p` play the exiled card `id`, merged into `out`.
    #[cold]
    #[inline(never)]
    pub(in crate::engine) fn counter_permission_more(
        &self,
        p: PlayerId,
        id: ObjId,
        out: &mut crate::card::PlayExiledMore,
    ) {
        for (_, _, more, ..) in self.counter_plays(p, id) {
            out.spend = out.spend.or(more.spend);
            out.flash |= more.flash;
        }
    }

    /// The permissions by a counter (`counter_permissions`) that cover the
    /// exiled card `id` for `p` now, a once-each-turn one already used too
    /// (the spell cast by it still reads its riders): each with its source, its ability, and whether it covers lands
    /// and spells.
    #[cold]
    #[inline(never)]
    pub(super) fn counter_plays(&self, p: PlayerId, id: ObjId) -> SmallVec<[CounterPlay; 1]> {
        let mut out = SmallVec::new();
        if self.counter_play_sources == 0 {
            return out;
        }
        let Some(o) = self.objects.get(id).filter(|o| o.zone == Zone::Exile) else {
            return out;
        };
        for s in self.permanents_of(p) {
            let sdef = self.pool.get(self.objects[s].def);
            if !sdef.flags().has_counter_play() {
                continue;
            }
            for a in self.printed_in_force(s) {
                if let AbilityDef::PlayExiled {
                    lands,
                    spells,
                    your_turn,
                    owned,
                    more,
                    ..
                } = self.pool.ability(*a)
                    && let Some(kind) = more.counter
                    && o.counters(kind) > 0
                    && !(*your_turn && self.active_player != p)
                    && !(*owned && o.owner != p)
                    && !(more.not_owned && o.owner == p)
                    && (!more.by_you || self.exiled_by.contains(&(id, p)))
                {
                    out.push((s, *a, *more, *lands, spells.is_some()));
                }
            }
        }
        out
    }

    /// CR 117.1a, 304.5, 307.1: whether this is a time `p` may cast `def`'s
    /// card `id`: any time they have priority for an instant or a spell
    /// with flash (`has_flash`), otherwise only when `sorcery_timing` holds
    /// (`sorcery_time`, or a permission's own "as though it had flash").
    /// Every way of casting asks this, and with it the card's own "Cast
    /// this spell only ..." (`cast_only_ok`).
    #[inline]
    pub(in crate::engine) fn timing_ok(
        &self,
        p: PlayerId,
        def: &crate::card::CardDef,
        id: ObjId,
        sorcery_timing: bool,
    ) -> bool {
        (sorcery_timing || def.is_instant() || self.has_flash(p, def, id))
            && self.cast_only_ok(p, def, id)
    }

    /// "Cast this spell only during combat" (CR 101.2, 601.3): whether
    /// `def`'s restriction on when it may be cast, if any, lets `p` cast
    /// the card `id` now. It holds for a cast an effect allows too, which
    /// ignores only the timing its card type sets.
    #[inline]
    pub(in crate::engine) fn cast_only_ok(
        &self,
        p: PlayerId,
        def: &crate::card::CardDef,
        id: ObjId,
    ) -> bool {
        def.cast_only
            .is_none_or(|c| self.condition_to_cast(self.pool.condition(c), p, id))
    }

    /// Whether `cond`, a condition on casting the card `id` ("you can't cast
    /// this spell unless ...", "you may cast this spell as though it had
    /// flash if ..."), holds for `p`. The spell is on the stack by the time
    /// it is checked (CR 601.2a, 601.2e), so a card cast from the graveyard
    /// doesn't count itself there (Proft, Sinister Mastermind's and Swift
    /// Reckoning's rulings; not "has flash as long as", `flash_if_has`).
    fn condition_to_cast(
        &self,
        cond: &crate::card::StaticCondition,
        p: PlayerId,
        id: ObjId,
    ) -> bool {
        self.condition_now(cond, p, id)
            && (!cond.counts_graveyard()
                || self
                    .objects
                    .get(id)
                    .is_none_or(|o| o.zone != Zone::Graveyard)
                || {
                    let (st, spell) = self.once_cast(id, p);
                    st.condition_now(cond, p, spell)
                })
    }

    /// `timing_ok` for a way of casting that only permanent cards have
    /// (evoke, dash, bestow, mutate, warp, impending, face down): the
    /// card's type isn't asked.
    #[inline]
    pub(in crate::engine) fn permanent_timing_ok(
        &self,
        p: PlayerId,
        def: &crate::card::CardDef,
        id: ObjId,
        sorcery_timing: bool,
    ) -> bool {
        (sorcery_timing || self.has_flash(p, def, id)) && self.cast_only_ok(p, def, id)
    }

    /// Whether `p` may cast `def`'s card `id` as though it had flash: the
    /// keyword (CR 702.8), or "This spell has flash as long as you control
    /// a Merfolk" while that holds.
    #[inline]
    pub(super) fn has_flash(&self, p: PlayerId, def: &crate::card::CardDef, id: ObjId) -> bool {
        def.keywords.contains(Keyword::Flash)
            || def.flash_cleanup
            // "You may cast spells this turn as though they had flash."
            || (!self.player_grants.is_empty()
                && self.player_grants.iter().any(|g| {
                    g.player == p
                        && (g.keywords.contains(Keyword::Flash)
                            || g.flash_for.is_some_and(|a| self.flash_for_matches(a, p, def, id)))
                }))
            // "The next sorcery spell you cast this turn can be cast as
            // though it had flash." (Quicken).
            || (!self.turn_spell_changes.is_empty() && self.turn_flash(p, def, id))
            || ((def.flash_if.is_some() || self.cost_change_sources > 0)
                && self.flash_conditional(p, def, id))
    }

    /// Whether `p` may play the land `id`, `def`, as far as timing goes: at
    /// sorcery timing (CR 305.1), or in their own turn (CR 305.3) if the
    /// card has flash (CR 702.8a: "you may play this card any time you could
    /// cast an instant"; Dryad Arbor's ruling, of Teferi, Mage of Zhalfir).
    #[inline]
    pub(super) fn land_timing(
        &self,
        p: PlayerId,
        def: &crate::card::CardDef,
        id: ObjId,
        sorcery_timing: bool,
    ) -> bool {
        sorcery_timing
            || (self.active_player == p
                && (def.keywords.contains(Keyword::Flash)
                    || self.cost_change_sources > 0 && self.card_given_flash(p, def, id)))
    }

    /// Whether a static ability gives the card `id` of `p`'s, `def`, flash
    /// itself ("Creature cards you own that aren't on the battlefield have
    /// flash."), not only lets it be cast as though it had flash.
    #[cold]
    #[inline(never)]
    pub(in crate::engine::casting) fn card_given_flash(
        &self,
        p: PlayerId,
        def: &crate::card::CardDef,
        id: ObjId,
    ) -> bool {
        self.flash_by(p, def, id, true)
    }

    /// Whether the granted ability `a` (a flash `CostChange`) covers
    /// `def`'s card `id` that `p` would cast: its spell filter, judged by
    /// printed characteristics.
    #[cold]
    #[inline(never)]
    fn flash_for_matches(
        &self,
        a: crate::card::AbilityId,
        p: PlayerId,
        def: &crate::card::CardDef,
        id: ObjId,
    ) -> bool {
        let AbilityDef::CostChange(cc) = self.pool.ability(a) else {
            return false;
        };
        def.printed_elsewhere().is_some_and(|c| {
            cc.spells.mana_value.is_none_or(|(cmp, n)| {
                cmp.holds(self.pool.mana_value_cost(def).mana_value(), u32::from(n))
            }) && cc.spells.matches(id, p, &c, None, Some(p))
        })
    }

    /// Whether a turn's spell change lets `p` cast `def`'s card `id` as
    /// though it had flash ("The next sorcery spell you cast this turn can
    /// be cast as though it had flash.", `Effect::SpellsThisTurn` with a
    /// flash grant).
    #[cold]
    #[inline(never)]
    fn turn_flash(&self, p: PlayerId, def: &crate::card::CardDef, id: ObjId) -> bool {
        self.turn_spell_changes.iter().any(|tc| {
            tc.grant
                .as_ref()
                .is_some_and(|g| g.keywords.contains(Keyword::Flash))
                && self.turn_change_applies(tc, p, def, id, self.x_of(id))
        })
    }

    /// Whether `p` may cast the spell `id` as though it had flash by
    /// something other than its own "flash if" (`CardDef::flash_if`) or
    /// "if you cast it any time a sorcery couldn't" (`flash_cleanup`).
    #[cold]
    #[inline(never)]
    pub(in crate::engine) fn flash_besides_own(&self, p: PlayerId, id: ObjId) -> bool {
        let mut def = self.pool.get(self.objects[id].def).clone();
        def.flash_if = None;
        def.flash_cleanup = false;
        self.has_flash(p, &def, id)
    }

    /// `has_flash`'s conditional ways, out of line: "This spell has flash
    /// as long as ...", and a static ability granting it.
    #[inline(never)]
    fn flash_conditional(&self, p: PlayerId, def: &crate::card::CardDef, id: ObjId) -> bool {
        def.flash_if.is_some_and(|c| {
            let cond = self.pool.condition(c);
            // "This spell has flash as long as ..." is judged immediately
            // before the cast begins, the card still where it is (CR
            // 601.3d; Graveyard Shift's ruling).
            if def.flash_if_has {
                self.condition_now(cond, p, id)
            } else {
                self.condition_to_cast(cond, p, id)
            }
        }) || (self.cost_change_sources > 0 && self.flash_granted(p, def, id))
    }

    /// "Until end of turn, you may activate loyalty abilities of Jace
    /// planeswalkers you control ... any time you could cast an instant"
    /// (`GameState::loyalty_any_time`): for `p`'s planeswalker `id`.
    pub(super) fn loyalty_any_time_for(&self, p: PlayerId, id: ObjId) -> bool {
        !self.loyalty_any_time.is_empty()
            && self.loyalty_any_time.iter().any(|(q, f)| {
                *q == p
                    && self
                        .characteristics(id)
                        .is_some_and(|c| f.matches(id, p, &c, Some(id), Some(p)))
            })
    }

    /// Whether a player-level static (`PlayerStaticKind::ActivateRule`
    /// with this `twice`) lets `p` activate the ability `ab` of `id` any
    /// time they could cast an instant, or twice each turn.
    #[cold]
    #[inline(never)]
    pub(super) fn activate_rule(
        &self,
        p: PlayerId,
        id: ObjId,
        ab: &crate::card::ActivatedAbility,
        twice: bool,
    ) -> bool {
        self.player_statics_of().any(|(who, kind, src)| match kind {
            crate::card::PlayerStaticKind::ActivateRule {
                class,
                of,
                twice: t,
                your_turn,
                ..
            } => {
                who == p
                    && t == twice
                    && (!your_turn || self.active_player == p)
                    && class.includes(ab)
                    && match of {
                        None => class == crate::card::AbilityClass::Equip || id == src,
                        Some(f) => {
                            let f = self.pool.filter(f);
                            self.characteristics(id).is_some_and(|c| {
                                f.matches(id, self.objects[id].controller, &c, Some(src), Some(p))
                            })
                        }
                    }
            }
            _ => false,
        })
    }

    /// CR 606.3: whether `p`'s planeswalker `id` may activate another
    /// loyalty ability this turn: one each turn, two with "twice each
    /// turn" (`ActivateRule`, `Effect::LoyaltyTwice`), and one more for
    /// each `Effect::LoyaltyAgain` (The Chain Veil).
    pub(super) fn loyalty_room(
        &self,
        p: PlayerId,
        id: ObjId,
        ab: &crate::card::ActivatedAbility,
    ) -> bool {
        let used = self.loyalty_activated.iter().filter(|x| **x == id).count();
        if used == 0 {
            return true;
        }
        let twice = self.loyalty_twice.iter().any(|(q, f)| {
            *q == p
                && self
                    .characteristics(id)
                    .is_some_and(|c| f.matches(id, p, &c, Some(id), Some(p)))
        }) || self.loyalty_twice_walkers.contains(&id)
            || (self.static_in_play(StaticKinds::ACTIVATE_RULE)
                && self.activate_rule(p, id, ab, true));
        let again = self.loyalty_again.iter().filter(|q| **q == p).count();
        used < usize::from(twice) + 1 + again
    }

    /// Whether a static ability lets `p` cast `def`'s card `id` as though
    /// it had flash ("You may cast noncreature spells as though they had
    /// flash", CR 702.8; a `SpellGrant` of the keyword).
    #[cold]
    #[inline(never)]
    fn flash_granted(&self, p: PlayerId, def: &crate::card::CardDef, id: ObjId) -> bool {
        self.flash_by(p, def, id, false)
    }

    /// `flash_granted`, or with `cards` `card_given_flash`.
    fn flash_by(&self, p: PlayerId, def: &crate::card::CardDef, id: ObjId, cards: bool) -> bool {
        let grants = |a: &crate::card::AbilityId| match self.pool.ability(*a) {
            AbilityDef::CostChange(cc)
                if cc
                    .grant
                    .as_ref()
                    .is_some_and(|g| g.keywords.contains(Keyword::Flash)) =>
            {
                Some(cc)
            }
            _ => None,
        };
        // Asked for each hand card of every priority listing: whether any
        // permanent grants flash at all is kept for the `cversion` (the
        // cost changers are battlefield objects and emblems).
        let (key, any) = self.cache.3.get();
        let any = if key == self.cversion.wrapping_add(1) {
            any
        } else {
            let any = self
                .cost_changers()
                .iter()
                .any(|src| self.own_abilities(*src).iter().any(|a| grants(a).is_some()));
            self.cache.3.set((self.cversion.wrapping_add(1), any));
            any
        };
        any && self.cost_changers().into_iter().any(|src| {
            self.own_abilities(src).iter().any(|a| {
                grants(a).is_some_and(|cc| {
                    // ("Cards you own have flash", not "spells you cast".)
                    (!cards || cc.spells.status.you_own)
                        && self.cost_change_applies(cc, p, def, id, src)
                })
            })
        })
    }

    /// CR 702.185a: whether `p` may cast `id` for its warp cost now (its
    /// timing, the cost's mana and life, CR 119.4, and its targets).
    pub(super) fn warp_castable(
        &self,
        p: PlayerId,
        def: &crate::card::CardDef,
        id: ObjId,
        sorcery_timing: bool,
        sources: &Sources,
        changers: &[ObjId],
    ) -> bool {
        self.permanent_timing_ok(p, def, id, sorcery_timing)
            && (def.warp_life == 0 || self.payable_cost_life(p) >= i32::from(def.warp_life))
            && self.alt_payable(p, id, def, AltCast::Warp, sources, changers)
            && self.targets_available(p, def.unkicked_cast_targets(), Some(id))
    }

    #[inline(never)]
    pub(super) fn alt_castable(
        &self,
        p: PlayerId,
        def: &crate::card::CardDef,
        id: ObjId,
        sorcery_timing: bool,
        sources: &Sources,
        changers: &[ObjId],
    ) -> bool {
        let Some(alt) = &def.alt_cost else {
            return false;
        };
        // The spell is its prototype face (CR 718.3b) or its cleave face
        // (CR 702.148a), as `CastAlt` casts it.
        let face = def
            .prototype_face
            .or(def.cleave_face)
            .map_or(def, |f| self.pool.get(f));
        // Qasali Ambusher: "... and as though it had flash" (CR 702.8a).
        // CR 718.3a: only the prototyped spell's characteristics say
        // whether it can be cast (Yeva's flash for green creature spells).
        if !self.timing_ok(p, face, id, sorcery_timing || alt.flash)
            || def.additional.sacrifice.is_some()
            || def.additional_or.is_some()
        {
            return false;
        }
        if let Some(c) = alt.condition
            && !self.condition_now(self.pool.condition(c), p, id)
        {
            return false;
        }
        // CR 119.7: a cost that has a player who can't gain life do so
        // can't be paid (Invigorate's ruling); one whose gain is only
        // replaced (Sulfuric Vortex) can.
        if alt.others_gain > 0
            && self
                .players_in_game()
                .any(|q| q != p && (self.cant_gain_life(q) || self.life_cant_change(q)))
        {
            return false;
        }
        if let Some(SacCost::Filter(f)) = &alt.cost.sacrifice
            && self
                .sacrifice_candidates(
                    p,
                    f,
                    id,
                    alt.cost
                        .sacrifices_for(crate::card::PaidFor::CastOrActivate),
                )
                .len()
                < alt.count.max(1) as usize
        {
            return false;
        }
        // "exile a creature card from your graveyard".
        if let Some(g) = &alt.cost.exile_cards
            && self.exile_candidates(p, g, id).len() < g.n as usize
        {
            return false;
        }
        // "exile a blue card from your hand", "discard two cards".
        if alt.cost.discard > 0
            && self
                .discard_candidates(p, alt.cost.discard_filter.as_ref(), id)
                .len()
                < alt.cost.discard as usize
        {
            return false;
        }
        if let Some((part, n)) = alt.cost.part
            && !self.cost_part_payable(p, part, n, id)
        {
            return false;
        }
        // CR 119.4: life can be paid only if the life total is at least
        // the amount.
        if alt.cost.life > 0
            && self.payable_cost_life(p) < i32::try_from(alt.cost.life).unwrap_or(i32::MAX)
        {
            return false;
        }
        // CR 601.2f: cost reductions (affinity) apply to an alternative
        // cost too.
        if !self.alt_payable(p, id, face, AltCast::AltCost, sources, changers) {
            return false;
        }
        // CR 601.2h: a tax paid beside it leaves the permanents it gives up
        // to be given up (Hand of Emrakul's four Spawn).
        // (An emerge sacrifice changes the mana, and is judged with it
        // above.)
        if alt.cost.gives_up_chosen() && !def.emerge {
            let basis = self.offer_basis(p, id, face, AltCast::AltCost);
            let req = self.cost_of(&basis, changers);
            let own = self.basis_sources(&basis, sources);
            let srcs = own.as_ref().unwrap_or(sources);
            if req.total() > 0
                && !self.chosen_cost_leaves_mana(
                    p,
                    &alt.whole_cost(),
                    id,
                    srcs,
                    &req,
                    None,
                    def.additional.life,
                )
            {
                return false;
            }
        }
        // CR 702.148a: cleaved, the spell's targets are its cleave face's.
        let def = def.cleave_face.map_or(def, |f| self.pool.get(f));
        self.way_targets_available(&self.offer_basis(p, id, def, AltCast::AltCost))
    }

    /// CR 702.188a: whether `p` may cast `id` for its web-slinging cost
    /// now: whenever they could cast it, with a creature to return
    /// (`web_slinging_returns`).
    #[cold]
    #[inline(never)]
    pub(super) fn web_slinging_castable(
        &self,
        p: PlayerId,
        def: &crate::card::CardDef,
        id: ObjId,
        sorcery_timing: bool,
        sources: &Sources,
    ) -> bool {
        if def.web_slinging.is_none() {
            return false;
        }
        if !self.timing_ok(p, def, id, sorcery_timing)
            || def.additional.sacrifice.is_some()
            || def.additional_or.is_some()
        {
            return false;
        }
        let basis = self.offer_basis(p, id, def, AltCast::WebSlinging);
        let changers = self.cost_changers();
        let mana = self.cost_of(&basis, &changers).total() > 0;
        if self.web_slinging_returns(p, mana).is_empty()
            || !self.basis_payable(&basis, sources, &changers)
        {
            return false;
        }
        match def.modes() {
            Some(modes) => modes
                .iter()
                .any(|m| self.as_spell(Some(id), || self.mode_targets_available(p, m, Some(id)))),
            None => self.targets_available(p, def.unkicked_cast_targets(), Some(id)),
        }
    }

    /// CR 702.190a: whether `p` may cast `id` for its sneak cost now: any
    /// time they could cast an instant during their declare blockers step,
    /// with an unblocked attacker to return.
    #[cold]
    #[inline(never)]
    pub(in crate::engine) fn sneak_castable(
        &self,
        p: PlayerId,
        def: &crate::card::CardDef,
        id: ObjId,
        sources: &Sources,
    ) -> bool {
        // Its own sneak, or one a permanent gives it (Ninja Teen).
        if def.sneak.is_none() && !(self.card_grants_live() && self.granted_sneak(id).is_some()) {
            return false;
        }
        if self.step != crate::turn::Step::DeclareBlockers || p != self.active_player {
            return false;
        }
        let changers = self.cost_changers();
        if !self.alt_payable(p, id, def, AltCast::Sneak, sources, &changers) {
            return false;
        }
        // CR 118.9d: an additional cost is paid too, by another permanent
        // than the attacker returned.
        let basis = self.offer_basis(p, id, def, AltCast::Sneak);
        let beside = |other: bool, own: &crate::card::Cost| {
            !self.sneak_returns(p, own, id).is_empty()
                && (def.additional_or.is_none() || {
                    let req = self.cost_of(&CostBasis { other, ..basis }, &changers);
                    self.cost_option_payable(p, own, id, sources, req, 0)
                })
        };
        if !beside(false, &def.additional)
            && !def
                .additional_or
                .as_deref()
                .is_some_and(|own| beside(true, own))
        {
            return false;
        }
        self.way_targets_available(&self.offer_basis(p, id, def, AltCast::Sneak))
    }

    /// Mayhem: a card its owner discarded this turn, in their graveyard,
    /// castable for its mayhem cost; timing rules still apply. A land
    /// isn't cast.
    #[cold]
    #[inline(never)]
    pub(super) fn mayhem_castable(&self, p: PlayerId, card: ObjId, sorcery_timing: bool) -> bool {
        let def = self.pool.get(self.objects[card].def);
        if def.mayhem.is_none() {
            return false;
        }
        if def.is_land() || !self.mayhem_discarded.contains(&card) {
            return false;
        }
        if !self.timing_ok(p, def, card, sorcery_timing) {
            return false;
        }
        let sources = self.mana_sources(p);
        if !self.alt_payable(
            p,
            card,
            def,
            AltCast::Mayhem,
            &sources,
            &self.cost_changers(),
        ) {
            return false;
        }
        self.way_targets_available(&self.offer_basis(p, card, def, AltCast::Mayhem))
    }

    /// CR 702.138a: a card with escape in the graveyard, castable for its
    /// escape cost with enough other cards to exile.
    #[cold]
    #[inline(never)]
    pub(super) fn escape_castable(&self, p: PlayerId, card: ObjId, sorcery_timing: bool) -> bool {
        let def = self.pool.get(self.objects[card].def);
        let Some(&(_, n, types)) = def.escape.as_deref() else {
            return false;
        };
        if !self.timing_ok(p, def, card, sorcery_timing) {
            return false;
        }
        // "Exile any number of other cards from your graveyard with four
        // or more card types among them" (Nethergoyf): the types among the
        // others, else enough other cards.
        let enough = if types > 0 {
            self.graveyard_types_except(p, card).len() >= u32::from(types)
        } else {
            self.player(p).graveyard.len() > n as usize
        };
        if !enough {
            return false;
        }
        let sources = self.mana_sources(p);
        if !self.alt_payable(
            p,
            card,
            def,
            AltCast::Escape,
            &sources,
            &self.cost_changers(),
        ) {
            return false;
        }
        self.way_targets_available(&self.offer_basis(p, card, def, AltCast::Escape))
    }

    /// Whether `card` (exiled) could be cast `alt`'s way now: a nonland
    /// card with targets for some mode, whose cost (if any) is payable.
    pub(super) fn exile_castable(&self, p: PlayerId, card: ObjId, alt: AltCast) -> bool {
        self.exile_castable_as(p, card, alt, self.objects[card].def)
    }

    /// The options to cast the exiled card `card` for the alternative cost
    /// `alt` gives a spell with those characteristics (none for
    /// `AltCast::None`), with its usual timing: as the card itself, and as
    /// each other face that is a spell of its own (CR 709.3, 712.11b,
    /// 715.3, 720.3a), each judged alone. A split card is cast as one half,
    /// never whole; an aftermath half only from a graveyard (CR 702.127a)
    /// and fused halves only from a hand (CR 702.102a). `allows`: whether
    /// the permission covers that face (`None`: the card itself). The same
    /// for a card in a graveyard (Sins of the Past), whose free casts are
    /// choices of their own: `Cast` is its own way from there (flashback).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn exile_cast_options(
        &self,
        p: PlayerId,
        card: ObjId,
        sorcery_timing: bool,
        alt: impl Fn(&crate::card::CardDef) -> AltCast,
        allows: impl Fn(Option<usize>) -> bool,
        options: &mut Vec<Choice>,
    ) {
        let main = self.objects[card].def;
        let def = self.pool.get(main);
        let in_grave = self.objects[card].zone == Zone::Graveyard;
        let mut offer = |choice: Choice, face: crate::card::CardRef, i: Option<usize>| {
            let d = self.pool.get(face);
            let alt = alt(d);
            let choice = match choice {
                Choice::Cast(card) if in_grave && alt == AltCast::Free => Choice::CastFree(card),
                Choice::CastFace { card, face } if in_grave && alt == AltCast::Free => {
                    Choice::CastFaceFree { card, face }
                }
                c => c,
            };
            if alt != AltCast::None
                && allows(i)
                && !options.contains(&choice)
                && self.timing_ok(p, d, card, sorcery_timing)
                && self.exile_castable_as(p, card, alt, face)
            {
                options.push(choice);
            }
        };
        for face in self.effect_cast_faces(card) {
            if face == main {
                offer(Choice::Cast(card), main, None);
            } else if let Some(i) = def.faces.iter().position(|f| *f == face) {
                let choice = Choice::CastFace {
                    card,
                    face: u8::try_from(i).unwrap_or(0),
                };
                offer(choice, face, Some(i));
            }
        }
        // CR 718.3: or as a prototyped spell, for {2} (airbent) or nothing
        // (plotted) all the same (CR 118.9).
        if let Some(face) = def.prototype_face {
            let free = Choice::CastFreePrototyped(card);
            match alt(self.pool.get(face)) {
                AltCast::Airbend => offer(
                    Choice::CastFaceAlt {
                        card,
                        face: GRANTED_PROTOTYPED,
                    },
                    face,
                    None,
                ),
                AltCast::Free => offer(free, face, None),
                _ => {}
            }
        }
    }

    /// The faces of an exiled card but its front that `pe` lets `p` cast
    /// free or for their mana costs (`PlayableExile::either_cost`), cast
    /// free.
    #[cold]
    #[inline(never)]
    pub(super) fn either_cost_faces(
        &self,
        p: PlayerId,
        pe: &crate::state::PlayableExile,
        sorcery_timing: bool,
        options: &mut Vec<Choice>,
    ) {
        let main = self.objects[pe.card].def;
        let faces = &self.pool.get(main).faces;
        for face in self.effect_cast_faces(pe.card) {
            let d = self.pool.get(face);
            if face == main || !pe.either_cost(d) {
                continue;
            }
            let Some(i) = faces.iter().position(|f| *f == face) else {
                continue;
            };
            let choice = Choice::CastFaceFree {
                card: pe.card,
                face: u8::try_from(i).unwrap_or(0),
            };
            if pe.allows_face(Some(i))
                && !options.contains(&choice)
                && self.timing_ok(p, d, pe.card, sorcery_timing)
                && self.exile_castable_as(p, pe.card, AltCast::Free, face)
            {
                options.push(choice);
            }
        }
    }

    /// `exile_castable`, the spell having the characteristics of `face`
    /// (CR 712.11c: only the face to be cast is evaluated).
    pub(in crate::engine) fn exile_castable_as(
        &self,
        p: PlayerId,
        card: ObjId,
        alt: AltCast,
        face: crate::card::CardRef,
    ) -> bool {
        if face == self.objects[card].def {
            self.exile_castable_judged(p, card, alt, face)
        } else {
            self.as_face(card, face, || {
                self.exile_castable_judged(p, card, alt, face)
            })
        }
    }

    fn exile_castable_judged(
        &self,
        p: PlayerId,
        card: ObjId,
        alt: AltCast,
        face: crate::card::CardRef,
    ) -> bool {
        let def = self.pool.get(face);
        // "Each player can't cast more than one spell each turn." (CR
        // 101.2): an effect's permission doesn't override it.
        // An effect that lets a card be cast doesn't override a "can't"
        // (CR 101.2): a cast by cascade or discover is still a cast, from
        // that zone, of that spell. Nor is one made, as an ability
        // resolves, with a split second spell on the stack (CR 702.61a).
        if def.is_land()
            || self.cast_forbidden(p)
            || self.split_second_on_stack()
            || self.play_from_banned(card, p)
            || self.graveyard_only_elsewhere(def, card)
            || self.spell_banned(p, card, face, alt.x_is_zero())
            || !self.cast_only_ok(p, def, card)
        {
            return false;
        }
        let b = self.offer_basis(p, card, def, alt);
        let targets_ok = self.as_spell(Some(card), || match def.modes() {
            Some(modes) => modes.iter().any(|m| {
                self.mode_targets_available(p, m, Some(card)) && self.zero_x_fits(&b, &m.targets)
            }),
            None => {
                self.spell_targets_available(&b)
                    && (def.kicked_drops.is_some()
                        || self.zero_x_fits(&b, def.unkicked_cast_targets()))
            }
        });
        if !targets_ok {
            return false;
        }
        // A cost the card doesn't have can't be paid (CR 118.6).
        let has_cost = match alt {
            AltCast::Madness => {
                def.madness.is_some()
                    || self
                        .exile_casts
                        .as_ref()
                        .is_some_and(|e| e.madness_granted.contains(&card))
            }
            AltCast::Miracle => def.miracle.is_some() || self.miracle_granted(card).is_some(),
            // A card foretold by a grant keeps its foretell cost (Dream
            // Devourer).
            AltCast::Foretell => {
                def.foretell.is_some()
                    // A mana cost it lacks, reduced, is still none (CR
                    // 118.6a).
                    || self.objects[card].alt == AltCast::Foretold && !def.no_mana_cost
            }
            // "by paying an amount of {E} equal to its mana value" (CR
            // 107.14: no more energy than the player has).
            AltCast::PayEnergy => self.player(p).energy >= def.mana_cost.mana_value(),
            // "by paying life equal to the spell's mana value" (Bismuth
            // Mindrender; CR 119.4: no more life than the player has).
            AltCast::PayLife => {
                self.payable_cost_life(p)
                    >= i32::try_from(def.mana_cost.mana_value()).unwrap_or(i32::MAX)
            }
            // Its mana cost, which a card may lack (CR 202.1b).
            AltCast::None => !def.no_mana_cost,
            _ => true,
        };
        // CR 601.2f-h: what payment charges, without paying its mana cost
        // too: its additional costs (Improvised Club's sacrifice) and cost
        // increases, and a spree or tiered spell's mode (Shifting Grift off
        // Sram's Expertise, CR 702.172a, 702.183a).
        let (sources, changers) = (self.mana_sources(p), self.cost_changers());
        has_cost
            && self.alt_payable(p, card, def, alt, &sources, &changers)
            && self.x_targets_payable(&b, &sources, &changers)
    }

    /// CR 302.6: whether the permanent `o` is a creature its controller
    /// hasn't controlled continuously since their most recent turn began,
    /// without haste: its {T} and {Q} abilities, mana abilities included,
    /// can't be activated.
    #[inline]
    pub(in crate::engine) fn summoning_sick(
        &self,
        o: &crate::state::GameObject,
        c: &crate::state::Characteristics,
    ) -> bool {
        c.is_creature()
            && !o.controlled_since_turn_start
            && !c.has(Keyword::Haste)
            && !self.activates_as_haste(o.controller)
    }

    /// CR 602.5, 605.1a: whether `p` can activate no mana ability of the
    /// permanent `id` (characteristics `c`) now, whatever it costs: "its
    /// activated abilities can't be activated" (Arrest, Stony Silence), a
    /// chosen name (Phyrexian Revoker), or a "can't activate abilities"
    /// effect on the player that covers mana abilities (Grand Abolisher).
    /// Every list of mana sources asks this; a mana ability with a cost of
    /// its own is also judged as an ability (`activation_allowed`).
    #[inline]
    pub(in crate::engine) fn mana_abilities_barred(
        &self,
        p: PlayerId,
        id: ObjId,
        c: &crate::state::Characteristics,
    ) -> bool {
        c.has(Keyword::CantActivate)
            || (!self.shared_hands().is_empty() && self.hand_shared(p))
            || (self.player_static_sources > 0
                && (self.name_cant_activate(id, true) || self.mana_silenced(p, id)))
    }

    /// CR 602.5: whether `p` may activate the ability `a` (`ab`) of
    /// `source` now, its costs and targets aside. Every list of activated
    /// abilities asks this, for a permanent or for a card in a hand, a
    /// graveyard or exile, and so does the payment that activates a mana
    /// ability:
    ///
    /// - the time: "Activate only as a sorcery" (CR 602.5d) and a loyalty
    ///   ability (CR 606.3) need `sorcery_timing`, unless an effect lets
    ///   the permanent's be activated any time an instant could be cast
    ///   (Jace's Machinations; Teferi, Master of Time; Leonin Shikari);
    /// - the ability's own restrictions and the effects that forbid
    ///   activating it (`activation_allowed`);
    /// - how often: "only once each turn" (`per_turn`), a crafted ability
    ///   under Locus of Enlightenment, a keyword's limit
    ///   (`keyword_allows`), and a planeswalker's one loyalty ability a
    ///   turn (`loyalty_room`).
    pub(in crate::engine) fn activation_permitted(
        &self,
        p: PlayerId,
        source: ObjId,
        a: AbilityId,
        ab: &crate::card::ActivatedAbility,
        sorcery_timing: bool,
    ) -> bool {
        let loyalty = ab.is_loyalty();
        if (ab.sorcery_speed || loyalty)
            && !sorcery_timing
            && !(loyalty && self.loyalty_any_time_for(p, source))
            && !(self.static_in_play(StaticKinds::ACTIVATE_RULE)
                && self.objects[source].zone == Zone::Battlefield
                && self.activate_rule(p, source, ab, false))
        {
            return false;
        }
        // "The scavenge cost is equal to its mana cost" (Varolz, the
        // Scar-Striped) for a card with none: it can't be paid (CR 118.6).
        if ab.cost.own_mana
            && self
                .objects
                .get(source)
                .is_none_or(|o| self.lacks_mana_cost(o))
        {
            return false;
        }
        self.activation_allowed(ab, a, p, source)
            && !(ab.per_turn > 0
                && self.uses_spent(&self.activated_once, source, a, usize::from(ab.per_turn)))
            && !(self.granted_once_sources > 0 && self.once_used(source, a))
            && ab.keyword.is_none_or(|k| self.keyword_allows(k, source, a))
            && (!loyalty || self.loyalty_room(p, source, ab))
    }

    /// Whether `log` (`activated_once` or `activated_ever`) has every use
    /// of the ability `a` of `id` that `each` a time allows: that many for
    /// each instance of it the object has (CR 113.2c).
    pub(in crate::engine) fn uses_spent(
        &self,
        log: &[(ObjId, AbilityId)],
        id: ObjId,
        a: AbilityId,
        each: usize,
    ) -> bool {
        let used = log.iter().filter(|x| **x == (id, a)).count();
        if used < each {
            return false;
        }
        let ever = std::ptr::eq(log, self.activated_ever.as_slice());
        let used = used.saturating_sub(self.lapsed_uses(id, a, ever));
        used >= each && used >= each * self.ability_instances(id, a)
    }

    /// How many recorded uses of `id`'s ability `a` were of one it had from
    /// an object that no longer gives it (CR 602.5c): the same ability of
    /// another object, or of that card returned, is unused.
    pub(in crate::engine) fn lapsed_uses(&self, id: ObjId, a: AbilityId, ever: bool) -> usize {
        let of = |u: &&BorrowedUse| u.by == id && u.ability == a && u.ever == ever;
        if !self.borrowed_uses.iter().any(|u| of(&u)) {
            return 0;
        }
        let lenders = self.lenders_of(id, a);
        self.borrowed_uses
            .iter()
            .filter(of)
            .filter(|u| !lenders.contains(&u.from))
            .count()
    }

    /// `id`'s ability `a`, whose uses are limited, is about to be recorded
    /// as used: if `id` has it from other objects, of which one.
    pub(in crate::engine) fn note_borrowed_use(&mut self, id: ObjId, a: AbilityId, ever: bool) {
        if self.grant_sources == 0 {
            return;
        }
        let lenders = self.lenders_of(id, a);
        if lenders.is_empty() {
            return;
        }
        let uses = |from: ObjId| {
            self.borrowed_uses
                .iter()
                .filter(|u| u.by == id && u.ability == a && u.ever == ever && u.from == from)
                .count()
        };
        // Its own instances first, then the lender used least.
        let log = if ever {
            &self.activated_ever
        } else {
            &self.activated_once
        };
        let all = log.iter().filter(|x| **x == (id, a)).count();
        let lent = self
            .borrowed_uses
            .iter()
            .filter(|u| u.by == id && u.ability == a && u.ever == ever)
            .count();
        let own = self.ability_instances(id, a).saturating_sub(lenders.len());
        if own > all.saturating_sub(lent) {
            return;
        }
        if let Some(from) = lenders.into_iter().min_by_key(|x| uses(*x)) {
            self.borrowed_uses.push(BorrowedUse {
                by: id,
                ability: a,
                from,
                ever,
            });
        }
    }

    /// The objects `id` has the activated ability `ability` from now, by a
    /// static "has all activated abilities of ..."
    /// (`Modification::AddActivatedOf`).
    #[cold]
    #[inline(never)]
    pub(in crate::engine) fn lenders_of(
        &self,
        id: ObjId,
        ability: AbilityId,
    ) -> SmallVec<[ObjId; 2]> {
        use crate::card::{CountExpr, Modification};
        let mut out = SmallVec::new();
        for source in self.battlefield.iter().copied() {
            let Some(chars) = self.characteristics(source) else {
                continue;
            };
            let you = self.objects[source].controller;
            for have in &chars.abilities {
                let AbilityDef::Static(lending) = self.pool.ability(*have) else {
                    continue;
                };
                let Some(from) = lending.parts.iter().find_map(|part| match part {
                    Modification::AddActivatedOf(from)
                    | Modification::AddActivatedKindOf(_, from) => Some(&**from),
                    _ => None,
                }) else {
                    continue;
                };
                if !self.filter_matches(&lending.affected, id, source, you) {
                    continue;
                }
                let (among, filter): (Vec<ObjId>, _) = match from {
                    CountExpr::Permanents(filter) => (self.battlefield.clone(), Some(filter)),
                    CountExpr::CardsInGraveyard(filter) => {
                        (self.player(you).graveyard.clone(), filter.as_ref())
                    }
                    CountExpr::CardsInAllGraveyards(filter) => (
                        self.players
                            .iter()
                            .flat_map(|p| p.graveyard.iter().copied())
                            .collect(),
                        filter.as_ref(),
                    ),
                    CountExpr::ExiledWith(filter) => {
                        (self.exiled_with(source).collect(), filter.as_ref())
                    }
                    CountExpr::LibraryTop => (
                        self.player(you)
                            .library
                            .last()
                            .copied()
                            .into_iter()
                            .collect(),
                        None,
                    ),
                    _ => continue,
                };
                out.extend(among.into_iter().filter(|lender| {
                    let o = &self.objects[*lender];
                    if *lender == id {
                        return false;
                    }
                    if o.zone == Zone::Battlefield {
                        return self
                            .characteristics(*lender)
                            .is_some_and(|its| its.abilities.contains(&ability))
                            && filter.is_none_or(|f| self.filter_matches(f, *lender, source, you));
                    }
                    let its = self.base_characteristics(o);
                    its.abilities.contains(&ability)
                        && filter.is_none_or(|f| f.matches(*lender, o.owner, &its, None, Some(you)))
                }));
            }
        }
        out
    }

    /// How many instances of the ability `a` the object `id` has (CR
    /// 113.2c), at least 1.
    #[cold]
    #[inline(never)]
    pub(in crate::engine) fn ability_instances(&self, id: ObjId, a: AbilityId) -> usize {
        self.characteristics(id)
            .map_or(1, |c| c.abilities.iter().filter(|x| **x == a).count())
            .max(1)
    }

    /// CR 602.5b: an ability's own restrictions on when it may be
    /// activated ("Activate only during your upkeep", "Activate only if you
    /// control an enchantment"), judged for the activating player.
    pub(in crate::engine) fn activation_allowed(
        &self,
        ab: &crate::card::ActivatedAbility,
        ability: AbilityId,
        p: PlayerId,
        source: ObjId,
    ) -> bool {
        ab.conditions
            .iter()
            .all(|c| self.condition_now(c, p, source))
            && !(ab.once_ever && self.uses_spent(&self.activated_ever, source, ability, 1))
            // Pithing Needle (CR 201.3, 605.1a); Grand Abolisher (CR
            // 101.2).
            // Sen Triplets.
            && !self.hand_shared(p)
            && !(self.player_static_sources > 0
                && (self.name_cant_activate(source, ab.is_mana_ability())
                    || self.activation_silenced(p, source, ab.is_mana_ability(), ab.is_loyalty())))
            // "... or activate planeswalkers' loyalty abilities this turn"
            // (Revel in Silence).
            && !(ab.is_loyalty()
                && !self.player_rules.is_empty()
                && self.player_rule(p, crate::card::PlayerRuleKind::CantCastOrLoyalty))
    }

    /// Whether an ability with this keyword may be activated now (CR
    /// 702.142a boast: only if the creature attacked this turn, once each
    /// turn; CR 702.177a exhaust, 702.193a power-up: only once).
    pub(super) fn keyword_allows(&self, k: ActivatedKeyword, id: ObjId, a: AbilityId) -> bool {
        if k == ActivatedKeyword::PowerUp && (self.no_powerup_turn || self.pool.powerup_again) {
            // Kang the Conqueror's extra turn; Wonder Man, Hollywood
            // Hero: "Each power-up ability of permanents you control can
            // be activated an additional time."
            if self.no_powerup_turn {
                return false;
            }
            let p = self.objects[id].controller;
            let more = self
                .battlefield
                .iter()
                .filter(|s| self.objects[**s].controller == p)
                .filter_map(|s| self.characteristics(*s))
                .map(|c| {
                    c.abilities
                        .iter()
                        .filter(|x| matches!(self.pool.ability(**x), AbilityDef::PowerUpAgain))
                        .count()
                })
                .sum::<usize>();
            return !self.uses_spent(&self.activated_ever, id, a, 1 + more);
        }
        // CR 702.49a: ninjutsu's "only while an attacker is unblocked" is
        // its cost, a creature to return. Equip {X} is any equip ability.
        if k == ActivatedKeyword::OnStack {
            return self.is_in(id, Zone::Stack);
        }
        if k.returns_attacker() || k == ActivatedKeyword::OwnManaValue {
            return true;
        }
        if k.once_ever() {
            !self.uses_spent(&self.activated_ever, id, a, 1) || self.exhaust_again(k, id)
        } else if self.static_in_play(StaticKinds::ACTIVATE_RULE)
            && k == ActivatedKeyword::Boast
            && let AbilityDef::Activated(ab) = self.pool.ability(a)
            && self.activate_rule(self.objects[id].controller, id, ab, true)
        {
            // "Creatures you control can boast twice during each of your
            // turns rather than once." (Birgi, God of Storytelling).
            self.attackers_this_turn.contains(&id)
                && !self.uses_spent(&self.activated_once, id, a, 2)
        } else {
            self.attackers_this_turn.contains(&id)
                && !self.uses_spent(&self.activated_once, id, a, 1)
        }
    }

    /// Elvish Refueler: "During your turn, as long as you haven't activated
    /// an exhaust ability this turn, you may activate exhaust abilities as
    /// though they haven't been activated." For the exhaust ability of
    /// `id`, whose controller has such a permanent.
    fn exhaust_again(&self, k: ActivatedKeyword, id: ObjId) -> bool {
        if k != ActivatedKeyword::Exhaust || !self.pool.exhaust_again {
            return false;
        }
        let p = self.objects[id].controller;
        self.active_player == p
            && self.tallied(crate::card::TurnEvent::ExhaustActivated, p) == 0
            && self.battlefield.iter().any(|s| {
                self.objects[*s].controller == p
                    && self.characteristics(*s).is_some_and(|c| {
                        c.abilities
                            .iter()
                            .any(|x| matches!(self.pool.ability(*x), AbilityDef::ExhaustAgain))
                    })
            })
    }
}
