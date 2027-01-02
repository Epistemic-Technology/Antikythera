//! The CR 613 layer system: derives every object's current characteristics
//! from printed values, counters, stored continuous effects, and the static
//! abilities of permanents on the battlefield.
//!
//! Within a layer, effects apply in timestamp order (CR 613.7) except that an
//! effect that depends on another applies after it (CR 613.8). An effect
//! that has started to apply keeps applying in later layers to the same
//! objects even if its ability is removed along the way (CR 613.6), and
//! effects of static abilities exist only while the ability does (CR 611.3).

use smallvec::SmallVec;

use crate::card::{
    AbilityDef, AbilityId, KeywordSet, Layer, Modification, ObjFilter, PtValue, StaticCondition,
    Subtype,
};
use crate::ids::{ObjId, PlayerId, Timestamp};
use crate::state::{Affected, Characteristics, Derived, GameState, Zone, pt16};

/// Where an effect comes from, for identity across layers.
#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug)]
enum Origin {
    Stored(usize),
    Static {
        source: ObjId,
        ability: AbilityId,
    },
    /// What an object's own state gives it: a keyword counter, the haste of
    /// a dashed creature (`own_keywords`).
    Own(ObjId),
}

struct Live {
    origin: Origin,
    source: Option<ObjId>,
    controller: Option<PlayerId>,
    timestamp: Timestamp,
    /// Locked once the effect starts applying (CR 613.6).
    affected: Option<SmallVec<[ObjId; 4]>>,
    /// Has applied in some layer; from then on it keeps applying (CR 613.6).
    started: bool,
    /// Its ability was gone by the time it would have started (CR 613.8
    /// existence dependency); it never applies.
    dead: bool,
    filter: Option<ObjFilter>,
    parts: SmallVec<[Modification; 2]>,
}

/// The positions of `Work::ids`, by arena slot as `CharMap` keys them: a
/// lookup is two array reads and a key compare rather than a hash probe
/// (the pass asks for every object each effect touches). A repeated id
/// keeps its last position, as collecting into a map did.
#[derive(Clone)]
struct WorkIndex {
    /// Per arena slot: 1 + the position in `entries` of that slot's id,
    /// or 0.
    slots: Vec<u32>,
    /// Each distinct id and its position in `ids`.
    entries: Vec<(ObjId, usize)>,
}

impl WorkIndex {
    #[inline]
    fn slot(id: ObjId) -> usize {
        use slotmap::Key;
        (id.data().as_ffi() & 0xffff_ffff) as usize
    }

    fn new(ids: &[ObjId]) -> WorkIndex {
        let len = ids.iter().map(|id| Self::slot(*id) + 1).max().unwrap_or(0);
        let mut index = WorkIndex {
            slots: vec![0; len],
            entries: Vec::with_capacity(ids.len()),
        };
        for (i, id) in ids.iter().enumerate() {
            let s = Self::slot(*id);
            match index.slots[s].checked_sub(1).map(|e| e as usize) {
                Some(e) if index.entries[e].0 == *id => index.entries[e].1 = i,
                _ => {
                    // Live objects never share a slot; another id there
                    // would be a stale key, which no pass is given.
                    debug_assert_eq!(index.slots[s], 0, "two live objects in one arena slot");
                    index.entries.push((*id, i));
                    index.slots[s] =
                        u32::try_from(index.entries.len()).expect("fewer objects than u32::MAX");
                }
            }
        }
        index
    }

    #[inline]
    #[allow(clippy::trivially_copy_pass_by_ref)] // the map's signature, so callers are unchanged
    fn get(&self, id: &ObjId) -> Option<&usize> {
        let e = (*self.slots.get(Self::slot(*id))? as usize).checked_sub(1)?;
        match self.entries.get(e) {
            Some((k, i)) if k == id => Some(i),
            _ => None,
        }
    }

    /// The number of distinct ids.
    fn len(&self) -> usize {
        self.entries.len()
    }
}

impl std::ops::Index<&ObjId> for WorkIndex {
    type Output = usize;
    #[inline]
    fn index(&self, id: &ObjId) -> &usize {
        self.get(id).expect("an object of the pass")
    }
}

/// Working characteristics of every object plus per-object flags.
struct Work<'a> {
    state: &'a GameState,
    ids: Vec<ObjId>,
    index: WorkIndex,
    chars: Vec<Characteristics>,
    /// A permanent about to enter, judged as if on the battlefield under
    /// this controller (CR 614.12); it is the last of `ids`.
    entering: Option<(ObjId, PlayerId)>,
    /// `entering` is not entering: a card judged where it is, for its
    /// characteristic-defining ability (`off_battlefield_pt`). A count of
    /// permanents leaves it out (`counted`), and the effects of others
    /// don't apply to it (`matching_in`).
    elsewhere: bool,
    /// CR 305.7: lost the abilities of its rules text.
    lost_printed: Vec<bool>,
    /// The characteristics a first pass ended with, in `ids` order. A
    /// condition on power or toughness that gates an effect in an earlier
    /// layer ("as long as this creature's power is 5 or greater, it can
    /// attack as though it didn't have defender") is judged against these,
    /// since the working power is not final until the last layers.
    settled: Option<Vec<Characteristics>>,
    /// Set while such a condition is being judged.
    use_settled: std::cell::Cell<bool>,
    /// A first pass met such a condition: run the second.
    needs_settled: std::cell::Cell<bool>,
    /// Some object's abilities changed in layer 6 (an ability granted or
    /// all removed, or the rules text's lost to a land type): only then
    /// are the static masks worked out again for the later layers.
    abilities_changed: bool,
    /// The last `gather_statics` met a condition that doesn't hold and that
    /// an effect of the same layer may make hold.
    unmet: std::cell::Cell<bool>,
}

impl Work<'_> {
    fn get(&self, id: ObjId) -> Option<&Characteristics> {
        self.index.get(&id).map(|i| &self.chars[*i])
    }

    /// The controller an object has, or will have as it enters.
    fn controller_of(&self, id: ObjId) -> PlayerId {
        match self.entering {
            Some((e, p)) if e == id => p,
            _ => self.state.objects[id].controller,
        }
    }

    fn on_battlefield(&self, id: ObjId) -> bool {
        self.state
            .objects
            .get(id)
            .is_some_and(|o| o.zone == Zone::Battlefield)
    }

    /// Notes a read off the board if `matching` makes one for `filter`:
    /// only a filter judged by working characteristics, controllers and
    /// attachments alone reads nothing else.
    fn note_filter(filter: &ObjFilter) {
        if filter.paired
            || filter.chosen_linked
            || filter.same.is_some()
            || filter.combat_with.is_some()
            || filter.needs_state_any()
        {
            read_off_board();
        }
    }

    /// Whether `source` is attached to `id`.
    fn is_host(&self, source: Option<ObjId>, id: ObjId) -> bool {
        source
            .and_then(|s| self.state.objects.get(s))
            .and_then(|o| o.attached_to)
            == Some(id)
    }

    /// Objects a filter matches, judged for an effect from `source`
    /// controlled by `controller`.
    fn matching(
        &self,
        filter: &ObjFilter,
        source: Option<ObjId>,
        controller: Option<PlayerId>,
    ) -> SmallVec<[ObjId; 4]> {
        self.matching_in(&self.chars, filter, source, controller)
    }

    /// `matching` for a count of permanents (CR 109.2: those on the
    /// battlefield): a permanent entering counts itself, a card in a
    /// graveyard or a hand doesn't (Master of Etherium, CR 604.3).
    fn counted(
        &self,
        filter: &ObjFilter,
        source: Option<ObjId>,
        controller: Option<PlayerId>,
    ) -> SmallVec<[ObjId; 4]> {
        let mut out = self.matching(filter, source, controller);
        if self.elsewhere
            && let Some((e, _)) = self.entering
        {
            out.retain(|id| *id != e);
        }
        out
    }

    /// Whether a live effect only changes the rules about objects.
    fn only_rules(&self, l: &Live) -> bool {
        l.parts.iter().all(|p| match p {
            Modification::AddKeywords(ks) => crate::card::KeywordSet::RULES.contains_all(*ks),
            Modification::AddAbility(a) => matches!(
                self.state.pool.ability(*a),
                AbilityDef::BlockRule(_) | AbilityDef::Untargetable(_)
            ),
            _ => false,
        })
    }

    /// What a live effect applies to. One that only changes the rules
    /// ("creatures with power 3 or greater don't untap ...", Meekstone;
    /// "creatures without flying can't block this turn", Falter) is judged
    /// by the characteristics all the layers leave (CR 613.11), which a
    /// first pass finds.
    fn affected_by(&self, l: &Live) -> SmallVec<[ObjId; 4]> {
        let filter = l.filter.as_ref().expect("filter or locked set");
        if filter_reads_late(filter) && self.only_rules(l) {
            self.needs_settled.set(true);
            if let Some(settled) = &self.settled {
                return self.matching_in(settled, filter, l.source, l.controller);
            }
        }
        self.matching(filter, l.source, l.controller)
    }

    /// `matching`, judged by `chars` (in `ids` order).
    fn matching_in(
        &self,
        chars: &[Characteristics],
        filter: &ObjFilter,
        source: Option<ObjId>,
        controller: Option<PlayerId>,
    ) -> SmallVec<[ObjId; 4]> {
        Self::note_filter(filter);
        // Soulbond (CR 702.95b): the source and its partner, if paired.
        if filter.paired {
            return source
                .and_then(|s| Some((s, self.state.partner(s)?)))
                .filter(|(s, t)| self.on_battlefield(*s) && self.on_battlefield(*t))
                .map(|(s, t)| [s, t])
                .into_iter()
                .flatten()
                .collect();
        }
        // "The chosen creature gets +3/+3" (Tyrannical Pitlord): what the
        // source chose as it entered.
        if filter.chosen_linked {
            return source
                .filter(|s| self.on_battlefield(*s))
                .and_then(|s| {
                    self.state
                        .chosen_links
                        .iter()
                        .rev()
                        .find(|(src, _)| *src == s)
                        .map(|(_, t)| *t)
                })
                .filter(|t| self.on_battlefield(*t))
                .into_iter()
                .collect();
        }
        if filter.enchanted {
            return source
                .and_then(|s| self.state.objects.get(s))
                .and_then(|o| o.attached_to)
                .filter(|t| self.on_battlefield(*t))
                // "As long as equipped creature is attacking, it has first
                // strike ..." (The Masamune).
                .filter(|t| {
                    !filter.attacking
                        || self
                            .state
                            .combat
                            .as_ref()
                            .is_some_and(|cb| cb.attackers.iter().any(|a| a.id == *t))
                })
                .into_iter()
                .collect();
        }
        // "Creatures you control that are enchanted" (CR 303.4), "equipped
        // creatures": judged with the Auras' and Equipment's working
        // characteristics (`status_ok` would ask the cache being built).
        // "Modified" (CR 700.9) likewise asks what is attached (Upriser
        // Renegade's count of other modified creatures).
        let attached = filter.status.enchanted.is_some()
            || filter.status.equipped
            || filter.status.enchanted_or_equipped
            || filter.status.modified;
        let rest = if attached {
            let mut g = filter.clone();
            g.status.enchanted = None;
            g.status.aura_yours = false;
            g.status.equipped = false;
            g.status.enchanted_or_equipped = false;
            g.status.modified = false;
            std::borrow::Cow::Owned(g)
        } else {
            std::borrow::Cow::Borrowed(filter)
        };
        // With no object listed twice the working characteristics are read
        // by position, as `gather_statics` does.
        let in_step = self.index.len() == self.ids.len();
        self.ids
            .iter()
            .enumerate()
            .filter(|&(i, id)| {
                // A card judged where it is only by its own ability (CR
                // 604.3): an effect on permanents isn't on it.
                let affectable = self.state.objects[*id].zone == Zone::Battlefield
                    || self.entering.is_some_and(|(e, _)| e == *id)
                        && (!self.elsewhere || source == Some(*id));
                let c = if in_step {
                    &chars[i]
                } else {
                    &chars[self.index[id]]
                };
                affectable
                    && filter.matches(*id, self.controller_of(*id), c, source, controller)
                    // "Enchanted creature gets +1/+1 for each other
                    // creature you control" (Bravado): not the source's
                    // host.
                    && !(filter.not_attached && self.is_host(source, *id))
                    // "Commander creatures you own" (Flaming Fist): the
                    // effect's controller owns it.
                    && (!filter.status.you_own
                        || controller.is_some_and(|p| self.state.objects[*id].owner == p))
                    // "Creatures you control but don't own" (Laughing
                    // Jasper Flint).
                    && (!filter.status.not_own
                        || controller.is_some_and(|p| self.state.objects[*id].owner != p))
                    && self.status_ok_working(&rest, *id, c)
                    // "Creatures blocking or blocked by this creature have
                    // lifelink." (Alms Beast, CR 509.1g): the combat as it
                    // is; a change to it bumps the cache (`combat_bump`).
                    && self.state.combat_with_ok(filter.combat_with, source, *id)
                    // "Each creature that's attacking one of your opponents
                    // has trample." (Oviya): judged for the effect's
                    // controller; only the attack target, no
                    // characteristics.
                    && (!(filter.status.attacking_opponent || filter.status.attacking_you_player)
                        || controller
                            .is_some_and(|p| self.state.player_quals_ok(&filter.status, *id, p)))
                    // "Creatures attacking enchanted player have trample."
                    // (Curse of Hospitality): the player the source enchants.
                    && (!filter.status.attacking_enchanted_player
                        || source.and_then(|s| self.state.attached_player_of(s)).is_some_and(|p| {
                            self.state
                                .combat
                                .as_ref()
                                .and_then(|cb| cb.attacker(*id))
                                .is_some_and(|a| a.attacking == crate::state::Target::Player(p))
                        }))
                    && (!attached || self.attached_ok(filter, *id, controller))
                    // "Auras attached to permanents you control" (Umbra
                    // Mystic): the host is the effect's controller's.
                    && (filter.status.on != Some(crate::card::OnHost::PermanentYouControl)
                        || self.state.objects[*id].attached_to.is_some_and(|h| {
                            controller.is_some_and(|p| self.controller_of(h) == p)
                        }))
            })
            .map(|(_, id)| *id)
            .collect()
    }

    /// `GameState::status_ok` for a filter with alternatives, each side
    /// matched against the working characteristics (`status_ok` itself
    /// would ask for the characteristics being built, and recurse):
    /// "Insects and Spiders you control get +1/+1".
    fn status_ok_working(&self, f: &ObjFilter, id: ObjId, c: &Characteristics) -> bool {
        // "Creatures you control with toxic have lifelink" (Skrelv's
        // Hive, CR 702.164): toxic among the working abilities, not the
        // cache being built (which would recurse).
        if f.status.toxic {
            if !c
                .abilities
                .iter()
                .any(|a| matches!(self.state.pool.ability(*a), AbilityDef::Toxic(_)))
            {
                return false;
            }
            let mut g = f.clone();
            g.status.toxic = false;
            return self.status_ok_working(&g, id, c);
        }
        // "Each creature you control with a mana ability gets +2/+2"
        // (Raggadragga): the working abilities likewise.
        let q = &f.status;
        if q.has_mana_ability || q.no_mana_ability || q.has_activated || q.has_nonmana_activated {
            let has = |mana, other| self.state.chars_have_ability(c, mana, other);
            if (q.has_mana_ability && !has(true, false))
                || (q.no_mana_ability && has(true, false))
                || (q.has_activated && !has(true, true))
                || (q.has_nonmana_activated && !has(false, true))
            {
                return false;
            }
            let mut g = f.clone();
            g.status.has_mana_ability = false;
            g.status.no_mana_ability = false;
            g.status.has_activated = false;
            g.status.has_nonmana_activated = false;
            return self.status_ok_working(&g, id, c);
        }
        // "+1/+1 for each Aura you control that's attached to a creature"
        // (Sage's Reverie, CR 303.4): the host's working characteristics,
        // not the cache being built (which would recurse).
        if let Some(on) = f.status.on {
            let host_id = self.state.objects.get(id).and_then(|o| o.attached_to);
            let host = host_id.and_then(|h| self.index.get(&h).map(|wi| self.chars[*wi]));
            let ok = host.is_some_and(|h| match on {
                crate::card::OnHost::Creature => h.is_creature(),
                crate::card::OnHost::Land => h.is_land(),
                crate::card::OnHost::CreatureOrLand => h.is_creature() || h.is_land(),
                // The effect's controller is judged by `matching`.
                crate::card::OnHost::Permanent | crate::card::OnHost::PermanentYouControl => true,
                crate::card::OnHost::Nothing => false,
                crate::card::OnHost::CreatureYouControl => {
                    h.is_creature()
                        && host_id
                            .is_some_and(|hid| self.controller_of(hid) == self.controller_of(id))
                }
            });
            if !ok {
                return false;
            }
            let mut g = f.clone();
            g.status.on = None;
            return self.status_ok_working(&g, id, c);
        }
        // "Each creature with the greatest mana value has protection from
        // each color." (Favor of the Mighty): mana value isn't a layered
        // characteristic (CR 202.3; a copy's comes from its definition),
        // so it is compared among the permanents that match the rest of
        // the filter by their working characteristics; ties all match.
        if f.status.greatest == Some(crate::card::Stat::ManaValue) && f.or.is_none() {
            let mut g = f.clone();
            g.status.greatest = None;
            g.status.greatest_all = false;
            g.status.least = false;
            g.who = None;
            g.relation = crate::card::Relation::Any;
            let mv = |x: ObjId| self.state.mana_value(&self.state.objects[x]);
            let mine = mv(id);
            let me = self.controller_of(id);
            let beaten = self.ids.iter().any(|&x| {
                x != id
                    && self.on_battlefield(x)
                    && (f.status.greatest_all || self.controller_of(x) == me)
                    && self.get(x).is_some_and(|cx| {
                        g.matches(x, self.controller_of(x), cx, None, None)
                            && self.status_ok_working(&g, x, cx)
                    })
                    && if f.status.least {
                        mv(x) < mine
                    } else {
                        mv(x) > mine
                    }
            });
            return !beaten && self.status_ok_working(&g, id, c);
        }
        let Some(alt) = &f.or else {
            return self.state.status_ok(f, id);
        };
        // Neither side has state to judge: the sides' characteristics,
        // without a copy of the filter.
        if !f.needs_state_own() && !alt.needs_state() {
            return f.matches(id, self.controller_of(id), c, None, None);
        }
        let base = ObjFilter {
            or: None,
            ..f.clone()
        };
        let side = |g: &ObjFilter| {
            g.matches(id, self.controller_of(id), c, None, None) && self.status_ok_working(g, id, c)
        };
        side(&base) || side(alt)
    }

    /// `status.enchanted` and `status.equipped` for `id`, from the working
    /// characteristics of what is attached to it.
    /// With `status.aura_yours`, an Aura `controller` controls ("enchanted
    /// by an Aura you control").
    fn attached_ok(&self, filter: &ObjFilter, id: ObjId, controller: Option<PlayerId>) -> bool {
        let has = |sub: Subtype| {
            self.ids.iter().any(|a| {
                self.on_battlefield(*a)
                    && self.state.objects[*a].attached_to == Some(id)
                    && self.chars[self.index[a]].has_subtype(sub)
                    && (!filter.status.aura_yours
                        || sub != Subtype::AURA
                        || controller.is_some_and(|p| self.controller_of(*a) == p))
            })
        };
        let is = |a: ObjId, sub: Subtype| {
            self.index
                .get(&a)
                .is_some_and(|i| self.chars[*i].has_subtype(sub))
        };
        filter
            .status
            .enchanted
            .is_none_or(|e| has(Subtype::AURA) == e)
            && (!filter.status.equipped || has(Subtype::EQUIPMENT))
            && (!filter.status.enchanted_or_equipped
                || has(Subtype::AURA)
                || has(Subtype::EQUIPMENT))
            && (!filter.status.modified
                || self
                    .state
                    .modified(id, |a| is(a, Subtype::EQUIPMENT), |a| is(a, Subtype::AURA)))
    }
}

/// Compute the characteristics of every battlefield object.
pub fn compute_battlefield(state: &GameState) -> Derived {
    compute(state, None)
}

thread_local! {
    /// Set by a pass that read something off the board (`read_off_board`).
    static OFF_BOARD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Notes that the pass under way read something off the board. The board
/// is what a change to always invalidates the cache: the permanents on
/// the battlefield (their definitions, counters, attachments, controllers
/// and choices), the emblems and the stored effects. Everything else is
/// off it: whose turn and what step it is, what has happened this turn,
/// the cards in the other zones, life totals, damage, combat, and whether
/// a permanent is tapped.
///
/// Every reader the pass has that might read such a thing calls this:
/// each condition, each count, each filter that judges more than
/// characteristics, and the parts that read exiled or graveyard cards. A
/// new reader that can't show it reads only the board must call it too.
fn read_off_board() {
    OFF_BOARD.with(|f| f.set(true));
}

/// `compute_battlefield`, and whether the pass read only the board: its
/// result then holds until the board changes, whatever else does
/// (`GameState::off_board_bump`).
pub(crate) fn compute_battlefield_noting(state: &GameState) -> (Derived, bool) {
    OFF_BOARD.with(|f| f.set(false));
    let derived = compute(state, None);
    (derived, !OFF_BOARD.with(std::cell::Cell::get))
}

thread_local! {
    /// Set by a pass for an entering object: whether it would become a
    /// basic land type and so lose its rules text (CR 305.7).
    static ENTERING_LOST: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether `obj` entering under `controller` would lose the abilities of
/// its rules text (CR 305.7, 614.12): Vesuva under Blood Moon or
/// Harbinger of the Seas enters as a land with no abilities, so its
/// "enter as a copy" doesn't apply.
pub fn entering_loses_rules_text(state: &GameState, obj: ObjId, controller: PlayerId) -> bool {
    ENTERING_LOST.with(|f| f.set(false));
    let _ = compute_entering(state, obj, controller);
    ENTERING_LOST.with(std::cell::Cell::get)
}

thread_local! {
    /// The entering object a pass is asked about by
    /// `entering_loses_granted`, and its answer.
    static LOSS_OF: std::cell::Cell<Option<Loss>> = const { std::cell::Cell::new(None) };
}

/// What `LOSS_OF` asks a pass.
#[derive(Clone, Copy)]
struct Loss {
    id: ObjId,
    /// Of the abilities an effect of this timestamp gives it, lost only to
    /// a later effect (CR 613.7).
    granted: Timestamp,
    lost: bool,
}

/// Whether `obj`, entering under `controller`, would lose an ability that
/// a static ability with timestamp `granted` gives it (Rhythm of the Wild's
/// riot) to a later effect: "Creatures lose all abilities." (CR 613.7,
/// 614.12). Of its printed ones, `SupertypeSet::printed_lost` tells.
pub(crate) fn entering_loses_granted(
    state: &GameState,
    obj: ObjId,
    controller: PlayerId,
    granted: Timestamp,
) -> bool {
    let ask = Loss {
        id: obj,
        granted,
        lost: false,
    };
    LOSS_OF.with(|f| f.set(Some(ask)));
    let _ = compute_entering(state, obj, controller);
    LOSS_OF.with(|f| f.replace(None)).is_some_and(|l| l.lost)
}

/// Whether `obj`, entering under `controller`, would have lost the
/// abilities of its rules text, judged as it would exist on the battlefield
/// (CR 614.12).
pub(crate) fn entering_loses_printed(state: &GameState, obj: ObjId, controller: PlayerId) -> bool {
    compute_entering(state, obj, controller)
        .supertypes
        .printed_lost()
}

thread_local! {
    /// The permanent whose static abilities give no protection in the pass
    /// under way (`without_protection_from`).
    static NO_PROTECTION_OF: std::cell::Cell<Option<ObjId>> = const { std::cell::Cell::new(None) };
}

/// The characteristics the permanent `id` would have if the static
/// abilities of `aura` gave no protection: "This effect doesn't remove this
/// Aura" (CR 702.16n) spares the Aura its own effect only, not protection
/// from anything else. An effect that "doesn't remove Auras" (`CardDef::
/// auras_stay`) spares every one, so what gives it gives none here either.
pub(crate) fn without_protection_from(
    state: &GameState,
    aura: ObjId,
    id: ObjId,
) -> Option<Characteristics> {
    let outer = NO_PROTECTION_OF.with(|f| f.replace(Some(aura)));
    let derived = compute(state, None);
    NO_PROTECTION_OF.with(|f| f.set(outer));
    match derived {
        Derived::Printed => state.characteristics(id),
        Derived::Battlefield(map) => map.get(&id).copied(),
    }
}

/// `parts` without what gives protection.
fn drop_protection(state: &GameState, parts: &mut SmallVec<[Modification; 2]>) {
    parts.retain(|p| match p {
        Modification::AddKeywords(k) => {
            *k = k.difference(crate::card::KeywordSet::PROTECTION);
            !k.is_empty()
        }
        Modification::AddAbility(a) => !matches!(state.pool.ability(*a), AbilityDef::Protection(_)),
        _ => true,
    });
}

/// CR 614.12: the characteristics `obj` would have on the battlefield under
/// `controller`, given the continuous effects now in play (its own static
/// abilities included), to decide which of its "enters" replacement effects
/// apply.
pub fn compute_entering(state: &GameState, obj: ObjId, controller: PlayerId) -> Characteristics {
    match compute(state, Some((obj, controller))) {
        Derived::Printed => state.base_characteristics_entering(&state.objects[obj]),
        Derived::Battlefield(map) => map[&obj],
    }
}

thread_local! {
    /// Whether a layer pass is running on this thread: a card off the
    /// battlefield read during one keeps its printed power and toughness
    /// rather than start another (`GameState::cda_off_battlefield`), but
    /// where its power or toughness is what the pass is after
    /// (`off_battlefield_pt_in_pass`).
    static PASSING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Whether `off_battlefield_pt_in_pass` is running on this thread.
    static INNER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether a layer pass is running on this thread.
pub(crate) fn in_pass() -> bool {
    PASSING.with(std::cell::Cell::get)
}

/// CR 604.3: the power and toughness `obj`, a card off the battlefield,
/// has by its characteristic-defining ability: a pass judging it as if it
/// were entering under `controller` (its own static abilities then apply,
/// counted from where the cards really are: Maro in a hand counts that
/// hand, itself included, and Master of Etherium there only the artifacts
/// on the battlefield), up to layer 7a. `None` if no pass is needed.
pub(crate) fn off_battlefield_pt(
    state: &GameState,
    obj: ObjId,
    controller: PlayerId,
) -> Option<(i16, i16)> {
    #[cfg(debug_assertions)]
    let _guard = PassGuard::enter();
    cda_pass(state, obj, controller)
}

fn cda_pass(state: &GameState, obj: ObjId, controller: PlayerId) -> Option<(i16, i16)> {
    match pass(state, Some((obj, controller)), None, Layer::L7aCda).0 {
        Derived::Printed => None,
        Derived::Battlefield(map) => map.get(&obj).map(|c| (c.power, c.toughness)),
    }
}

/// `off_battlefield_pt` asked by a layer pass under way, for the total
/// power or toughness of the cards exiled with a permanent (Sutured Ghoul's
/// ruling: such a card's characteristic-defining ability applies). `None`
/// outside a pass, and inside the pass this starts: that one meets the
/// same permanent, whose count must not ask again.
#[cold]
#[inline(never)]
pub(crate) fn off_battlefield_pt_in_pass(
    state: &GameState,
    obj: ObjId,
    controller: PlayerId,
) -> Option<(i16, i16)> {
    if !in_pass() || INNER.with(|f| f.replace(true)) {
        return None;
    }
    let pt = cda_pass(state, obj, controller);
    INNER.with(|f| f.set(false));
    pt
}

#[cfg(debug_assertions)]
thread_local! {
    /// Whether a layer pass is running on this thread (debug builds).
    static IN_PASS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Debug builds: fails at once, by name, when something inside the layer
/// pass asks for finished characteristics (`GameState::characteristics`)
/// while the cache is invalid. That call starts another pass, which asks
/// again: unbounded recursion and a stack overflow in a release build.
/// Code run by the pass must read the pass's own working characteristics
/// (`Work::chars`).
#[cfg(debug_assertions)]
struct PassGuard;

#[cfg(debug_assertions)]
impl PassGuard {
    fn enter() -> PassGuard {
        IN_PASS.with(|f| {
            assert!(
                !f.replace(true),
                "layers::compute re-entered: code inside the layer pass asked for finished \
                 characteristics; read the pass's working characteristics instead"
            );
        });
        PassGuard
    }
}

#[cfg(debug_assertions)]
impl Drop for PassGuard {
    fn drop(&mut self) {
        IN_PASS.with(|f| f.set(false));
    }
}

#[allow(clippy::too_many_lines)] // the layer loop
fn compute(state: &GameState, entering: Option<(ObjId, PlayerId)>) -> Derived {
    #[cfg(debug_assertions)]
    let _guard = PassGuard::enter();
    match pass(state, entering, None, Layer::L7dSwitchPt) {
        (Derived::Battlefield(first), true) => {
            pass(state, entering, Some(first), Layer::L7dSwitchPt).0
        }
        (d, _) => d,
    }
}

/// A battlefield object's base power (Kutzil, Malamet Exemplar's rulings,
/// CR 613.4a-b): its power after the characteristic-defining and setting
/// effects of layers 7a and 7b, before modifications and counters. A
/// layer pass of its own each call, so only the rare filter and count
/// that read it (`StatusQuals::power_over_base`,
/// `CountExpr::PowerOverBase`) ask.
pub fn base_power(state: &GameState, id: ObjId) -> Option<i16> {
    let obj = state.objects.get(id)?;
    if obj.zone != Zone::Battlefield {
        return Some(state.base_characteristics(obj).power);
    }
    #[cfg(debug_assertions)]
    let _guard = PassGuard::enter();
    match pass(state, None, None, Layer::L7bSetPt).0 {
        Derived::Printed => Some(state.base_characteristics(obj).power),
        Derived::Battlefield(map) => map.get(&id).map(|c| c.power),
    }
}

/// One pass over the layers; the flag says a condition wanted the final
/// power and toughness, which only a second pass given `settled` has.
#[allow(clippy::too_many_lines)]
fn pass(
    state: &GameState,
    entering: Option<(ObjId, PlayerId)>,
    settled: Option<crate::state::CharMap>,
    through: Layer,
) -> (Derived, bool) {
    // Restored as the pass ends, also for a pass inside an outer one
    // that a reader started (`base_power` from a count).
    struct Passing(bool);
    impl Drop for Passing {
        fn drop(&mut self) {
            PASSING.with(|f| f.set(self.0));
        }
    }
    let _passing = Passing(PASSING.with(|f| f.replace(true)));
    // Fast path: nothing can modify anything.
    let plain = |id: &ObjId| {
        let o = &state.objects[*id];
        o.counters.is_empty()
            && o.except.is_none()
            && o.sized.is_printed()
            && o.marks & crate::state::OBJ_MERGED == 0
            && !o.riot_haste()
            && !o.suspected()
            && !matches!(
                o.alt,
                crate::state::AltCast::Suspend
                    | crate::state::AltCast::Dash
                    | crate::state::AltCast::Blitz
            )
            && !state.pool.get(o.def).has_static()
    };
    let simple = state.effects.is_empty()
        && state.emblems.is_empty()
        && state.graveyard_static_cards == 0
        && state.desig.tempted == [0; 4]
        && state.encoded.is_empty()
        && state.battlefield.iter().all(plain)
        && entering.is_none_or(|(e, _)| plain(&e));
    if simple {
        return (Derived::Printed, false);
    }
    // Emblems (CR 114) are sources of static abilities but, being in the
    // command zone, never affected (`matching` skips them).
    let mut ids: Vec<ObjId> = state.battlefield.clone();
    ids.extend(state.emblems.iter().copied());
    // Cards whose static abilities work from a graveyard (CR 113.6b; "As
    // long as this card is in your graveyard ...", Wonder) are sources
    // likewise, never affected (`matching` takes battlefield objects).
    if state.graveyard_static_cards > 0 {
        for p in state.players_in_game() {
            ids.extend(
                state
                    .player(p)
                    .graveyard
                    .iter()
                    .copied()
                    .filter(|id| state.pool.get(state.objects[*id].def).graveyard_statics),
            );
        }
    }
    if let Some((e, _)) = entering {
        // CR 614.12: only effects that already exist; a permanent put
        // onto the battlefield by the same instruction, before this one,
        // isn't there yet.
        if state.entering_together() {
            ids.retain(|id| !state.entered_together(*id));
        }
        ids.push(e);
    }
    let mut chars: Vec<Characteristics> = ids
        .iter()
        .map(|id| {
            // The entering object as the permanent it would be (CR
            // 614.12), not as the card or spell it still is.
            if entering.is_some_and(|(e, _)| e == *id) {
                state.base_characteristics_entering(&state.objects[*id])
            } else {
                state.base_characteristics(&state.objects[*id])
            }
        })
        .collect();
    let index = WorkIndex::new(&ids);
    let lost_printed = vec![false; ids.len()];
    // In `ids` order, as the working characteristics are.
    let settled: Option<Vec<Characteristics>> =
        settled.and_then(|mut m| ids.iter().map(|id| m.remove(id)).collect());
    let mut work = Work {
        state,
        ids,
        index,
        chars: std::mem::take(&mut chars),
        lost_printed,
        entering,
        elsewhere: entering.is_some() && through == Layer::L7aCda,
        settled,
        use_settled: std::cell::Cell::new(false),
        needs_settled: std::cell::Cell::new(false),
        abilities_changed: false,
        unmet: std::cell::Cell::new(false),
    };

    let mut live = stored_effects(state);
    // A source in a graveyard, or the spell or ability on the stack whose
    // resolution made an effect, is off the board.
    if state.graveyard_static_cards > 0
        || live.iter().any(|l| {
            l.source.is_some_and(|s| {
                state
                    .objects
                    .get(s)
                    .is_some_and(|o| o.zone != Zone::Battlefield && !state.emblems.contains(&s))
            })
        })
    {
        read_off_board();
    }

    // Each object's static abilities' layers, for `gather_statics`: only
    // layer 6 changes abilities, so these hold through layer 5 and, worked
    // out again, from layer 7a on.
    let mut masks = static_masks(&work);
    for layer in Layer::ALL {
        // CR 305.7: a land that became a basic land type loses the abilities
        // of its rules text; this takes effect in the ability layer.
        if layer == Layer::L6Ability {
            for (i, lost) in work.lost_printed.iter().enumerate() {
                if *lost {
                    work.abilities_changed = true;
                    let printed = work
                        .state
                        .base_characteristics(&work.state.objects[work.ids[i]]);
                    let c = &mut work.chars[i];
                    c.supertypes = c.supertypes.lose_printed();
                    c.keywords = c.keywords.difference(printed.keywords);
                    c.abilities.retain(|a| !printed.abilities.contains(a));
                }
            }
        }
        // CR 701.54c: "Your Ring-bearer is legendary", from The Ring
        // emblem, which entered the game before any permanent it affects.
        if layer == Layer::L4Type && state.desig.tempted != [0; 4] {
            for p in state.players_in_game() {
                if let Some(b) = state.ring_bearer(p)
                    && let Some(&wi) = work.index.get(&b)
                {
                    work.chars[wi].supertypes = work.chars[wi]
                        .supertypes
                        .with(crate::card::Supertype::Legendary);
                }
            }
        }
        if layer == Layer::L7aCda && work.abilities_changed {
            masks = static_masks(&work);
        }
        gather_statics(
            &work,
            &mut live,
            layer,
            (layer != Layer::L6Ability).then_some(&masks),
        );
        if layer == Layer::L6Ability {
            own_keywords(&work, &mut live);
        }
        apply_layer(&mut work, &mut live, layer, &masks);
        apply_counters(&mut work, layer);
        if layer == through {
            break;
        }
    }
    if through == Layer::L7dSwitchPt {
        restore_rules(&mut work, &live);
    }
    // The masks are of the abilities the layers leave, but for a pass that
    // ends before they were worked out again.
    if state.pool.mana_for_life
        && (through < Layer::L7aCda || masks.iter().any(|m| m & Layer::FOR_LIFE != 0))
    {
        mana_for_life(&mut work);
    }

    if let Some(ask) = LOSS_OF.with(std::cell::Cell::get) {
        let lost = live.iter().any(|l| {
            l.started
                && l.timestamp > ask.granted
                && l.affected.as_ref().is_some_and(|a| a.contains(&ask.id))
                && l.parts.iter().any(|p| {
                    matches!(
                        p,
                        Modification::RemoveAllAbilities | Modification::RemoveAllButManaAbilities
                    )
                })
        });
        LOSS_OF.with(|f| f.set(Some(Loss { lost, ..ask })));
    }

    let again = work.needs_settled.get() && work.settled.is_none();
    if let Some((e, _)) = entering
        && let Some(i) = work.ids.iter().position(|id| *id == e)
    {
        let lost = work.lost_printed[i];
        ENTERING_LOST.with(|f| f.set(lost));
    }
    (
        Derived::Battlefield(crate::state::CharMap::new(work.ids, work.chars)),
        again,
    )
}

/// "Mana abilities of this land cost an additional 1 life to activate."
/// (Thran Portal): whatever mana abilities it has once the layers are done,
/// those of its basic land types (CR 305.6) included.
#[cold]
fn mana_for_life(work: &mut Work<'_>) {
    let pool = &work.state.pool;
    for c in &mut work.chars {
        let like = c.abilities.iter().find_map(|a| match pool.ability(*a) {
            AbilityDef::ManaForLife(like) => Some(*like),
            _ => None,
        });
        let Some(like) = like else { continue };
        let mut abilities = crate::card::AbilitySet::default();
        for a in &c.abilities {
            abilities.push(pool.mana_for_life(*a, like[0]));
        }
        for color in c.land_mana() {
            abilities.push(like[color as usize]);
        }
        c.abilities = abilities;
        c.supertypes = c.supertypes.lose_land_mana();
    }
}

/// CR 613.11: "can't be blocked", "can't attack" and the like, said of an
/// object by an effect, are rules about it and not abilities it has: they
/// hold though it has lost all abilities (Distortion Strike's ruling), so
/// what layer 6 took away with the abilities is given back once the layers
/// are done. One an object has as an ability of its own (printed, or
/// granted in quotation marks: a static ability of the object itself)
/// stays lost with it.
fn restore_rules(work: &mut Work<'_>, live: &[Live]) {
    let mut lost: SmallVec<[ObjId; 4]> = SmallVec::new();
    for l in live {
        if l.started
            && l.parts.iter().any(|p| {
                matches!(
                    p,
                    Modification::RemoveAllAbilities | Modification::RemoveAllButManaAbilities
                )
            })
        {
            lost.extend(l.affected.iter().flatten().copied());
        }
    }
    if lost.is_empty() {
        return;
    }
    // The requirements are counted anew: one from an effect that applied
    // after the loss is given again below.
    let mut kept: SmallVec<[(usize, KeywordSet); 4]> = SmallVec::new();
    for wi in lost.iter().filter_map(|id| work.index.get(id).copied()) {
        let c = &mut work.chars[wi];
        let had = c.keywords.intersection(KeywordSet::REQUIREMENTS);
        if !had.is_empty() {
            c.keywords = c.keywords.without_requirements();
            kept.push((wi, had));
        }
    }
    for l in live.iter().filter(|l| l.started && !l.dead) {
        // Its ability must still be there.
        if let Origin::Static { source, ability } = l.origin
            && !work.index.get(&source).is_some_and(|wi| {
                !work.lost_printed[*wi] && work.chars[*wi].abilities.contains(&ability)
            })
        {
            continue;
        }
        for part in &l.parts {
            let Some(rule) = rule_in(work.state, l.origin, part) else {
                continue;
            };
            for id in l.affected.iter().flatten().filter(|id| lost.contains(id)) {
                if let Some(&wi) = work.index.get(id) {
                    apply_rule(&mut work.chars[wi], &rule, work.state, *id);
                }
            }
        }
    }
    for (wi, had) in kept {
        let c = &mut work.chars[wi];
        c.keywords = c.keywords.union(had);
    }
}

/// The part of `part`, of an effect from `origin`, that is a rule about
/// the objects it applies to and no ability of theirs (`restore_rules`).
fn rule_in(state: &GameState, origin: Origin, part: &Modification) -> Option<Modification> {
    if matches!(origin, Origin::Own(_)) {
        return None;
    }
    match part {
        Modification::AddKeywords(ks) => {
            let ks = ks.intersection(KeywordSet::STATEMENTS);
            (!ks.is_empty()).then_some(Modification::AddKeywords(ks))
        }
        Modification::AddAbility(a) => match state.pool.ability(*a) {
            // "Enchanted creature can't be the target of spells" (Spectral
            // Shield) states a quality of it (CR 113.12).
            AbilityDef::BlockRule(_) | AbilityDef::Untargetable(_) => true,
            // "Enchanted creature ... can only attack alone" (Errantry); a
            // resolved effect gives one only as an ability (Veiled
            // Serpent).
            AbilityDef::AttackUnless { .. } => !matches!(origin, Origin::Stored(_)),
            _ => false,
        }
        .then(|| part.clone()),
        _ => None,
    }
}

/// Applies a rule about the object: one with no abilities still has none
/// (`Characteristics::has_no_abilities`).
fn apply_rule(c: &mut Characteristics, rule: &Modification, state: &GameState, id: ObjId) {
    let none = c.has_no_abilities();
    apply_to(c, rule, state, id);
    if none {
        c.supertypes = c.supertypes.set_rules_only(true);
    }
}

/// Applies the live effects that have a part in `layer`, in dependency and
/// timestamp order. The order of those left is worked out again when one
/// that applied may have changed it (CR 613.8c): it reached what another
/// tests, granted a static ability with a part in this layer ("has 'This
/// creature has hexproof as long as it's untapped'", Giant's Amulet), or
/// made the condition of one true ("As long as you control five or more
/// enchantments, ...", Starfield of Nyx).
fn apply_layer(work: &mut Work<'_>, live: &mut Vec<Live>, layer: Layer, masks: &Masks) {
    // Effects with a part in this layer.
    let mut here: Vec<usize> = live
        .iter()
        .enumerate()
        .filter(|(_, l)| !l.dead && l.parts.iter().any(|p| p.layer() == layer))
        .map(|(i, _)| i)
        .collect();
    if here.is_empty() {
        return;
    }
    here.sort_by_key(|i| live[*i].timestamp);
    // What each applies to, found again below if that changes before it
    // starts (CR 613.6).
    for &i in &here {
        if live[i].affected.is_none() {
            let set = work.affected_by(&live[i]);
            live[i].affected = Some(set);
        }
    }
    let first_new = live.len();
    let mut deps = dependencies(work, live, &here, layer);
    let mut done = vec![false; here.len()];
    while let Some(k) = next_effect(&mut deps, &done) {
        done[k] = true;
        let i = here[k];
        if !live[i].started {
            if !still_exists(work, &live[i], layer) {
                live[i].dead = true;
                continue;
            }
            live[i].started = true;
        }
        let granted = apply_parts(work, &live[i], layer);
        if live[i].affected.as_ref().is_none_or(SmallVec::is_empty) {
            continue;
        }
        let from = live.len();
        if granted {
            gather_statics(work, live, layer, None);
        } else if work.unmet.get() {
            gather_statics(
                work,
                live,
                layer,
                (layer != Layer::L6Ability).then_some(masks),
            );
        }
        let waiting = |k: &usize| !done[*k];
        if from == live.len()
            && !(0..here.len())
                .filter(waiting)
                .any(|k| tests_what(work, &live[here[k]], &live[i], layer))
        {
            continue;
        }
        let mut left: Vec<usize> = (0..here.len()).filter(waiting).map(|k| here[k]).collect();
        left.extend(from..live.len());
        left.sort_by_key(|x| live[*x].timestamp);
        for &rest in &left {
            if !live[rest].started && live[rest].filter.is_some() {
                let set = work.affected_by(&live[rest]);
                live[rest].affected = Some(set);
            }
        }
        deps = dependencies(work, live, &left, layer);
        done = vec![false; left.len()];
        here = left;
    }
    repeat_granted(work, &mut live[first_new..]);
    // CR 205.3d: a permanent has no subtype its card types can't have. An
    // effect that gives it one goes on, and does so again while another
    // makes it that type (a crewed Vehicle made an Angel, Archangel
    // Elspeth's ruling): judged once every type change has applied.
    if layer == Layer::L4Type {
        for l in live.iter().filter(|l| l.started && !l.dead) {
            if !l.parts.iter().any(|p| p.layer() == Layer::L4Type) {
                continue;
            }
            for target in l.affected.iter().flatten() {
                if let Some(&wi) = work.index.get(target) {
                    work.chars[wi].retain_typed_subtypes();
                }
            }
        }
    }
}

/// Whether an effect about to start applying still exists: a static
/// ability's does only while the ability does, once the effects it depends
/// on have applied, and while its condition holds ("As long as enchanted
/// artifact isn't a creature", and by now it is).
fn still_exists(work: &Work<'_>, l: &Live, layer: Layer) -> bool {
    let Origin::Static { source, ability } = l.origin else {
        return true;
    };
    if layer == Layer::L4Type
        && let Some((source, cond)) = type_condition(work, l)
        && !static_condition_holds(work, cond, source)
    {
        return false;
    }
    work.index
        .get(&source)
        .is_some_and(|wi| !work.lost_printed[*wi] && work.chars[*wi].abilities.contains(&ability))
}

/// Whether what `l` applies to, or the condition of its ability, may be
/// different now that `applied` has been applied in `layer`.
fn tests_what(work: &Work<'_>, l: &Live, applied: &Live, layer: Layer) -> bool {
    if l.started {
        return false;
    }
    if layer == Layer::L4Type && type_condition(work, l).is_some() {
        return true;
    }
    l.filter
        .as_ref()
        .is_some_and(|f| filter_tests_layer(work, f, applied, layer))
}

/// Whether a filter tests something the parts of `applied` in `layer` can
/// change.
fn filter_tests_layer(work: &Work<'_>, f: &ObjFilter, applied: &Live, layer: Layer) -> bool {
    match layer {
        Layer::L4Type => filter_tests_types(f),
        Layer::L5Color => filter_tests_colors(f),
        Layer::L6Ability => applied
            .parts
            .iter()
            .any(|p| p.layer() == layer && filter_tests_ability(f, p, work.state)),
        _ => false,
    }
}

/// CR 113.2c: an ability granted in layer 6 whose effect was found after
/// one grant, and that another grant has given again since, gives its bonus
/// for each instance (`repeat_bonuses`).
fn repeat_granted(work: &Work<'_>, live: &mut [Live]) {
    for l in live {
        let Origin::Static { source, ability } = l.origin else {
            continue;
        };
        let (AbilityDef::Static(sa), Some(c)) =
            (work.state.pool.ability(ability), work.get(source))
        else {
            continue;
        };
        let has = |parts: &[Modification]| parts.iter().filter(|p| adds_pt(p)).count();
        let each = has(&sa.parts);
        let instances = c.abilities.iter().filter(|a| **a == ability).count();
        while each > 0 && has(&l.parts) < each * instances {
            l.parts
                .extend(sa.parts.iter().filter(|p| adds_pt(p)).cloned());
        }
    }
}

/// Applies the parts `l` has in `layer`. Returns whether it granted a
/// static ability with a part in layer 6.
#[allow(clippy::too_many_lines)] // one arm per kind of part
fn apply_parts(work: &mut Work<'_>, l: &Live, layer: Layer) -> bool {
    let mut granted_static = false;
    let targets = l.affected.clone().unwrap_or_default();
    for part in l.parts.iter().filter(|p| p.layer() == layer) {
        // "has all activated abilities of ...": the abilities those
        // objects have now, each granted (CR 613.1f).
        // "protection from each color among permanents you
        // control": their colors as layer 5 left them.
        if matches!(part, Modification::ProtectionFromColorsYouControl) {
            let you = l
                .controller
                .or_else(|| l.source.map(|s| work.controller_of(s)));
            let mut colors = crate::mana::ColorSet::default();
            for id in &work.state.battlefield {
                if Some(work.controller_of(*id)) == you
                    && let Some(c) = work.get(*id)
                {
                    colors = colors.union(c.colors);
                }
            }
            let ks = crate::card::KeywordSet::of(
                colors.iter().map(crate::card::Keyword::protection_from),
            );
            for t in &targets {
                if let Some(&wi) = work.index.get(t) {
                    apply(work, wi, &Modification::AddKeywords(ks));
                }
            }
            continue;
        }
        if let Modification::AddActivatedOf(from) | Modification::AddActivatedKindOf(_, from) = part
        {
            // "You may activate each of those abilities only once
            // each turn." (Locus of Enlightenment): every instance
            // counts, two of the same card's too (its ruling).
            let each = l.source.is_some_and(|s| {
                let o = work.state.objects.get(s);
                o.is_some_and(|o| work.state.pool.get(o.def).granted_once)
            });
            let mut granted = activated_of(work, l.source, l.controller, from, each);
            if let Modification::AddActivatedKindOf(kind, _) = part {
                let pool = &work.state.pool;
                granted.retain(|a| kind.takes(pool.ability(*a)));
            }
            for t in &targets {
                if let Some(&wi) = work.index.get(t) {
                    for a in &granted {
                        let had = work.chars[wi].abilities.contains(a);
                        let n = work.chars[wi].abilities.len();
                        apply(work, wi, &Modification::AddAbility(*a));
                        if each && had && work.chars[wi].abilities.len() == n {
                            work.chars[wi].abilities.push(*a);
                        }
                    }
                }
            }
            continue;
        }
        // "Each legendary creature you control gets +1/+1 for each
        // other legendary creature you control" (Heroes' Podium):
        // over a group, "other" is other than the creature it
        // applies to, so the count is that creature's (and a
        // "same" filter is relative to it too).
        if let Modification::ModifyPtPer {
            power,
            toughness,
            count: count @ crate::card::CountExpr::Permanents(f),
        } = part
            && ((f.relation == crate::card::Relation::Other && f.attached_to.is_none())
                        // "Each creature you control gets +2/+0 for each
                        // Equipment attached to it" (Bruenor
                        // Battlehammer): attached to the creature it
                        // applies to.
                        || f.attached_to == Some(crate::card::AttachedTo::SourceHost))
            && l.filter.as_ref().is_some_and(|a| {
                a.relation != crate::card::Relation::This && !a.enchanted && !a.paired
            })
        {
            // "attached to it": to the creature, counted as the
            // source of its own count.
            let own;
            let count = if f.attached_to == Some(crate::card::AttachedTo::SourceHost) {
                let mut g = f.clone();
                g.attached_to = Some(crate::card::AttachedTo::Source);
                own = crate::card::CountExpr::Permanents(g);
                &own
            } else {
                count
            };
            for t in &targets {
                if let Some(&wi) = work.index.get(t) {
                    let n = per_count(work, Some(*t), l.controller, count);
                    apply(
                        work,
                        wi,
                        &Modification::ModifyPt {
                            power: power.saturating_mul(n),
                            toughness: toughness.saturating_mul(n),
                        },
                    );
                }
            }
            continue;
        }
        // Duplicant's: from the card its source exiled last.
        if matches!(part, Modification::LastExiledPt) {
            if let Some(part) = l.source.and_then(|s| last_exiled_pt(work, s)) {
                for t in &targets {
                    if let Some(&wi) = work.index.get(t) {
                        apply(work, wi, &part);
                    }
                }
            }
            continue;
        }
        // "Equipped creature has base power and toughness X/X,
        // where X is your life total" (CR 613.4b): set in layer 7b
        // from the count of the static ability's source and
        // controller, not of each creature it applies to.
        if let Modification::CdaPt {
            count,
            sets,
            plus_toughness,
            granted: true,
        } = part
            && l.source.is_some()
            && !targets.iter().all(|t| Some(*t) == l.source)
        {
            let n = per_count(work, l.source, l.controller, count);
            let set = |on: bool, v: i32| {
                if on {
                    PtValue::Fixed(v)
                } else {
                    PtValue::Unchanged
                }
            };
            let part = Modification::SetPt {
                power: set(sets.power(), n),
                toughness: set(sets.toughness(), n.saturating_add(*plus_toughness)),
            };
            for t in &targets {
                if let Some(&wi) = work.index.get(t) {
                    apply(work, wi, &part);
                }
            }
            continue;
        }
        // "Each non-Human creature you control gets +1/+1 for each
        // of its creature types": each creature's own count.
        if let Modification::ModifyPtPer {
            power,
            toughness,
            count:
                count @ (crate::card::CountExpr::ItsCreatureTypes(_)
                | crate::card::CountExpr::ItsColors
                | crate::card::CountExpr::ItsManaValue
                | crate::card::CountExpr::ItsCounters(_)
                | crate::card::CountExpr::ItsBushido
                | crate::card::CountExpr::ItsAttacks
                | crate::card::CountExpr::ItsSymbols(_)
                | crate::card::CountExpr::SharesTypeWithIt(_)
                | crate::card::CountExpr::NamedLikeIt(_)),
        } = part
        {
            for t in &targets {
                if let Some(&wi) = work.index.get(t) {
                    let n = per_count(work, Some(*t), l.controller, count);
                    apply(
                        work,
                        wi,
                        &Modification::ModifyPt {
                            power: power.saturating_mul(n),
                            toughness: toughness.saturating_mul(n),
                        },
                    );
                }
            }
            continue;
        }
        // "for each ...": the count is the source's, once.
        let part = match part {
            Modification::ModifyPtPer {
                power,
                toughness,
                count,
            } => {
                let n = per_count(work, l.source, l.controller, count);
                Modification::ModifyPt {
                    power: power.saturating_mul(n),
                    toughness: toughness.saturating_mul(n),
                }
            }
            other => other.clone(),
        };
        if let Modification::AddAbility(a) = part
            && let AbilityDef::Static(sa) = work.state.pool.ability(a)
            && sa.parts.iter().any(|p| p.layer() == Layer::L6Ability)
        {
            granted_static = true;
        }
        if layer == Layer::L6Ability && rule_in(work.state, l.origin, &part).as_ref() == Some(&part)
        {
            for t in &targets {
                if let Some(&wi) = work.index.get(t) {
                    apply_rule(&mut work.chars[wi], &part, work.state, *t);
                }
            }
            continue;
        }
        for t in &targets {
            if let Some(&wi) = work.index.get(t) {
                apply(work, wi, &part);
            }
        }
    }
    granted_static
}

/// A changeling about to lose its abilities (layer 6) stays every creature
/// type: changeling applied in layer 4 (CR 613.1d, 613.1f, 702.73a; its
/// cards' rulings). The other layers read the types from the keyword.
fn keep_changeling_types(c: &mut Characteristics) {
    if c.every_creature_type() {
        c.subtypes.retain(|s| !s.is_creature_type());
        c.subtypes.push(Subtype::ALL_CREATURE_TYPES);
    }
}

/// The number of creature types an object has (CR 205.3m): every one with
/// changeling or "all creature types" (CR 702.73a).
pub(crate) fn creature_type_count(c: &Characteristics) -> u32 {
    if c.every_creature_type() {
        return u32::MAX;
    }
    let n = c.subtypes.iter().filter(|s| s.is_creature_type()).count();
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// Whether a filter looks at power or toughness.
fn filter_reads_pt(f: &ObjFilter) -> bool {
    f.power.is_some()
        || f.toughness.is_some()
        || f.status.toughness_over_power
        || f.status.pt_equal.is_some()
        || f.or.as_deref().is_some_and(filter_reads_pt)
}

/// Whether a filter looks at what is final only after layer 6: power,
/// toughness or keywords.
fn filter_reads_late(f: &ObjFilter) -> bool {
    filter_reads_pt(f)
        || !f.keywords.is_empty()
        || !f.not_keywords.is_empty()
        || f.or.as_deref().is_some_and(filter_reads_late)
}

/// Whether a condition looks at power or toughness, or at the source's
/// keywords: final only after a later layer than its own.
fn condition_reads_pt(cond: &StaticCondition) -> bool {
    match cond {
        // "This creature has indestructible as long as it has defender."
        // (Manor Gargoyle): its keywords are final only after layer 6.
        StaticCondition::SourceIs(f) if !f.keywords.is_empty() || !f.not_keywords.is_empty() => {
            true
        }
        StaticCondition::SourceIs(f)
        | StaticCondition::AttachedIs(f)
        | StaticCondition::AttachedInCombatWith(f)
        | StaticCondition::YouControlNone(f)
        | StaticCondition::PlayerControlsNone(f)
        | StaticCondition::YouControl { filter: f, .. }
        | StaticCondition::OpponentControls { filter: f, .. }
        | StaticCondition::OnBattlefield { filter: f, .. }
        | StaticCondition::YouControlAtMost { filter: f, .. } => filter_reads_pt(f),
        StaticCondition::YouControlEach(fs) => fs.iter().any(filter_reads_pt),
        StaticCondition::TotalPower(_)
        | StaticCondition::DifferentPowers(_)
        | StaticCondition::TotalToughness(_) => true,
        StaticCondition::And(a, b) | StaticCondition::Or(a, b) => {
            condition_reads_pt(a) || condition_reads_pt(b)
        }
        StaticCondition::Not(a) => condition_reads_pt(a),
        _ => false,
    }
}

/// Stored effects (from resolved spells and abilities) as live effects.
fn stored_effects(state: &GameState) -> Vec<Live> {
    state
        .effects
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let (affected, filter, controller) = match &e.affected {
                Affected::Objects(set) => (Some(set.iter().copied().collect()), None, None),
                Affected::Filter { filter, controller } => {
                    (None, Some(filter.clone()), Some(*controller))
                }
            };
            Live {
                origin: Origin::Stored(i),
                source: e.source,
                controller: Some(controller.unwrap_or(e.controller)),
                // Only an effect that changes the rules is over a filter (CR
                // 611.2c); it gives no ability, so what loses its abilities
                // later is under it still (Venser, the Sojourner's ruling).
                timestamp: if filter.is_some() {
                    Timestamp::MAX
                } else {
                    e.timestamp
                },
                affected,
                filter,
                parts: e.parts.clone(),
                started: false,
                dead: false,
            }
        })
        .collect()
}

/// For a condition counting permanents: "an Equipment named Bride's Gown
/// is attached to a creature you control" (Groom's Finery: what it is
/// attached to, with the working characteristics) and "you control five
/// or more modified creatures" (Jugan Defends the Temple, CR 700.9).
fn condition_attach_ok(
    work: &Work<'_>,
    chars: &[Characteristics],
    filter: &ObjFilter,
    id: ObjId,
    you: PlayerId,
) -> bool {
    if let Some(on) = filter.status.on {
        let Some(h) = work.state.objects[id].attached_to else {
            return false;
        };
        let Some(hc) = work.index.get(&h).map(|wi| &chars[*wi]) else {
            return false;
        };
        let ok = work.on_battlefield(h)
            && match on {
                crate::card::OnHost::Creature => hc.is_creature(),
                crate::card::OnHost::Land => hc.is_land(),
                crate::card::OnHost::CreatureOrLand => hc.is_creature() || hc.is_land(),
                crate::card::OnHost::Permanent => true,
                crate::card::OnHost::Nothing => false,
                crate::card::OnHost::CreatureYouControl => {
                    hc.is_creature() && work.controller_of(h) == you
                }
                crate::card::OnHost::PermanentYouControl => work.controller_of(h) == you,
            };
        if !ok {
            return false;
        }
    }
    !filter.status.modified
        || work.attached_ok(
            &ObjFilter {
                status: crate::card::StatusQuals {
                    modified: true,
                    ..crate::card::StatusQuals::default()
                },
                ..ObjFilter::default()
            },
            id,
            Some(you),
        )
}

/// Whether a conditional static ability's condition holds (CR 611.3a),
/// judged from its source's controller with the characteristics worked
/// out so far.
#[allow(clippy::too_many_lines)] // one arm per condition
fn static_condition_holds(work: &Work<'_>, cond: &StaticCondition, source: ObjId) -> bool {
    read_off_board();
    let state = work.state;
    let you = work.controller_of(source);
    let chars: &[Characteristics] = match &work.settled {
        Some(s) if work.use_settled.get() => s,
        _ => &work.chars,
    };
    match cond {
        // A token waiting on the state-based check is not a card (CR
        // 111.8, 704.5d).
        StaticCondition::CardsInGraveyard(n) => state.cards_in_graveyard(you) >= *n as usize,
        StaticCondition::CardsInExile(n) => state.cards_in_exile() >= *n as usize,
        StaticCondition::UnlockedDoors(n) => state.unlocked_doors(you) >= *n,
        StaticCondition::UnlockedDoorNames(n) => state.unlocked_door_names(you) >= *n as usize,
        StaticCondition::OwnNamedEverywhere => state.owns_named_everywhere(you, source),
        StaticCondition::ExiledWith(n) => state.count_exiled_with(source, None, you) >= *n as usize,
        StaticCondition::EverExiledWith(n) => state.count_ever_exiled_with(source) >= *n as usize,
        StaticCondition::TypesExiledWith(n) => state.types_exiled_with(source) >= *n,
        StaticCondition::ManaValuesExiledWith(n) => state.mana_values_exiled_with(source) >= *n,
        StaticCondition::ExiledWithShareType => state.exiled_with_share_type(source),
        // Attackers still on the battlefield are judged with the
        // characteristics worked out so far, the rest as they last existed.
        StaticCondition::Happened { count, cmp, n }
            if count.who == crate::card::TurnWho::You
                && count.kind == crate::card::TurnEvent::Attacked =>
        {
            match &count.filter {
                Some(f) => cmp.holds(attackers(work, chars, f, you), *n),
                None => state.condition_history(cond, you, source),
            }
        }
        StaticCondition::CardTypesInGraveyard(n) => {
            let mut types = crate::card::TypeSet::default();
            for g in &state.player(you).graveyard {
                types = types.union(state.card_types(&state.objects[*g]));
            }
            types.len() >= *n
        }
        StaticCondition::YouControl { filter, at_least } => {
            let n = work
                .ids
                .iter()
                .filter(|id| {
                    work.on_battlefield(**id)
                        && filter.matches(
                            **id,
                            work.controller_of(**id),
                            &chars[work.index[*id]],
                            Some(source),
                            Some(you),
                        )
                        // "a creature with three or more level counters
                        // on it".
                        && filter
                            .status
                            .counter
                            .is_none_or(|q| state.objects[**id].counters_match(q))
                        // "As long as you control a transformed permanent".
                        && (!filter.status.transformed
                            || state.is_transformed(**id, &state.objects[**id]))
                        // "As long as you control a token" (Druid of the
                        // Spade).
                        && is_token_ok(state, filter, **id)
                        && condition_attach_ok(work, chars, filter, **id, you)
                })
                .count();
            n >= *at_least as usize
        }
        StaticCondition::YourTurn => state.active_player == you,
        StaticCondition::TopCard(_) | StaticCondition::UnspentMana(_) => {
            state.condition_now(cond, you, source)
        }
        StaticCondition::CountAtLeast(c, n) => {
            per_count(work, Some(source), None, c) >= i32::try_from(*n).unwrap_or(i32::MAX)
        }
        StaticCondition::SourceAttackedBattle => state.battle_attackers_this_turn.contains(&source),
        StaticCondition::LifeAtLeastNoted => state.condition_now(cond, you, source),
        StaticCondition::NotYourTurn => state.active_player != you,
        StaticCondition::YourMainPhase => state.active_player == you && state.step.is_main(),
        StaticCondition::YourCombatPhase => {
            state.active_player == you && state.step.phase() == crate::turn::Phase::Combat
        }
        StaticCondition::FirstCombatPhase => {
            state.step.phase() == crate::turn::Phase::Combat && state.combats_this_turn <= 1
        }
        StaticCondition::FirstEndStep => {
            state.step == crate::turn::Step::End && state.end_steps_this_turn <= 1
        }
        StaticCondition::FirstUpkeep => {
            state.step == crate::turn::Step::Upkeep && state.upkeeps_this_turn <= 1
        }
        StaticCondition::SourceAttacking => state
            .combat
            .as_ref()
            .is_some_and(|c| c.attackers.iter().any(|a| a.id == source)),
        StaticCondition::SourceNotInCombat => !state
            .combat
            .as_ref()
            .is_some_and(|c| c.is_in_combat(source)),
        StaticCondition::SourceMonstrous => state
            .objects
            .get(source)
            .is_some_and(super::state::GameObject::monstrous),
        StaticCondition::SourceRenowned => state
            .objects
            .get(source)
            .is_some_and(super::state::GameObject::renowned),
        StaticCondition::SourceSuspected(want) => {
            state
                .objects
                .get(source)
                .is_some_and(super::state::GameObject::suspected)
                == *want
        }
        StaticCondition::SourceEnchanted | StaticCondition::SourceEquipped => {
            let want = if *cond == StaticCondition::SourceEnchanted {
                crate::card::Subtype::AURA
            } else {
                crate::card::Subtype::EQUIPMENT
            };
            work.ids.iter().any(|id| {
                work.on_battlefield(*id)
                    && state.objects[*id].attached_to == Some(source)
                    && chars[work.index[id]].has_subtype(want)
            })
        }
        StaticCondition::OpponentLifeAtMost(n) => state
            .players_in_game()
            .any(|p| p != you && state.player(p).life <= *n),
        StaticCondition::YourLife { n, at_least } => {
            let l = state.player(you).life;
            if *at_least { l >= *n } else { l <= *n }
        }
        StaticCondition::YourLifeExactly(n) => state.player(you).life == *n,
        // CR 103.4: the starting life total.
        StaticCondition::LifeVsStarting { at_least, below } => {
            let d = state.player(you).life - state.starting_life;
            if *below { d < 0 } else { d >= *at_least }
        }
        StaticCondition::LifeAtMostHalfStarting => {
            2 * state.player(you).life <= state.starting_life
        }
        StaticCondition::AnyPlayerLifeAtMost(n) => {
            state.players_in_game().any(|p| state.player(p).life <= *n)
        }
        StaticCondition::MoreLifeThanOpponent => {
            let l = state.player(you).life;
            state
                .players_in_game()
                .any(|p| p != you && state.player(p).life < l)
        }
        StaticCondition::BasicLandTypes(n) => {
            let mut seen = crate::mana::ColorSet::default();
            for id in &work.ids {
                let c = &chars[work.index[id]];
                if work.on_battlefield(*id) && work.controller_of(*id) == you && c.is_land() {
                    for s in &c.subtypes {
                        if let Some(col) = s.basic_color() {
                            seen = seen.with(col);
                        }
                    }
                }
            }
            seen.iter().count() >= *n as usize
        }
        StaticCondition::SourceCountersHad { kind, n } => {
            state.objects.get(source).map_or(0, |o| o.counters(*kind)) >= *n
        }
        StaticCondition::SourceCounters { kind, n, at_least } => {
            let have = state.objects.get(source).map_or(0, |o| o.counters(*kind));
            if *at_least { have >= *n } else { have <= *n }
        }
        StaticCondition::SourceCounterParity { even } => {
            let have = state
                .objects
                .get(source)
                .map_or(0, |o| o.counters(crate::card::CounterKind::Any));
            have.is_multiple_of(2) == *even
        }
        // CR 702.176a: cast for its impending cost, with a time counter.
        StaticCondition::Impending => state.objects.get(source).is_some_and(|o| {
            o.alt == crate::state::AltCast::Impending
                && o.counters(crate::card::CounterKind::Time) > 0
        }),
        StaticCondition::OpponentPoisonAtLeast(n) => state
            .players_in_game()
            .any(|p| p != you && state.player(p).poison >= *n),
        StaticCondition::Or(a, b) => {
            static_condition_holds(work, a, source) || static_condition_holds(work, b, source)
        }
        StaticCondition::Not(a) => !static_condition_holds(work, a, source),
        StaticCondition::YouControlEach(filters) => filters.iter().all(|filter| {
            work.ids.iter().any(|id| {
                work.on_battlefield(*id)
                    && filter.matches(
                        *id,
                        work.controller_of(*id),
                        &chars[work.index[id]],
                        Some(source),
                        Some(you),
                    )
            })
        }),
        // "as long as any player controls a black permanent": the filter
        // names no controller.
        StaticCondition::OnBattlefield { filter, at_least } => {
            work.ids
                .iter()
                .filter(|id| {
                    work.on_battlefield(**id)
                        && filter.matches(
                            **id,
                            work.controller_of(**id),
                            &chars[work.index[*id]],
                            Some(source),
                            Some(you),
                        )
                        // "As long as a creature has a -1/-1 counter on
                        // it" (Tenacious Hunter), as for `YouControl`.
                        && filter
                            .status
                            .counter
                            .is_none_or(|q| state.objects[**id].counters_match(q))
                        && is_token_ok(state, filter, **id)
                        // "As long as two or more creatures are blocking it"
                        // (Rampaging Cyclops).
                        && state.combat_with_ok(filter.combat_with, Some(source), **id)
                        && condition_attach_ok(work, chars, filter, **id, you)
                })
                .count()
                >= *at_least as usize
        }
        StaticCondition::YouControlAtMost { filter, n } => {
            work.ids
                .iter()
                .filter(|id| {
                    work.on_battlefield(**id)
                        && filter.matches(
                            **id,
                            work.controller_of(**id),
                            &chars[work.index[*id]],
                            Some(source),
                            Some(you),
                        )
                })
                .count()
                <= *n as usize
        }
        StaticCondition::YouControlNone(filter) => !work.ids.iter().any(|id| {
            work.on_battlefield(*id)
                && filter
                    .tapped
                    .is_none_or(|t| work.state.objects[*id].tapped == t)
                && filter.matches(
                    *id,
                    work.controller_of(*id),
                    &chars[work.index[id]],
                    Some(source),
                    Some(you),
                )
        }),
        // "This creature can't be blocked as long as defending player
        // controls an untapped land" (Hazy Homunculus): the player the
        // source attacks (CR 506.2); while it isn't attacking, there is
        // none and the condition doesn't hold.
        // Nightkin Ambusher: while it attacks, that player.
        StaticCondition::DefenderRad => state
            .defending_player_of(source)
            .is_some_and(|d| state.player(d).rad > 0),
        StaticCondition::DefenderControls { filter, at_least } => {
            // "Each creature you control has 'can't be blocked as long as
            // defending player controls an artifact land'" (Tanglewalker):
            // the source need not attack itself; the player one of your
            // attackers attacks (two players: the opponent).
            let Some(d) = state.defending_player_of(source).or_else(|| {
                state.combat.as_ref().and_then(|c| {
                    c.attackers
                        .iter()
                        .find(|a| state.objects.get(a.id).is_some_and(|o| o.controller == you))
                        .and_then(|a| state.defending_player_of(a.id))
                })
            }) else {
                return false;
            };
            let n = work
                .ids
                .iter()
                .filter(|id| {
                    work.on_battlefield(**id)
                        && work.controller_of(**id) == d
                        && filter
                            .tapped
                            .is_none_or(|t| state.objects[**id].tapped == t)
                        // The filter's "you" is the defending player
                        // ("defending player controls").
                        && filter.matches(
                            **id,
                            d,
                            &chars[work.index[*id]],
                            Some(source),
                            Some(d),
                        )
                })
                .count();
            if *at_least == 0 {
                n == 0
            } else {
                n >= *at_least as usize
            }
        }
        // Judged as attackers are declared, or as a permanent enters; not
        // by a static ability. A static ability has no "they" or
        // triggering object, and doesn't read who is attacking.
        StaticCondition::DefenderPoisoned
        | StaticCondition::OthersInCombat { .. }
        | StaticCondition::MoreCreaturesThanOpponent { .. }
        | StaticCondition::Escaped
        | StaticCondition::NotTheirTurn
        | StaticCondition::ThatLife { .. }
        | StaticCondition::ThatCompared { .. }
        | StaticCondition::ThatFewerLands
        | StaticCondition::ThatIsOpponent
        | StaticCondition::TargetControllerNoOtherCreatures
        | StaticCondition::TriggerHadYourAura
        | StaticCondition::Attacking { .. }
        | StaticCondition::ItEnteredUnderYourControl
        | StaticCondition::HostCombatDamagedCreature
        | StaticCondition::NotBeingDeclaredAttacker
        | StaticCondition::SourceDamagedThatPlayer(_)
        | StaticCondition::SourceDamagedThisTurn(_)
        | StaticCondition::SourceDamagedOtherCreature
        | StaticCondition::TriggerIs(_)
        | StaticCondition::HappilyEverAfter
        | StaticCondition::ExploitedThat => false,
        StaticCondition::AttackedLastTurn => state.attacked_last_turn.contains(&(you, source)),
        StaticCondition::PairedWithSoulbond => state.paired_with_soulbond(source),
        // Fixed as the permanent enters (CR 702.33c), so no cache bump.
        StaticCondition::Kicked => state.objects.get(source).is_some_and(|o| o.cast.kicked()),
        StaticCondition::Bargained => state
            .objects
            .get(source)
            .is_some_and(|o| o.cast.bargained()),
        StaticCondition::Saddled => state.saddled.contains(&source),
        StaticCondition::Teamwork => state.objects.get(source).is_some_and(|o| o.cast.teamwork()),
        StaticCondition::Beheld => state.objects.get(source).is_some_and(|o| o.cast.beheld()),
        StaticCondition::OptionalCostPaid => state
            .objects
            .get(source)
            .is_some_and(|o| o.cast.optional_paid()),
        StaticCondition::OffspringPaid => state
            .objects
            .get(source)
            .is_some_and(|o| o.cast.offspring()),
        StaticCondition::ActivatedThisTurn(n) => {
            state
                .activated_once
                .iter()
                .filter(|(id, _)| *id == source)
                .count()
                >= *n as usize
        }
        StaticCondition::EachHandEmpty => state
            .players_in_game()
            .all(|p| state.player(p).hand.is_empty()),
        StaticCondition::LibraryAtMost(n) => state
            .players_in_game()
            .any(|p| state.player(p).library.len() <= *n as usize),
        StaticCondition::HandExactly(n) => state.cards_in_hand(you) == *n as usize,
        StaticCondition::CardsInHand { n, at_most } => {
            let h = state.cards_in_hand(you);
            if *at_most {
                h <= *n as usize
            } else {
                h >= *n as usize
            }
        }
        StaticCondition::PlayerControlsNone(filter) => !state.players_in_game().all(|p| {
            work.ids.iter().any(|id| {
                work.on_battlefield(*id)
                    && work.controller_of(*id) == p
                    && filter.matches(*id, p, &chars[work.index[id]], Some(source), Some(p))
            })
        }),
        StaticCondition::OpponentControls { filter, at_least } => {
            state.players_in_game().filter(|p| *p != you).any(|p| {
                let n = work
                    .ids
                    .iter()
                    .filter(|id| {
                        work.on_battlefield(**id)
                            && work.controller_of(**id) == p
                            && filter.matches(
                                **id,
                                p,
                                &chars[work.index[*id]],
                                Some(source),
                                Some(p),
                            )
                            && filter
                                .tapped
                                .is_none_or(|t| state.objects[**id].tapped == t)
                            && is_token_ok(state, filter, **id)
                    })
                    .count();
                // "an opponent controls no basic lands": 0 is none.
                if *at_least == 0 {
                    n == 0
                } else {
                    n >= *at_least as usize
                }
            })
        }
        StaticCondition::SourceIs(filter) => work.index.get(&source).is_some_and(|i| {
            filter.matches(
                source,
                work.controller_of(source),
                &chars[*i],
                Some(source),
                Some(you),
            ) && filter
                .tapped
                .is_none_or(|t| state.objects[source].tapped == t)
                // "As long as this creature has a counter on it" (Demon
                // Wall, CR 122.1).
                && filter
                    .status
                    .counter
                    .is_none_or(|q| state.objects[source].counters_match(q))
                // "As long as this creature entered this turn": a new turn
                // bumps `cversion`.
                && (!filter.status.entered_this_turn
                    || state.objects[source].timestamp >= state.turn_started_at)
                && is_token_ok(state, filter, source)
        }),
        StaticCondition::AttachedInCombatWith(filter) => {
            let Some(host) = state.objects[source].attached_to else {
                return false;
            };
            let Some(c) = state.combat.as_ref() else {
                return false;
            };
            c.attackers
                .iter()
                .flat_map(|a| {
                    let theirs: &[ObjId] = if a.id == host { &a.blockers } else { &[] };
                    let attacker = a.blockers.contains(&host).then_some(a.id);
                    theirs.iter().copied().chain(attacker)
                })
                .any(|other| {
                    work.index.get(&other).is_some_and(|i| {
                        filter.matches(
                            other,
                            work.controller_of(other),
                            &chars[*i],
                            Some(source),
                            Some(you),
                        )
                    })
                })
        }
        StaticCondition::AttachedIs(filter) => state.objects[source]
            .attached_to
            .and_then(|host| work.index.get(&host).map(|i| (host, *i)))
            .is_some_and(|(host, i)| {
                work.on_battlefield(host)
                    && filter.matches(
                        host,
                        work.controller_of(host),
                        &chars[i],
                        Some(source),
                        Some(you),
                    )
                    && filter
                        .tapped
                        .is_none_or(|t| state.objects[host].tapped == t)
                    // "if it has a sleep counter on it" (Venarian Gold).
                    && filter
                        .status
                        .counter
                        .is_none_or(|q| state.objects[host].counters_match(q))
                    && is_token_ok(state, filter, host)
                    // "As long as enchanted creature is attacking alone"
                    // (Security Bypass, CR 506.5): declaring attackers
                    // bumps the cache (`combat_bump`).
                    && (!filter.status.attacking_alone
                        || state
                            .combat
                            .as_ref()
                            .is_some_and(|c| c.attackers.len() == 1 && c.attackers[0].id == host))
                    // "As long as another Aura is attached to enchanted
                    // creature" (Face of Divinity): attaching and leaving
                    // bump the cache.
                    && (!filter.status.aura_other
                        || state.battlefield.iter().any(|a| {
                            *a != source
                                && state.objects[*a].attached_to == Some(host)
                                && work.index.get(a).is_some_and(|j| {
                                    chars[*j].has_subtype(crate::card::Subtype::AURA)
                                })
                        }))
                    // "As long as enchanted creature has toxic" (CR 702.164).
                    && (!filter.status.toxic
                        || chars[i].abilities.iter().any(|a| {
                            matches!(state.pool.ability(*a), AbilityDef::Toxic(_))
                        }))
            }),
        StaticCondition::MostCommonColor(color) => {
            let mut n = [0u32; 5];
            for id in &state.battlefield {
                if let Some(i) = work.index.get(id) {
                    for (k, c) in crate::mana::Color::ALL.iter().enumerate() {
                        n[k] += u32::from(chars[*i].colors.contains(*c));
                    }
                }
            }
            let own = n[*color as usize];
            own > 0 && n.iter().all(|k| *k <= own)
        }
        StaticCondition::SourceOnBattlefield => work.index.get(&source).is_some(),
        StaticCondition::SourceNotOwned => state
            .objects
            .get(source)
            .is_some_and(|o| o.owner != o.controller),
        StaticCondition::SourceModified => {
            let has = |id: ObjId, sub: crate::card::Subtype| {
                work.index
                    .get(&id)
                    .is_some_and(|i| chars[*i].has_subtype(sub))
            };
            state.modified(
                source,
                |id| has(id, crate::card::Subtype::EQUIPMENT),
                |id| has(id, crate::card::Subtype::AURA),
            )
        }
        StaticCondition::TotalPower(_) | StaticCondition::DifferentPowers(_) => {
            let powers = work.ids.iter().filter_map(|id| {
                let c = &chars[work.index[id]];
                (work.on_battlefield(*id) && work.controller_of(*id) == you && c.is_creature())
                    .then(|| c.power())
            });
            match cond {
                StaticCondition::TotalPower(n) => {
                    powers.sum::<i32>() >= i32::try_from(*n).unwrap_or(i32::MAX)
                }
                StaticCondition::DifferentPowers(n) => {
                    let mut v: Vec<i32> = powers.collect();
                    v.sort_unstable();
                    v.dedup();
                    v.len() >= *n as usize
                }
                _ => unreachable!(),
            }
        }
        StaticCondition::And(a, b) => {
            static_condition_holds(work, a, source) && static_condition_holds(work, b, source)
        }
        StaticCondition::TotalToughness(n) => {
            work.ids
                .iter()
                .filter_map(|id| {
                    let c = &chars[work.index[id]];
                    (work.on_battlefield(*id) && work.controller_of(*id) == you && c.is_creature())
                        .then(|| c.toughness())
                })
                .sum::<i32>()
                >= i32::try_from(*n).unwrap_or(i32::MAX)
        }
        StaticCondition::OpponentHasMore(what) => {
            let n = |p: crate::ids::PlayerId| -> i64 {
                match what {
                    crate::card::MoreWhat::Creatures => i64::try_from(
                        work.ids
                            .iter()
                            .filter(|id| {
                                work.on_battlefield(**id)
                                    && work.controller_of(**id) == p
                                    && work.chars[work.index[*id]].is_creature()
                            })
                            .count(),
                    )
                    .unwrap_or(i64::MAX),
                    crate::card::MoreWhat::Life => i64::from(state.player(p).life),
                    crate::card::MoreWhat::CardsInHand => {
                        i64::try_from(state.cards_in_hand(p)).unwrap_or(i64::MAX)
                    }
                }
            };
            let mine = n(you);
            state.players_in_game().any(|p| p != you && n(p) > mine)
        }
        StaticCondition::OpponentMoreLands => {
            let lands = |p: crate::ids::PlayerId| {
                work.ids
                    .iter()
                    .filter(|id| {
                        work.on_battlefield(**id)
                            && work.controller_of(**id) == p
                            && chars[work.index[*id]].is_land()
                    })
                    .count()
            };
            let mine = lands(you);
            state.players_in_game().any(|p| p != you && lands(p) > mine)
        }
        _ => state.condition_history(cond, you, source),
    }
}

/// `GameState::listed` for the layer system: your attackers this turn
/// matching the filter, judged with the characteristics worked out so far
/// if they are still on the battlefield (asking `characteristics` here
/// would compute them again), or as they last existed.
fn attackers(
    work: &Work<'_>,
    chars: &[Characteristics],
    f: &crate::card::ObjFilter,
    you: crate::ids::PlayerId,
) -> u32 {
    let state = work.state;
    let n = state
        .attackers_this_turn
        .iter()
        .enumerate()
        .filter(|(i, id)| !state.attacked_before(*i, **id))
        .filter(|(_, id)| {
            let (controller, c) = match work.index.get(id) {
                Some(wi) if work.on_battlefield(**id) => (work.controller_of(**id), chars[*wi]),
                _ => match state.lki.get(*id) {
                    Some(l) => (l.object.controller, l.characteristics),
                    None => return false,
                },
            };
            controller == you && f.matches(**id, controller, &c, None, Some(you))
        })
        .count();
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// The timestamp of the static `ability` of `id`, with these `parts`.
fn static_timestamp(
    work: &Work<'_>,
    live: &[Live],
    id: ObjId,
    ability: AbilityId,
    parts: &[Modification],
    granted_cda: bool,
) -> Timestamp {
    // CR 613.2: characteristic-defining abilities apply before
    // other effects in their layer.
    if granted_cda {
        grant_timestamp(live, ability, id, work.state.effect_timestamp(id))
    } else if parts.iter().all(Modification::is_cda) {
        0
    } else if parts
        .iter()
        .any(|p| matches!(p, Modification::CantHaveKeywords(_)))
    {
        // "can't have or gain": after every other ability effect.
        Timestamp::MAX
    } else {
        let own = work.state.effect_timestamp(id);
        // CR 613.7a: an ability it was granted (Rune of Flight on an
        // Equipment) has the grant's timestamp, if that is later.
        let grant = if work.abilities_changed {
            grant_timestamp(live, ability, id, own)
        } else {
            own
        };
        if grant > own
            && !work
                .state
                .base_characteristics(&work.state.objects[id])
                .abilities
                .contains(&ability)
        {
            grant
        } else {
            own
        }
    }
}

/// Static abilities of battlefield permanents whose ability currently exists
/// become live effects (CR 611.3); already-live ones persist (CR 613.6).
fn gather_statics(work: &Work<'_>, live: &mut Vec<Live>, layer: Layer, masks: Option<&Masks>) {
    // `ids` and `chars` are in step; with no object listed twice (the
    // index then has one entry per id) the working characteristics are
    // read by position rather than looked up.
    let in_step = work.index.len() == work.ids.len();
    let bit = layer.bit();
    work.unmet.set(false);
    if masks.is_some_and(|m| m.iter().all(|m| m & bit == 0)) {
        return;
    }
    for (i, id) in work.ids.iter().enumerate() {
        if masks.is_some_and(|m| m[i] & bit == 0) {
            continue;
        }
        let c = if in_step {
            &work.chars[i]
        } else {
            let Some(c) = work.get(*id) else {
                continue;
            };
            c
        };
        // This runs for every object in every layer of every pass: the
        // pool's per-ability layer bits skip what has no part here.
        if !c
            .abilities
            .iter()
            .any(|a| work.state.pool.static_layers(*a) & bit != 0)
        {
            continue;
        }
        let obj = &work.state.objects[*id];
        // A copy of the (inline, `Copy`) set, not a collected vector.
        let abilities = c.abilities;
        for ability in abilities.iter().copied() {
            if work.state.pool.static_layers(ability) & bit == 0 {
                continue;
            }
            let AbilityDef::Static(sa) = work.state.pool.ability(ability) else {
                continue;
            };
            let origin = Origin::Static {
                source: *id,
                ability,
            };
            if live.iter().any(|l| l.origin == origin) {
                continue;
            }
            if let Some(cond) = &sa.condition {
                // Power and toughness are final only after the last
                // layers: an earlier layer's condition on them waits for
                // a second pass.
                let late = layer < Layer::L7aCda && condition_reads_pt(cond);
                if late {
                    work.needs_settled.set(true);
                }
                work.use_settled.set(late);
                let holds = static_condition_holds(work, cond, *id);
                work.use_settled.set(false);
                if !holds {
                    // Another effect in this layer may make it hold (CR
                    // 613.8a: it changes this one's existence).
                    if !late && condition_tests_layer(cond, layer) {
                        work.unmet.set(true);
                    }
                    continue;
                }
            }
            // CR 604.3a: a "power is equal to ..." the object has only by a
            // grant isn't a characteristic-defining ability: it sets base
            // power in layer 7b, timestamped as the later of the object and
            // the grant (CR 613.7a).
            let granted_cda = sa
                .parts
                .iter()
                .any(|p| matches!(p, Modification::CdaPt { .. }))
                && !work
                    .state
                    .base_characteristics(obj)
                    .abilities
                    .contains(&ability);
            let timestamp = static_timestamp(work, live, *id, ability, &sa.parts, granted_cda);
            let mut parts = exiled_keyword_parts(
                work,
                *id,
                live_parts(work.state, obj.chosen, &sa.parts, granted_cda),
            );
            repeat_bonuses(&mut parts, &sa.parts, &abilities, ability);
            if NO_PROTECTION_OF
                .with(std::cell::Cell::get)
                .is_some_and(|a| a == *id || work.state.pool.get(obj.def).auras_stay)
            {
                drop_protection(work.state, &mut parts);
            }
            live.push(Live {
                origin,
                source: Some(*id),
                controller: Some(work.controller_of(*id)),
                timestamp,
                affected: None,
                // "Creatures of the chosen type": the source's choice
                // (CR 607.2a).
                // "Other creatures named ~ get +1/+1": the source's name.
                filter: Some(if sa.affected.enchanted_player {
                    // "Creatures enchanted player controls" (CR 303.4).
                    sa.affected
                        .with_enchanted_player(work.state.attached_player_of(*id))
                } else if sa.affected.chosen {
                    sa.affected.with_chosen(obj.chosen, &work.state.pool)
                } else if sa.affected.same.is_some() {
                    same_filled(work, &sa.affected, Some(*id)).into_owned()
                } else {
                    sa.affected.clone()
                }),
                // "the chosen color" is the source's (CR 607.2a); with none
                // chosen, that part does nothing.
                parts,
                started: false,
                dead: false,
            });
        }
    }
}

/// Per entry of `Work::ids`, the layers its static abilities have parts in
/// (`CardPool::static_layers`), with its working characteristics as
/// `gather_statics` finds them.
type Masks = SmallVec<[u16; 64]>;

fn static_masks(work: &Work<'_>) -> Masks {
    let in_step = work.index.len() == work.ids.len();
    work.ids
        .iter()
        .enumerate()
        .map(|(i, id)| {
            let c = if in_step {
                Some(&work.chars[i])
            } else {
                work.get(*id)
            };
            c.map_or(0, |c| {
                c.abilities
                    .iter()
                    .fold(0, |m, a| m | work.state.pool.static_layers(*a))
            })
        })
        .collect()
}

/// "the last creature card exiled with it" (Duplicant), while it is there.
fn last_exiled_creature(state: &GameState, source: ObjId) -> Option<ObjId> {
    state
        .exiled_with(source)
        .filter(|c| {
            let o = &state.objects[*c];
            !o.exiled_face_down() && state.base_characteristics(o).is_creature()
        })
        .last()
}

/// `Modification::LastExiledTypes`, the `k`th of `parts`, as the creature
/// types of the card and the one it keeps; nothing with no such card.
#[cold]
#[inline(never)]
fn last_exiled_types(
    state: &GameState,
    source: ObjId,
    parts: &mut SmallVec<[Modification; 2]>,
    k: usize,
) {
    let Modification::LastExiledTypes(keeps) = parts.remove(k) else {
        unreachable!("the caller found it there");
    };
    let Some(card) = last_exiled_creature(state, source) else {
        return;
    };
    let c = state.base_characteristics(&state.objects[card]);
    // Changeling works in every zone (CR 702.73a, 604.3).
    if c.keywords.contains(crate::card::Keyword::Changeling) {
        parts.push(Modification::AllCreatureTypes);
        return;
    }
    parts.push(Modification::SetCreatureType(keeps));
    parts.extend(
        c.subtypes
            .iter()
            .filter(|s| s.is_creature_type())
            .map(|s| Modification::AddSubtype(*s)),
    );
}

/// `Modification::LastExiledPt`: the card's power and toughness, one a
/// characteristic-defining ability of its sets counted from its owner in
/// this pass (CR 604.3, 109.5).
#[cold]
#[inline(never)]
fn last_exiled_pt(work: &Work<'_>, source: ObjId) -> Option<Modification> {
    let state = work.state;
    let card = last_exiled_creature(state, source)?;
    let o = &state.objects[card];
    let c = state.base_characteristics(o);
    let (mut power, mut toughness) = (c.power(), c.toughness());
    for a in &c.abilities {
        let AbilityDef::Static(sa) = state.pool.ability(*a) else {
            continue;
        };
        for part in &sa.parts {
            if let Modification::CdaPt {
                count,
                sets,
                plus_toughness,
                ..
            } = part
            {
                let n = per_count(work, Some(card), Some(o.owner), count);
                if sets.power() {
                    power = n;
                }
                if sets.toughness() {
                    toughness = n.saturating_add(*plus_toughness);
                }
            }
        }
    }
    Some(Modification::SetPt {
        power: PtValue::Fixed(power),
        toughness: PtValue::Fixed(toughness),
    })
}

/// "as long as a card exiled with it has flying" (Urborg Scavengers; CR
/// 607.2a): `Modification::ExiledKeywords` as the keywords of the cards the
/// source exiled.
fn exiled_keyword_parts(
    work: &Work<'_>,
    source: ObjId,
    mut parts: SmallVec<[Modification; 2]>,
) -> SmallVec<[Modification; 2]> {
    let mut granted: SmallVec<[crate::card::AbilityId; 4]> = SmallVec::new();
    if parts.iter().any(|p| {
        matches!(
            p,
            Modification::ExiledKeywords(_)
                | Modification::ExiledCreatureKeywords(_)
                | Modification::GraveyardCreatureKeywords(_)
                | Modification::ProtectionFromExiledTypes(_)
                | Modification::LastExiledTypes(_)
                | Modification::LastExiledPt
        )
    }) {
        read_off_board();
    }
    if let Some(k) = parts
        .iter()
        .position(|p| matches!(p, Modification::LastExiledTypes(_)))
    {
        last_exiled_types(work.state, source, &mut parts, k);
    }
    for p in &mut parts {
        let st = work.state;
        let shared = match p {
            Modification::ExiledKeywords(set) => {
                st.shared_keywords(*set, st.exiled_with(source), false)
            }
            Modification::ExiledCreatureKeywords(set) => {
                st.shared_keywords(*set, st.exiled_with(source), true)
            }
            Modification::GraveyardCreatureKeywords(set) => st.shared_keywords(
                *set,
                st.players.iter().flat_map(|p| p.graveyard.iter().copied()),
                true,
            ),
            _ => continue,
        };
        *p = Modification::AddKeywords(shared.0);
        granted.extend(shared.1);
    }
    parts.extend(granted.into_iter().map(Modification::AddAbility));
    // "protection from each of the exiled card's card types" (Mirror
    // Golem): a protection per card type the exiled cards have.
    if let Some(k) = parts
        .iter()
        .position(|p| matches!(p, Modification::ProtectionFromExiledTypes(_)))
    {
        let Modification::ProtectionFromExiledTypes(a) = parts.remove(k) else {
            unreachable!("matched");
        };
        let types = work.state.card_types_exiled_with(source);
        for t in types.iter() {
            parts.push(Modification::AddAbility(a[t as usize]));
        }
    }
    parts
}

/// A static ability's parts as they apply: "the chosen color" or type is
/// the source's `chosen`; with none chosen, that part does nothing. A
/// granted "power is equal to ..." applies in layer 7b (`granted_cda`).
fn live_parts(
    state: &GameState,
    chosen: crate::state::Chosen,
    parts: &[Modification],
    granted_cda: bool,
) -> SmallVec<[Modification; 2]> {
    parts
        .iter()
        .filter_map(|p| match p {
            Modification::ChosenColor => chosen
                .color()
                .map(|c| Modification::SetColors(crate::mana::ColorSet::of([c]))),
            Modification::AddChosenColor => chosen
                .color()
                .map(|c| Modification::AddColors(crate::mana::ColorSet::of([c]))),
            Modification::ProtectionFromChosenParity(a) => match chosen {
                crate::state::Chosen::Parity(odd) => {
                    Some(Modification::AddAbility(a[usize::from(odd)]))
                }
                _ => None,
            },
            Modification::ProtectionFromOtherNumbers(a) => match chosen {
                crate::state::Chosen::Number(n) => a
                    .get(usize::from(n))
                    .map(|id| Modification::AddAbility(*id)),
                _ => None,
            },
            Modification::ProtectionFromChosenCreatures(from) => match chosen {
                crate::state::Chosen::Subtype(s) => Some(Modification::AddAbility(
                    state.pool.protection_from_type(*from, s),
                )),
                _ => None,
            },
            Modification::ProtectionFromChosenType(a) => match chosen {
                crate::state::Chosen::CardType(t) => Some(Modification::AddAbility(a[t as usize])),
                _ => None,
            },
            Modification::ProtectionFromChosen => chosen.color().map(|c| {
                Modification::AddKeywords(crate::card::KeywordSet::of([
                    crate::card::Keyword::protection_from(c),
                ]))
            }),
            // "Enchanted land is the chosen type."
            Modification::ChosenLandType => match chosen {
                crate::state::Chosen::Subtype(s) => s.basic_color().map(Modification::SetLandType),
                _ => None,
            },
            // "is the chosen type in addition to its other types".
            Modification::AddChosenType => match chosen {
                crate::state::Chosen::Subtype(s) => Some(Modification::AddSubtype(s)),
                _ => None,
            },
            // "are the chosen type" (Conspiracy).
            Modification::SetChosenCreatureType => match chosen {
                crate::state::Chosen::Subtype(s) => Some(Modification::SetCreatureType(s)),
                _ => None,
            },
            Modification::CdaPt {
                count,
                sets,
                plus_toughness,
                ..
            } if granted_cda => Some(Modification::CdaPt {
                count: count.clone(),
                sets: *sets,
                plus_toughness: *plus_toughness,
                granted: true,
            }),
            p => Some(p.clone()),
        })
        .collect()
}

/// CR 613.7a: a granted static ability's effect is timestamped as the later
/// of its object (`own`) and the effect that granted it to `id`.
fn grant_timestamp(live: &[Live], ability: AbilityId, id: ObjId, own: Timestamp) -> Timestamp {
    live.iter()
        .filter(|l| {
            l.parts.contains(&Modification::AddAbility(ability))
                && l.affected.as_ref().is_some_and(|a| a.contains(&id))
        })
        .map(|l| l.timestamp)
        .fold(own, std::cmp::max)
}

/// CR 613.8: for each of the effects `here` (in timestamp order), those of
/// the others it depends on as things stand; empty if there is only one.
fn dependencies(work: &Work<'_>, live: &[Live], here: &[usize], layer: Layer) -> Vec<Vec<usize>> {
    let n = here.len();
    let mut deps: Vec<Vec<usize>> = vec![Vec::new(); n];
    if !matches!(layer, Layer::L4Type | Layer::L5Color | Layer::L6Ability) {
        return deps;
    }
    for a in 0..n {
        for b in 0..n {
            if a != b && depends(work, &live[here[a]], &live[here[b]], layer) {
                deps[a].push(b);
            }
        }
    }
    deps
}

/// The next effect to apply of those not `done`: the oldest that depends on
/// none of the others left (CR 613.8b). The effects of a dependency loop
/// apply in timestamp order: then the oldest of those in a loop that waits
/// for nothing outside it.
fn next_effect(deps: &mut [Vec<usize>], done: &[bool]) -> Option<usize> {
    let left = |a: &usize| !done[*a];
    let first = (0..done.len()).find(left)?;
    if let Some(a) = (first..done.len()).find(|a| left(a) && deps[*a].iter().all(|b| done[*b])) {
        return Some(a);
    }
    for (a, d) in deps.iter_mut().enumerate() {
        if done[a] {
            d.clear();
        } else {
            d.retain(|b| !done[*b]);
        }
    }
    (first..done.len()).find(|a| {
        left(a) && (0..done.len()).all(|b| !leads_to(deps, *a, b) || leads_to(deps, b, *a))
    })
}

/// Whether `a` depends on `b`, directly or through others.
fn leads_to(deps: &[Vec<usize>], a: usize, b: usize) -> bool {
    let mut seen = vec![false; deps.len()];
    let mut next = vec![a];
    while let Some(x) = next.pop() {
        for y in &deps[x] {
            if *y == b {
                return true;
            }
            if !std::mem::replace(&mut seen[*y], true) {
                next.push(*y);
            }
        }
    }
    false
}

/// Whether `a` depends on `b` in `layer` (CR 613.8a): applying `b` would
/// change what `a` applies to or whether `a` exists.
fn depends(work: &Work<'_>, a: &Live, b: &Live, layer: Layer) -> bool {
    // One that applies to nothing changes nothing.
    let b_targets = match &b.affected {
        Some(set) if !set.is_empty() => set.as_slice(),
        _ => return false,
    };
    let b_parts: Vec<&Modification> = b.parts.iter().filter(|p| p.layer() == layer).collect();
    if b_parts.is_empty() {
        return false;
    }
    // "has all activated abilities of creatures you control" waits for
    // what gives those creatures abilities or takes them away (CR 613.8a:
    // b changes what a does). Two such effects depend on each other and
    // fall back to timestamp order.
    if layer == Layer::L6Ability
        && a.parts.iter().any(|p| {
            matches!(p, Modification::AddActivatedOf(f) | Modification::AddActivatedKindOf(_, f)
                if matches!(**f, crate::card::CountExpr::Permanents(_)))
        })
        && b_parts.iter().any(|p| {
            matches!(
                p,
                Modification::AddAbility(_)
                    | Modification::AddActivatedOf(_)
                    | Modification::AddActivatedKindOf(..)
                    | Modification::RemoveAllAbilities
                    | Modification::RemoveAllButManaAbilities
            )
        })
    {
        return true;
    }
    // Existence: b removes the ability generating a from a's source, by
    // what it does in this layer: a loss of abilities in layer 6 is no
    // dependency in layer 4 (Alpine Moon and Urborg, Tomb of Yawgmoth).
    if let (Origin::Static { source, .. }, true) =
        (a.origin, b_targets.contains(&a.source.unwrap_or_default()))
    {
        let removes = b_parts.iter().any(|p| {
            matches!(
                p,
                Modification::RemoveAllAbilities
                    | Modification::RemoveAllButManaAbilities
                    | Modification::SetLandType(_)
            )
        });
        // One that began applying in an earlier layer goes on whatever
        // becomes of its ability (CR 613.6): no dependency, so timestamps
        // decide (Goddric, Cloaked Reveler under Mystic Subdual).
        if removes && !a.started && work.on_battlefield(source) {
            return true;
        }
    }
    // Existence: the condition a's ability has ("As long as enchanted
    // artifact isn't a creature", Animate Artifact) holds before b is
    // applied and not after (a Vehicle's crew ability).
    if layer == Layer::L4Type
        && !a.started
        && let Some((source, cond)) = type_condition(work, a)
        && !static_condition_holds(&with_applied(work, b_targets, &b_parts), cond, source)
    {
        return true;
    }
    // Applies-to: a's filter evaluates differently once b is applied. Only
    // parts that change something a filter can test need checking.
    let Some(filter) = &a.filter else {
        return false;
    };
    // What one that has started applies to is settled (CR 613.6).
    // "Creatures you control with toxic have lifelink" (Skrelv's Hive)
    // waits for what gives a creature toxic, whichever is older.
    if a.started
        || !filter_tests_layer(work, filter, b, layer)
        || (layer == Layer::L6Ability && work.only_rules(a))
    {
        return false;
    }
    let after = with_applied(work, b_targets, &b_parts).matching(filter, a.source, a.controller);
    a.affected.as_ref() != Some(&after)
}

/// Whether a filter tests something the layer 6 change `part` can give or
/// take away: the keywords, toxic, an activated ability, or having no
/// abilities at all.
fn filter_tests_ability(f: &ObjFilter, part: &Modification, state: &GameState) -> bool {
    use crate::card::Keyword;
    if f.no_abilities {
        return true;
    }
    let q = &f.status;
    let activated = q.has_activated
        || q.has_nonmana_activated
        || q.has_mana_ability
        || q.no_mana_ability
        || q.has_tap_activated;
    let tests = |k: KeywordSet| f.keywords.intersects(k) || f.not_keywords.intersects(k);
    let tested = match part {
        Modification::AddKeywords(k)
        | Modification::RemoveKeywords(k)
        | Modification::CantHaveKeywords(k) => tests(*k),
        Modification::RemoveShields => true,
        Modification::AddAbility(a) => match state.pool.ability(*a) {
            AbilityDef::Toxic(_) => q.toxic,
            AbilityDef::Protection(_) => tests(KeywordSet::of([Keyword::ProtectionFromFilter])),
            AbilityDef::HexproofFrom(_) | AbilityDef::Untargetable(_) => {
                tests(KeywordSet::of([Keyword::HexproofFromFilter]))
            }
            AbilityDef::Landwalk(_) => tests(KeywordSet::of([Keyword::LandwalkFilter])),
            AbilityDef::Activated(_)
            | AbilityDef::TapForMana(_)
            | AbilityDef::SacForMana(_)
            | AbilityDef::RestrictedMana { .. } => activated,
            _ => false,
        },
        Modification::AddActivatedOf(_) | Modification::AddActivatedKindOf(..) => activated,
        Modification::RemoveAllAbilities | Modification::RemoveAllButManaAbilities => {
            activated || q.toxic || !f.keywords.is_empty() || !f.not_keywords.is_empty()
        }
        _ => false,
    };
    tested
        || f.or
            .as_deref()
            .is_some_and(|o| filter_tests_ability(o, part, state))
}

/// Whether a filter tests card types or subtypes, which layer 4 changes.
fn filter_tests_types(f: &ObjFilter) -> bool {
    f.types != crate::card::TypeSet::default()
        || f.any_types != crate::card::TypeSet::default()
        || f.not_types != crate::card::TypeSet::default()
        || !f.not_subtypes.is_empty()
        || !f.subtypes.is_empty()
        || f.or.as_deref().is_some_and(filter_tests_types)
}

/// Whether a filter tests colors, which layer 5 changes.
fn filter_tests_colors(f: &ObjFilter) -> bool {
    f.colors.is_some()
        || f.not_colors != crate::mana::ColorSet::default()
        || f.color_count.is_some()
        || f.or.as_deref().is_some_and(filter_tests_colors)
}

/// Whether a filter tests keywords, which layer 6 changes.
fn filter_tests_keywords(f: &ObjFilter) -> bool {
    !f.keywords.is_empty()
        || !f.not_keywords.is_empty()
        || f.or.as_deref().is_some_and(filter_tests_keywords)
}

/// Whether a condition asks about permanents that pass `tests`.
fn condition_tests(cond: &StaticCondition, tests: fn(&ObjFilter) -> bool) -> bool {
    match cond {
        StaticCondition::SourceIs(f)
        | StaticCondition::AttachedIs(f)
        | StaticCondition::YouControlNone(f)
        | StaticCondition::PlayerControlsNone(f)
        | StaticCondition::YouControl { filter: f, .. }
        | StaticCondition::OpponentControls { filter: f, .. }
        | StaticCondition::OnBattlefield { filter: f, .. }
        | StaticCondition::YouControlAtMost { filter: f, .. } => tests(f),
        StaticCondition::YouControlEach(fs) => fs.iter().any(tests),
        StaticCondition::And(a, b) | StaticCondition::Or(a, b) => {
            condition_tests(a, tests) || condition_tests(b, tests)
        }
        StaticCondition::Not(a) => condition_tests(a, tests),
        _ => false,
    }
}

/// Whether an effect of `layer` may change whether a condition holds.
fn condition_tests_layer(cond: &StaticCondition, layer: Layer) -> bool {
    match layer {
        // Counts of types take many forms (domain, "two or more colors
        // among ..."), and few permanents have one here.
        Layer::L4Type => true,
        Layer::L5Color => condition_tests(cond, filter_tests_colors),
        Layer::L6Ability => condition_tests(cond, filter_tests_keywords),
        _ => false,
    }
}

/// The condition of the static ability `l` comes from, with its source, if
/// it tests the types of permanents.
fn type_condition<'a>(work: &Work<'a>, l: &Live) -> Option<(ObjId, &'a StaticCondition)> {
    let Origin::Static { source, ability } = l.origin else {
        return None;
    };
    let state: &'a GameState = work.state;
    let AbilityDef::Static(sa) = state.pool.ability(ability) else {
        return None;
    };
    // One that reads power or toughness is judged once, on the finished
    // characteristics (`gather_statics`).
    let cond = sa.condition.as_ref()?;
    (condition_tests(cond, filter_tests_types) && !condition_reads_pt(cond))
        .then_some((source, cond))
}

/// `work` as it would be with `parts` applied to `targets`.
fn with_applied<'a>(work: &Work<'a>, targets: &[ObjId], parts: &[&Modification]) -> Work<'a> {
    let mut scratch_chars = work.chars.clone();
    for t in targets {
        if let Some(&wi) = work.index.get(t) {
            for part in parts {
                apply_to(&mut scratch_chars[wi], part, work.state, work.ids[wi]);
            }
        }
    }
    Work {
        state: work.state,
        ids: work.ids.clone(),
        index: work.index.clone(),
        chars: scratch_chars,
        lost_printed: work.lost_printed.clone(),
        entering: work.entering,
        elsewhere: work.elsewhere,
        settled: None,
        use_settled: std::cell::Cell::new(false),
        needs_settled: std::cell::Cell::new(false),
        abilities_changed: false,
        unmet: std::cell::Cell::new(false),
    }
}

fn apply(work: &mut Work<'_>, wi: usize, part: &Modification) {
    if matches!(part, Modification::SetLandType(_)) {
        work.lost_printed[wi] = true;
    }
    let id = work.ids[wi];
    if let Modification::CdaPt {
        count,
        sets,
        plus_toughness,
        ..
    } = part
    {
        // CR 604.3: evaluated against the characteristics as they are
        // after layer 6 (this is layer 7a), from the source's controller.
        let n = per_count(work, Some(id), None, count);
        let c = &mut work.chars[wi];
        if sets.power() {
            c.power = pt16(n);
        }
        if sets.toughness() {
            c.toughness = pt16(n.saturating_add(*plus_toughness));
        }
        return;
    }
    if matches!(
        part,
        Modification::AddAbility(_)
            | Modification::RemoveAllAbilities
            | Modification::RemoveAllButManaAbilities
    ) {
        work.abilities_changed = true;
    }
    apply_to(&mut work.chars[wi], part, work.state, id);
}

/// A "for each" count for a static ability of `source`.
#[allow(clippy::too_many_lines)] // one arm per count
fn per_count(
    work: &Work<'_>,
    source: Option<ObjId>,
    controller: Option<PlayerId>,
    count: &crate::card::CountExpr,
) -> i32 {
    use crate::card::CountExpr;
    read_off_board();
    let state = work.state;
    let Some(you) = controller.or_else(|| source.map(|s| work.controller_of(s))) else {
        return 0;
    };
    let n = match count {
        CountExpr::ExiledWith(f) => {
            source.map_or(0, |s| state.count_exiled_with(s, f.as_ref(), you))
        }
        // "if it devoured a creature" (Hellkite Hatchling, CR 702.82c):
        // fixed as it entered. A devoured permanent's last known
        // information is dropped once it no longer matters to a trigger;
        // a permanent noted without it still counts (a plain devour
        // sacrifices only creatures).
        CountExpr::Devoured(f) => source.map_or(0, |s| {
            state
                .enter_notes
                .iter()
                .filter(|(o, note)| {
                    *o == s
                        && matches!(note, crate::state::EnterNote::Devoured(d)
                            if state.lki.get(d).is_none_or(|l| f.matches(
                                *d,
                                l.object.controller,
                                &l.characteristics,
                                Some(s),
                                Some(you),
                            )))
                })
                .count()
        }),
        CountExpr::LastChosen
        | CountExpr::ThoseStillExiled
        | CountExpr::Players { .. }
        | CountExpr::MostControlled(_)
        | CountExpr::MostThisWay(_)
        | CountExpr::CreatedStat(_)
        | CountExpr::DifferentManaCosts(_)
        | CountExpr::AttachedToEnchantedPlayer(_)
        | CountExpr::CardsInLibrary => return 0,
        CountExpr::NotedNumber => {
            return source.map_or(0, |s| i32::try_from(state.noted_number(s)).unwrap_or(0));
        }
        CountExpr::ExiledStat(_) | CountExpr::ExiledColors => {
            return source.map_or(0, |s| {
                i32::try_from(state.exiled_with_count(s, count)).unwrap_or(i32::MAX)
            });
        }
        CountExpr::CardsInExile {
            filter,
            graveyard,
            mana_value: false,
        } => state.owned_in_exile(you, filter.as_ref(), *graveyard, source),
        CountExpr::CardsInExile {
            filter,
            graveyard,
            mana_value: true,
        } => usize::try_from(state.owned_in_exile_mana_value(
            you,
            filter.as_ref(),
            *graveyard,
            source,
        ))
        .unwrap_or(usize::MAX),
        // "for each Aura and Equipment attached to it": judged from the
        // characteristics computed so far ("Aura or Equipment" needs no
        // state, and asking for it here would compute them again).
        CountExpr::Permanents(f) if f.attached_to.is_some() => {
            let host = match f.attached_to {
                Some(crate::card::AttachedTo::Source) => source,
                Some(crate::card::AttachedTo::SourceHost) => {
                    source.and_then(|s| state.objects.get(s)?.attached_to)
                }
                _ => None,
            };
            work.ids
                .iter()
                .filter(|id| {
                    let o = &state.objects[**id];
                    host.is_some()
                        && o.attached_to == host
                        && o.zone == Zone::Battlefield
                        && f.matches(
                            **id,
                            work.controller_of(**id),
                            &work.chars[work.index[*id]],
                            source,
                            Some(you),
                        )
                })
                .count()
        }
        CountExpr::Permanents(f) => work
            .counted(&same_filled(work, f, source), source, Some(you))
            .len(),
        CountExpr::Domain => {
            let mut seen = crate::mana::ColorSet::default();
            for id in &work.ids {
                if work.on_battlefield(*id) && work.controller_of(*id) == you {
                    let c = &work.chars[work.index[id]];
                    if c.is_land() {
                        for s in &c.subtypes {
                            if let Some(col) = s.basic_color() {
                                seen = seen.with(col);
                            }
                        }
                    }
                }
            }
            seen.iter().count()
        }
        // Vivid: "the number of colors among permanents you control"
        // (Squawkroaster's power).
        CountExpr::ColorsAmongPermanents => {
            let mut seen = crate::mana::ColorSet::default();
            for id in &work.ids {
                if work.on_battlefield(*id) && work.controller_of(*id) == you {
                    for col in work.chars[work.index[id]].colors.iter() {
                        seen = seen.with(col);
                    }
                }
            }
            seen.iter().count()
        }
        CountExpr::CardsInGraveyard(f)
        | CountExpr::CardsInAllGraveyards(f)
        | CountExpr::CardsInOpponentsGraveyards(f) => {
            let f = f.as_ref().map(|f| same_filled(work, f, source));
            let all = matches!(count, CountExpr::CardsInAllGraveyards(_));
            let theirs = matches!(count, CountExpr::CardsInOpponentsGraveyards(_));
            // Tokens in a graveyard (gone at the next state-based check,
            // CR 704.5d) are not cards.
            state
                .players
                .iter()
                .enumerate()
                .filter(|(i, _)| all || (usize::from(you.0) == *i) != theirs)
                .flat_map(|(_, p)| p.graveyard.iter())
                .filter(|id| state.objects[**id].kind != crate::state::ObjKind::Token)
                .filter(|id| {
                    f.as_ref().is_none_or(|f| {
                        let o = &state.objects[**id];
                        let c = state.base_characteristics(o);
                        // While its card is there, the source isn't "other"
                        // (Boneyard Mycodrax off the battlefield; CR 604.3).
                        f.matches(**id, o.owner, &c, source, Some(you))
                            // "for each card with cycling in your
                            // graveyard": qualities of the card.
                            && GameState::card_quals_ok(&f.status, state.pool.get(o.def))
                    })
                })
                .count()
        }
        // "for each scream counter on this Aura": a counter put on or
        // removed from a permanent invalidates the characteristics.
        CountExpr::SourceCounters(kind) => source
            .and_then(|s| state.objects.get(s))
            .map_or(0, |o| o.counters(*kind) as usize),
        CountExpr::HostControllerOthers(f) => {
            let Some(host) = source
                .and_then(|s| state.objects.get(s)?.attached_to)
                .filter(|h| state.objects.contains_key(*h))
            else {
                return 0;
            };
            let p = work.controller_of(host);
            work.ids
                .iter()
                .filter(|id| {
                    **id != host
                        && work.on_battlefield(**id)
                        && work.controller_of(**id) == p
                        && f.matches(**id, p, &work.chars[work.index[*id]], source, Some(you))
                })
                .count()
        }
        CountExpr::HostGraveyard(f) => {
            // Unattached, or attached to what has left (an Aura waiting on
            // the state-based check, CR 704.5m): nothing.
            let Some(host) = source
                .and_then(|s| state.objects.get(s)?.attached_to)
                .filter(|h| state.objects.contains_key(*h))
            else {
                return 0;
            };
            let owner = work.controller_of(host);
            let f = f.as_ref().map(|f| same_filled(work, f, source));
            state
                .player(owner)
                .graveyard
                .iter()
                .filter(|id| state.objects[**id].kind != crate::state::ObjKind::Token)
                .filter(|id| {
                    f.as_ref().is_none_or(|f| {
                        let o = &state.objects[**id];
                        let c = state.base_characteristics(o);
                        f.matches(**id, o.owner, &c, None, Some(you))
                            // "for each card with cycling in your
                            // graveyard": qualities of the card.
                            && GameState::card_quals_ok(&f.status, state.pool.get(o.def))
                    })
                })
                .count()
        }
        // "the number of counters on this creature": every kind.
        CountExpr::SourceAllCounters => source
            .and_then(|s| state.objects.get(s))
            .map_or(0, |o| o.counters.iter().map(|(_, n)| *n as usize).sum()),
        CountExpr::Happened(c) => state.turn_count(c, you, source.unwrap_or_default()) as usize,
        CountExpr::OpponentsHandAtMost(n) => state
            .players_in_game()
            .filter(|p| *p != you && state.cards_in_hand(*p) <= *n as usize)
            .count(),
        CountExpr::OpponentsMoreCards => {
            let mine = state.cards_in_hand(you);
            state
                .players_in_game()
                .filter(|p| *p != you && state.cards_in_hand(*p) > mine)
                .count()
        }
        CountExpr::TwoToX => {
            let x = source.map_or(0, |s| state.x_of(s));
            return 1i32 << x.min(30);
        }
        // From the mana costs as the layers have them so far, like
        // `GreatestManaValue`.
        CountExpr::Total(crate::card::Stat::ManaValue, f) => {
            let f = same_filled(work, f, source);
            work.counted(&f, source, Some(you))
                .iter()
                .map(|id| state.mana_value(&state.objects[*id]) as usize)
                .sum()
        }
        CountExpr::CardTypesInGraveyard => state
            .player(you)
            .graveyard
            .iter()
            .map(|id| &state.objects[*id])
            .filter(|o| o.kind != crate::state::ObjKind::Token)
            .fold(crate::card::TypeSet::default(), |acc, o| {
                acc.union(state.card_types(o))
            })
            .len() as usize,
        CountExpr::CardTypesInAllGraveyards => state
            .players
            .iter()
            .flat_map(|p| p.graveyard.iter())
            .map(|id| &state.objects[*id])
            .filter(|o| o.kind != crate::state::ObjKind::Token)
            .fold(crate::card::TypeSet::default(), |acc, o| {
                acc.union(state.card_types(o))
            })
            .len() as usize,
        CountExpr::Sum(a, b) => {
            return per_count(work, source, controller, a)
                .saturating_add(per_count(work, source, controller, b));
        }
        // Power and toughness may go below 0 (Scourge of the Skyclaves'
        // ruling); `Modification::CdaPt` keeps the sign.
        CountExpr::Minus(a, b) => {
            return per_count(work, source, controller, a)
                .saturating_sub(per_count(work, source, controller, b));
        }
        CountExpr::Const(n) => return i32::try_from(*n).unwrap_or(i32::MAX),
        CountExpr::HighestLife => {
            return state
                .players
                .iter()
                .map(|p| p.life)
                .max()
                .unwrap_or(0)
                .max(0);
        }
        CountExpr::CardsInOpponentsHands => state
            .players_in_game()
            .filter(|p| *p != you)
            .map(|p| state.cards_in_hand(p))
            .sum(),
        CountExpr::CardTypesInOpponentsGraveyards => state
            .players
            .iter()
            .enumerate()
            .filter(|(i, _)| usize::from(you.0) != *i)
            .flat_map(|(_, p)| p.graveyard.iter())
            .map(|id| &state.objects[*id])
            .filter(|o| o.kind != crate::state::ObjKind::Token)
            .fold(crate::card::TypeSet::default(), |acc, o| {
                acc.union(state.card_types(o))
            })
            .len() as usize,
        CountExpr::Plus(k, inner) => {
            return i32::try_from(*k)
                .unwrap_or(0)
                .saturating_add(per_count(work, source, controller, inner));
        }
        CountExpr::Difference(k, inner) => {
            return i32::try_from(*k)
                .unwrap_or(0)
                .saturating_sub(per_count(work, source, controller, inner))
                .max(0);
        }
        CountExpr::Less(k, inner) => {
            return per_count(work, source, controller, inner)
                .saturating_sub(i32::try_from(*k).unwrap_or(0))
                .max(0);
        }
        CountExpr::Divided { by, up, inner } => {
            let n = u32::try_from(per_count(work, source, controller, inner).max(0)).unwrap_or(0);
            return i32::try_from(CountExpr::divide(n, *by, *up)).unwrap_or(i32::MAX);
        }
        CountExpr::GreatestPowerInGraveyard(f) => {
            return state.greatest_power_in_graveyard(you, f);
        }
        CountExpr::GreatestManaValueInGraveyard(f) => {
            return i32::try_from(state.greatest_mana_value_in_graveyard(you, f.as_ref()))
                .unwrap_or(i32::MAX);
        }
        CountExpr::AtLeast(k, inner) => {
            return i32::try_from(*k)
                .unwrap_or(0)
                .max(per_count(work, source, controller, inner));
        }
        // From the mana costs as the layers have them so far, like
        // `GreatestManaValue`.
        CountExpr::GreatestManaValueOf(f) => {
            let f = same_filled(work, f, source);
            work.counted(&f, source, Some(you))
                .iter()
                .map(|id| state.mana_value(&state.objects[*id]) as usize)
                .max()
                .unwrap_or(0)
        }
        // "the greatest mana value among permanents you control" (Kraven,
        // Proud Predator), devotion (CR 700.5): from the mana costs of
        // the permanents as the layers have them so far (a copy effect,
        // layer 1, gives the copy's cost).
        CountExpr::GreatestManaValue => work
            .ids
            .iter()
            .filter(|id| {
                state.objects[**id].zone == Zone::Battlefield && work.controller_of(**id) == you
            })
            .map(|id| state.mana_value(&state.objects[*id]) as usize)
            .max()
            .unwrap_or(0),
        CountExpr::UnspentMana(c) => state.unspent_mana_of(you, *c) as usize,
        CountExpr::Devotion(colors) => {
            work.ids
                .iter()
                .filter(|id| {
                    state.objects[**id].zone == Zone::Battlefield
                        && work.controller_of(**id) == you
                })
                .map(|id| state.mana_cost_of(&state.objects[*id]).devotion(*colors) as usize)
                .sum::<usize>()
                + state.devotion_bonus(you, |id| work.controller_of(id)) as usize
        }
        // From the characteristics worked out so far (colors, types and
        // creature types are set before power and toughness, CR 613.4).
        CountExpr::ColorsAmong(f)
        | CountExpr::CardTypesAmong(f)
        | CountExpr::CreatureTypesAmong(f)
        | CountExpr::PlaneswalkerTypesAmong(f)
        | CountExpr::ColorPairsAmong(f)
        | CountExpr::CountersAmong(_, f)
        | CountExpr::CounterKindsAmong(f)
        | CountExpr::SharingCreatureType(f) => {
            let f = same_filled(work, f, source);
            let group: Vec<(ObjId, Characteristics)> = work
                .counted(&f, source, Some(you))
                .iter()
                .map(|id| (*id, work.chars[work.index[id]]))
                .collect();
            return i32::try_from(state.group_count(count, &group)).unwrap_or(i32::MAX);
        }
        // "the number of differently named lands you control" (Captain
        // Pike, Fullness of Time): names as layer 1 left them (copiable
        // values, CR 613.2), each counted once.
        CountExpr::DifferentlyNamed(f) => {
            let f = same_filled(work, f, source);
            let mut names: SmallVec<[crate::card::NameId; 8]> = SmallVec::new();
            for id in work.counted(&f, source, Some(you)) {
                let c = &work.chars[work.index[&id]];
                // A face-down permanent has no name (CR 708.2).
                if let Some(name) = state.name_key(c)
                    && !state.pool.name_text(name).is_empty()
                    && !names.contains(&name)
                {
                    names.push(name);
                }
            }
            names.len()
        }
        CountExpr::MostSameNamed(f) => {
            let f = same_filled(work, f, source);
            let mut names: SmallVec<[(crate::card::NameId, usize); 8]> = SmallVec::new();
            for id in work.counted(&f, source, Some(you)) {
                let c = &work.chars[work.index[&id]];
                let Some(name) = state
                    .name_key(c)
                    .filter(|n| !state.pool.name_text(*n).is_empty())
                else {
                    continue;
                };
                match names.iter_mut().find(|(n, _)| *n == name) {
                    Some((_, k)) => *k += 1,
                    None => names.push((name, 1)),
                }
            }
            names.iter().map(|(_, k)| *k).max().unwrap_or(0)
        }
        CountExpr::PermanentTypesInGraveyard => state.permanent_types_in_graveyard(you) as usize,
        CountExpr::UnlockedDoors => state.unlocked_doors(you) as usize,
        CountExpr::Prime(inner) => {
            let n = u32::try_from(per_count(work, source, controller, inner).max(0)).unwrap_or(0);
            return i32::try_from(CountExpr::prime_or_zero(n)).unwrap_or(0);
        }
        // "for each of its creature types, to a maximum of 10": the
        // creature's types as layer 4 left them.
        CountExpr::ItsCreatureTypes(max) => {
            return source.and_then(|s| work.index.get(&s)).map_or(0, |wi| {
                i32::try_from(creature_type_count(&work.chars[*wi]).min(*max)).unwrap_or(0)
            });
        }
        CountExpr::GraveyardsWithAtLeast(n) => state.graveyards_with_at_least(*n) as usize,
        CountExpr::CardsInHand => state.cards_in_hand(you),
        // "for each card in its controller's hand" (Righteous Authority):
        // the controller of the host as the layers have it so far.
        CountExpr::HostHand => source
            .and_then(|s| state.objects.get(s)?.attached_to)
            .filter(|h| state.objects.contains_key(*h))
            .map_or(0, |h| state.cards_in_hand(work.controller_of(h))),
        // "for each card in the chosen player's hand" (Nyxathid).
        CountExpr::ChosenHand { .. } => source
            .and_then(|s| state.objects.get(s))
            .and_then(|o| o.chosen.player())
            .map_or(0, |p| state.cards_in_hand(p)),
        CountExpr::OpponentMostCards => state
            .players_in_game()
            .filter(|p| *p != you)
            .map(|p| state.cards_in_hand(p))
            .max()
            .unwrap_or(0),
        CountExpr::HighestOpponentLife => {
            return state
                .players_in_game()
                .filter(|p| *p != you)
                .map(|p| state.player(p).life)
                .max()
                .unwrap_or(0)
                .max(0);
        }
        CountExpr::GraveyardSymbols(colors) => state
            .player(you)
            .graveyard
            .iter()
            .map(|id| state.mana_cost_of(&state.objects[*id]).devotion(*colors) as usize)
            .sum(),
        // "for each differently named dungeon you've completed".
        CountExpr::DungeonsCompletedNames => state.desig.completed_names(you).count_ones() as usize,
        CountExpr::RadCounters { all } => state
            .players_in_game()
            .filter(|p| *all || *p == you)
            .fold(0usize, |a, p| a.saturating_add(state.player(p).rad as usize)),
        CountExpr::OpponentsPoison => state
            .players_in_game()
            .filter(|p| *p != you)
            .fold(0usize, |a, p| a.saturating_add(state.player(p).poison as usize)),
        // "for each of its colors": the colors as layer 5 left them (CR
        // 613.4: colors come before power and toughness).
        CountExpr::ItsColors => {
            return source.and_then(|s| work.index.get(&s)).map_or(0, |wi| {
                i32::try_from(work.chars[*wi].colors.iter().count()).unwrap_or(0)
            });
        }
        CountExpr::ItsManaValue => source
            .and_then(|s| state.objects.get(s))
            .map_or(0, |o| state.mana_value(o) as usize),
        CountExpr::ItsCounters(kind) => source
            .and_then(|s| state.objects.get(s))
            .map_or(0, |o| o.counters(*kind) as usize),
        CountExpr::ItsAttacks => source.map_or(0, |s| state.times_attacked(s)),
        // "for each point of bushido it has": its abilities as layer 6
        // left them.
        CountExpr::MakerCounters(kind) => source.map_or(0, |s| state.maker_counters(s, *kind) as usize),
        CountExpr::ItsBushido => source.and_then(|s| work.index.get(&s)).map_or(0, |wi| {
            let c = &work.chars[*wi];
            let counts = &state.pool.get(c.def).counts;
            // "Bushido X, where X is ..." (Fumiko the Lowblood): as it
            // stands now.
            state
                .pool
                .bushido_points(c.abilities.iter().copied(), |i| {
                    counts.get(usize::from(i)).map_or(0, |n| {
                        u32::try_from(per_count(work, source, controller, n)).unwrap_or(0)
                    })
                }) as usize
        }),
        CountExpr::ItsSymbols(colors) => source
            .and_then(|s| state.objects.get(s))
            .map_or(0, |o| state.mana_cost_of(o).devotion(*colors) as usize),
        // CR 205.3m: the creature types as layer 4 left them.
        CountExpr::SharesTypeWithIt(f) => {
            let Some(s) = source else { return 0 };
            let Some(&si) = work.index.get(&s) else {
                return 0;
            };
            let me = work.chars[si];
            let f = same_filled(work, f, source);
            work.counted(&f, source, Some(you))
                .iter()
                .filter(|id| **id != s && work.chars[work.index[*id]].shares_creature_type(&me))
                .count()
        }
        // CR 201.2: the names as layer 1 left them; a face-down
        // permanent has none (CR 708.2).
        CountExpr::NamedLikeIt(f) => {
            let Some(s) = source else { return 0 };
            let Some(&si) = work.index.get(&s) else {
                return 0;
            };
            let me = work.chars[si];
            if me.name == crate::card::NameId::NONE {
                return 0;
            }
            let f = same_filled(work, f, source);
            work.counted(&f, source, Some(you))
                .iter()
                .filter(|id| {
                    let c = work.chars[work.index[*id]];
                    **id != s
                        && state.pool.shares_name(c.name, me.name)
                })
                .count()
        }
        CountExpr::Life => usize::try_from(state.player(you).life.max(0)).unwrap_or(0),
        CountExpr::LifeBelowStarting => {
            usize::try_from((state.starting_life - state.player(you).life).max(0)).unwrap_or(0)
        }
        // CR 700.8: the largest set of creatures you control filling
        // distinct roles, by the creature types layer 4 left them (as
        // `GameState::count` does for a resolving effect).
        CountExpr::Party(roles) => {
            let mut masks: SmallVec<[(ObjId, u8); 8]> = SmallVec::new();
            for (r, f) in roles.iter().enumerate() {
                for id in work.counted(f, source, Some(you)) {
                    if state.objects[id].controller != you {
                        continue;
                    }
                    match masks.iter_mut().find(|(x, _)| *x == id) {
                        Some((_, m)) => *m |= 1 << r,
                        None => masks.push((id, 1 << r)),
                    }
                }
            }
            let mut reachable: u16 = 1;
            for (_, mask) in masks {
                let mut next = reachable;
                for s in 0..16u16 {
                    if reachable & (1 << s) != 0 {
                        for r in 0..4u16 {
                            if mask & (1 << r) != 0 && s & (1 << r) == 0 {
                                next |= 1 << (s | (1 << r));
                            }
                        }
                    }
                }
                reachable = next;
            }
            (0..16u16)
                .filter(|s| reachable & (1 << s) != 0)
                .map(|s| s.count_ones() as usize)
                .max()
                .unwrap_or(0)
        }
        CountExpr::Speed => usize::from(state.desig.speed(you)),
        CountExpr::Times(k, inner) => {
            return i32::try_from(*k)
                .unwrap_or(0)
                .saturating_mul(per_count(work, source, controller, inner));
        }
        // Resolution-only counts: nothing in a static ability (they would
        // read the characteristics being computed, or a resolving spell's
        // targets). The card language rejects them in a static ability
        // (`CountExpr::in_static`), so none reaches here from a card.
        CountExpr::SourcePower
        | CountExpr::TargetStat { .. }
        | CountExpr::TargetLoyalty(_)
        | CountExpr::TargetCounters(_)
        | CountExpr::ThisWay(..)
        | CountExpr::LifeLostThisWay
        | CountExpr::ChosenNumber
        | CountExpr::ThoseObjects
        | CountExpr::TriggerCounters(_)
        | CountExpr::Votes(_)
        | CountExpr::BlockingIt { .. }
        | CountExpr::TargetManaValue(_)
        | CountExpr::TargetsManaValue
        | CountExpr::AsCast(_)
        | CountExpr::CardManaValue
        | CountExpr::CardStat(_)
        | CountExpr::ExiledCardManaValue
        | CountExpr::GreatestPower(_)
        | CountExpr::SourceToughness
        | CountExpr::OtherInstantSorceryCast { .. }
        | CountExpr::InstantSorceryCastThisTurn
        | CountExpr::OpponentsAttacked
        | CountExpr::Seat(_)
        | CountExpr::SpentColors
        | CountExpr::Convoked
        | CountExpr::KeywordsAmong(..)
        | CountExpr::TriggerYourAuras
        | CountExpr::TimesKicked
        | CountExpr::TimesMutated
        | CountExpr::EnergyPaid
        | CountExpr::SpentTreasure
        | CountExpr::SpentCave
        | CountExpr::SpentSnow
        | CountExpr::SpentPairs(_)
        | CountExpr::DevotionChosen
        | CountExpr::SpentTotal
        | CountExpr::ThatSpellSpent
        | CountExpr::ThatSpellKicks
        | CountExpr::ThatSpellSpentColors
        | CountExpr::ThatSpellX
        | CountExpr::ModesChosen
        | CountExpr::TimesResolved
        | CountExpr::ThatSpellSymbols(_)
        | CountExpr::TriggerStat(_)
        | CountExpr::DefendingGraveyard(_)
        | CountExpr::AttachedStat(_)
        | CountExpr::MovedStat { .. }
        | CountExpr::GroupPower
        | CountExpr::MovedSymbols { .. }
        | CountExpr::RevealedSymbols(_)
        | CountExpr::RevealedSameManaValue
        | CountExpr::TargetHand(_)
        | CountExpr::TargetExile(_)
        | CountExpr::TargetPoison(_)
        | CountExpr::GreatestToughness(_)
        | CountExpr::GreatestPowerOrToughness(_)
        | CountExpr::TargetLibrary(_)
        | CountExpr::ThatSpellColors
        | CountExpr::ThatSpellChosenColors
        | CountExpr::SourceDamage
        | CountExpr::TriggerAmount
        | CountExpr::TargetColors(_)
        | CountExpr::TargetSpent(_)
        | CountExpr::Their(_)
        | CountExpr::TheirPermanents(_)
        | CountExpr::OpponentsControlling(_)
        | CountExpr::PlayersDidntDiscard { .. }
        | CountExpr::OpponentsControlledThisWay { .. }
        | CountExpr::LibraryTop
        | CountExpr::CardTypesCastThisTurn
        | CountExpr::CardTypesThisWay(_)
        | CountExpr::DifferentPowers(_)
        | CountExpr::HappenedTo { .. }
        | CountExpr::HappenedToEnchanted(_)
        | CountExpr::DifferentManaValues { .. }
        | CountExpr::DifferentManaValuesInHand
        | CountExpr::GreatestManaValueInExile
        | CountExpr::TriggerPtDifference
        | CountExpr::PowerOverBase
        | CountExpr::ChosenPowerDifference
        | CountExpr::ChosenToxic
        | CountExpr::RingBearerPower
        | CountExpr::TheirGraveyard(_)
        | CountExpr::CoinsHeads
        | CountExpr::X
        | CountExpr::TargetPlayerCards { .. }
        // Power and toughness are what the layers are computing.
        | CountExpr::Total(..)
        | CountExpr::DamageThisWay { .. }
        | CountExpr::DiscoveredMv
        | CountExpr::CounteredThisWay => 0,
    };
    i32::try_from(n).unwrap_or(i32::MAX)
}

/// A static ability's filter with "named ~" filled in from its source as
/// the layers have it so far (a copy effect, layer 1, gives the copy's
/// name); other filters as they are.
fn same_filled<'f>(
    work: &Work<'_>,
    f: &'f ObjFilter,
    source: Option<ObjId>,
) -> std::borrow::Cow<'f, ObjFilter> {
    if f.same.is_none() {
        return std::borrow::Cow::Borrowed(f);
    }
    read_off_board();
    // "for each land on the battlefield with the same name as the exiled
    // card": the cards in exile, which no layer changes.
    if f.same
        .is_some_and(|s| matches!(s.of, crate::card::SameOf::Exiled(_)))
    {
        return std::borrow::Cow::Owned(work.state.with_same_of(f, source));
    }
    // "Creatures that share a color with equipped creature get +1/+1"
    // (Konda's Banner): what the source is attached to, as the layers
    // have it so far.
    let of = match f.same.map(|s| s.of) {
        Some(crate::card::SameOf::Host) => source
            .and_then(|s| work.state.objects.get(s))
            .and_then(|o| o.attached_to),
        _ => source,
    };
    let c = if f
        .same
        .is_some_and(|s| s.of == crate::card::SameOf::TopOfLibrary)
    {
        source
            .and_then(|s| work.state.objects.get(s))
            .and_then(|o| work.state.player(o.controller).library.last())
            .map(|t| work.state.base_characteristics(&work.state.objects[*t]))
    } else {
        of.and_then(|s| work.index.get(&s).map(|wi| work.chars[*wi]))
    };
    let name = c.and_then(|c| work.state.name_key(&c));
    let share = f
        .same
        .filter(|s| !matches!(s.of, crate::card::SameOf::Target(_)))
        .and_then(|s| crate::state::creature_share_negate(s.what))
        .map(|neg| Box::new(crate::card::CreatureShare::of(c.as_ref(), neg)));
    let mut g = f.with_same(
        name,
        c.map(|c| c.colors).unwrap_or_default(),
        c.map(|c| c.power),
        c.map(|c| c.types).unwrap_or_default(),
        &work.state.pool,
    );
    if share.is_some() {
        g.creature_share = share;
    }
    std::borrow::Cow::Owned(g)
}

/// Adds to `out` the abilities `activated_of` takes from one object with
/// characteristics `c`, its triggered ones too if `triggered`.
fn take_activated(
    work: &Work<'_>,
    out: &mut SmallVec<[AbilityId; 8]>,
    each: bool,
    c: &Characteristics,
    on_battlefield: Option<ObjId>,
    triggered: bool,
) {
    let state = work.state;
    for color in c.land_mana() {
        let a = state.pool.basic_mana(color);
        if !out.contains(&a) {
            out.push(a);
        }
    }
    // Triggered abilities kept as keywords ("Some keyword abilities,
    // such as prowess, are triggered abilities", Koh's ruling).
    if triggered && c.keywords.intersects(KeywordSet::TRIGGERED) {
        out.extend(
            c.keywords
                .iter()
                .filter_map(|k| state.pool.keyword_trigger(k)),
        );
    }
    for a in c.abilities.iter().copied() {
        let activated = match state.pool.ability(a) {
            AbilityDef::Activated(ab) => {
                !ab.from_hand
                    && !ab.from_graveyard
                    && !ab.from_exile
                    && ab
                        .conditions
                        .iter()
                        .all(|cond| gate_open(work, cond, on_battlefield))
            }
            AbilityDef::TapForMana(_)
            | AbilityDef::SacForMana(_)
            | AbilityDef::RestrictedMana { .. } => true,
            AbilityDef::Triggered(_) => triggered,
            _ => false,
        };
        // A second instance of a triggered ability triggers too (CR
        // 113.2c, `granted_twice`).
        if activated && (each || granted_twice(state, a) || !out.contains(&a)) {
            out.push(a);
        }
    }
}

/// The activated abilities `from` names for "has all activated abilities
/// of ..." (`Modification::AddActivatedOf`) from a static ability of
/// `source`: a permanent's as worked out so far in this pass (they may be
/// granted ones), a card's in another zone as printed. Basic land types'
/// mana abilities (CR 305.6) are among them though not listed; abilities
/// that work only from a hand or a graveyard are not, nor one that a max
/// speed ability or a level symbol would give the object but doesn't now
/// (`gate_open`). The same ability of
/// two objects is listed twice where instances count: with `each`, or if
/// its uses are limited (`granted_twice`).
fn activated_of(
    work: &Work<'_>,
    source: Option<ObjId>,
    controller: Option<PlayerId>,
    from: &crate::card::CountExpr,
    each: bool,
) -> SmallVec<[AbilityId; 8]> {
    use crate::card::CountExpr;
    read_off_board();
    let state = work.state;
    let mut out: SmallVec<[AbilityId; 8]> = SmallVec::new();
    let Some(you) = controller.or_else(|| source.map(|s| work.controller_of(s))) else {
        return out;
    };
    let mut take = |c: &Characteristics, on_battlefield: Option<ObjId>, triggered: bool| {
        take_activated(work, &mut out, each, c, on_battlefield, triggered);
    };
    // A card in another zone: its printed characteristics; a token there
    // (gone at the next state-based check, CR 704.5d) is not a card.
    let card_ok = |id: &ObjId, f: Option<&ObjFilter>| {
        let o = &state.objects[*id];
        o.kind != crate::state::ObjKind::Token
            && f.is_none_or(|f| {
                let c = state.base_characteristics(o);
                f.matches(*id, o.owner, &c, None, Some(you))
            })
    };
    match from {
        CountExpr::Permanents(f) => {
            for id in work.matching(&same_filled(work, f, source), source, Some(you)) {
                if let Some(c) = work.get(id) {
                    take(c, Some(id), false);
                }
            }
        }
        CountExpr::CardsInGraveyard(f) | CountExpr::CardsInAllGraveyards(f) => {
            let all = matches!(from, CountExpr::CardsInAllGraveyards(_));
            let f = f.as_ref().map(|f| same_filled(work, f, source));
            for (i, p) in state.players.iter().enumerate() {
                if !all && usize::from(you.0) != i {
                    continue;
                }
                for id in &p.graveyard {
                    if card_ok(id, f.as_deref()) {
                        take(
                            &state.base_characteristics(&state.objects[*id]),
                            None,
                            false,
                        );
                    }
                }
            }
        }
        CountExpr::ExiledWith(f) => {
            if let Some(s) = source {
                for id in state.exiled_with(s) {
                    if card_ok(&id, f.as_ref()) {
                        take(&state.base_characteristics(&state.objects[id]), None, false);
                    }
                }
            }
        }
        // "the last chosen card" (Koh): its activated and triggered
        // abilities, as printed.
        CountExpr::LastChosen => {
            if let Some(s) = source {
                for l in &state.linked_exiles {
                    if l.source == s
                        && l.chosen
                        && state
                            .objects
                            .get(l.card)
                            .is_some_and(|o| o.zone == Zone::Exile && !o.exiled_face_down())
                    {
                        take(
                            &state.base_characteristics(&state.objects[l.card]),
                            None,
                            true,
                        );
                    }
                }
            }
        }
        // "this creature has all activated abilities of that card": the
        // top card of your library, as printed.
        CountExpr::LibraryTop => {
            if let Some(t) = state.player(you).library.last() {
                take(&state.base_characteristics(&state.objects[*t]), None, false);
            }
        }
        // The card language compiles no other source.
        _ => {}
    }
    out
}

/// "Max speed — [Ability]" (CR 702.178a) and a level symbol (CR 711.2) are
/// static abilities that give the object the ability, compiled as that
/// ability with the condition `cond`: whether the object `on_battlefield`
/// has it now. A card elsewhere (`None`) doesn't, for the static ability
/// works only on the battlefield (CR 113.6). True of any other condition,
/// a restriction the ability itself has.
fn gate_open(work: &Work<'_>, cond: &StaticCondition, on_battlefield: Option<ObjId>) -> bool {
    fn is_gate(cond: &StaticCondition) -> bool {
        match cond {
            StaticCondition::MaxSpeed => true,
            StaticCondition::SourceCounters { kind, .. } => {
                *kind == crate::card::CounterKind::Level
            }
            StaticCondition::And(a, b) => is_gate(a) && is_gate(b),
            _ => false,
        }
    }
    !is_gate(cond) || on_battlefield.is_some_and(|id| static_condition_holds(work, cond, id))
}

/// CR 113.2c: an object given the same triggered ability twice has two
/// instances, and each triggers (two Snake Umbras on one creature draw two
/// cards). So has one given the same activated ability twice, which counts
/// only if its uses are limited ("Activate only once each turn.": each
/// instance may be, `GameState::uses_spent`) or if it asks for another
/// activated ability, which each instance is for the other (two Tazris,
/// Stalwart Survivor). Toxic adds up (CR 702.164b),
/// absorb applies once for each (CR 702.64b), and so do "This creature gets
/// +1/+1 as long as ..." and "Spells your opponents cast that target this
/// creature cost {2} more to cast". Other kinds gain nothing from a second
/// copy, and an ability that names its granter is told apart by granter
/// where it triggers.
fn granted_twice(state: &GameState, a: crate::card::AbilityId) -> bool {
    (match state.pool.ability(a) {
        AbilityDef::Triggered(_) | AbilityDef::Toxic(_) => true,
        AbilityDef::Activated(ab) => ab.uses_limited() || ab.counts_others(),
        AbilityDef::CostChange(cc) => cc.target.is_some(),
        AbilityDef::Replacement(r) => {
            matches!(r.replacement, crate::card::Replacement::PreventNext(_))
        }
        AbilityDef::Static(sa) => sa.parts.iter().any(adds_pt),
        _ => false,
    }) && !state.pool.ability_names_granter(a)
}

/// CR 113.2c: each further instance of an ability gives its bonus again
/// (`granted_twice`).
fn repeat_bonuses(
    parts: &mut SmallVec<[Modification; 2]>,
    of: &[Modification],
    abilities: &crate::card::AbilitySet,
    ability: AbilityId,
) {
    for _ in 1..abilities.iter().filter(|a| **a == ability).count() {
        parts.extend(of.iter().filter(|p| adds_pt(p)).cloned());
    }
}

/// Whether each instance of an ability with this part adds to the last.
fn adds_pt(part: &Modification) -> bool {
    matches!(
        part,
        Modification::ModifyPt { .. } | Modification::ModifyPtPer { .. }
    )
}

#[allow(clippy::too_many_lines)] // one arm per modification
fn apply_to(c: &mut Characteristics, part: &Modification, state: &GameState, id: ObjId) {
    match part {
        Modification::AddTypes(t) => c.types = c.types.union(*t),
        Modification::RemoveSubtype(s) => c.subtypes.retain(|x| x != s),
        // CR 205.1a, 205.3d: an object losing a card type loses the
        // subtypes that go with it ("is a colorless land ... and loses all
        // other card types": a creature loses its creature types, a land
        // made an artifact its land types) "for the entire time the
        // object's card type is removed": a later effect that gives the
        // type back gives them back, so they go once the layer is done.
        Modification::SetTypes(t) => c.types = *t,
        // "Purphoros isn't a creature": the same.
        Modification::RemoveTypes(t) => {
            use crate::card::TypeSet;
            c.types = TypeSet::of(c.types.iter().filter(|x| !t.contains(*x)));
        }
        Modification::AddSupertype(s) => c.supertypes = c.supertypes.with(*s),
        Modification::RemoveSupertype(s) => c.supertypes = c.supertypes.without(*s),
        Modification::SetName(n) => c.name = *n,
        Modification::AddLandType(color) => {
            let s = Subtype::basic(*color);
            if !c.subtypes.contains(&s) {
                c.subtypes.push(s);
            }
        }
        // CR 305.7: setting a land's subtype to a basic land type removes
        // its other land types too (Urza's Tower under Blood Moon is no
        // longer a Tower). A second basic type set in the same layer
        // replaces the first, as before.
        Modification::SetLandType(color) => {
            c.subtypes.retain(|s| !s.is_land_type());
            c.subtypes.push(Subtype::basic(*color));
        }
        Modification::AddSubtype(s) => {
            if !c.subtypes.contains(s) {
                c.subtypes.push(*s);
            }
        }
        // CR 205.1b: the new creature type replaces the old ones; a
        // changeling's every-type (CR 702.73a, applied earlier in layer 4)
        // goes too, though it keeps the keyword (its cards' rulings).
        Modification::SetCreatureType(s) => {
            // CR 205.1a: a new artifact type replaces the old ones likewise
            // ("is a Treasure artifact": an Equipment no longer is one).
            if s.card_type() == Some(crate::card::CardType::Artifact) {
                c.subtypes
                    .retain(|x| x.card_type() != Some(crate::card::CardType::Artifact));
            }
            c.subtypes.retain(|x| !x.is_creature_type());
            c.subtypes.push(*s);
            c.supertypes = c.supertypes.set_creature_types_set();
        }
        // "is every creature type": one entry stands for all of them.
        Modification::AllCreatureTypes => {
            c.subtypes.retain(|x| !x.is_creature_type());
            c.subtypes.push(Subtype::ALL_CREATURE_TYPES);
        }
        Modification::NoLandTypes => c.subtypes.retain(|s| !s.is_land_type()),
        Modification::NoCreatureTypes => {
            c.subtypes.retain(|x| !x.is_creature_type());
            c.supertypes = c.supertypes.set_creature_types_set();
        }
        // Control is not a characteristic; `GameState::sync_control`
        // applies layer 2 to `GameObject::controller`. A P/T-defining
        // ability needs the working characteristics of other objects;
        // `apply` handles it, and a dependency probe never reaches layer
        // 7a (it has no filter-relevant parts). "The chosen color" is
        // resolved against the source as the static ability goes live
        // (`gather_statics`).
        Modification::Control
        | Modification::CdaPt { .. }
        | Modification::ModifyPtPer { .. }
        | Modification::AddActivatedOf(_)
        | Modification::AddActivatedKindOf(..)
        | Modification::ChosenColor
        | Modification::AddChosenColor
        | Modification::ExiledKeywords(_)
        | Modification::ExiledCreatureKeywords(_)
        | Modification::LastExiledTypes(_)
        | Modification::LastExiledPt
        | Modification::GraveyardCreatureKeywords(_)
        | Modification::ProtectionFromChosen
        | Modification::ProtectionFromChosenParity(_)
        | Modification::ProtectionFromOtherNumbers(_)
        | Modification::ProtectionFromChosenType(_)
        | Modification::ProtectionFromChosenCreatures(_)
        | Modification::ProtectionFromExiledTypes(_)
        | Modification::ProtectionFromColorsYouControl
        | Modification::ChosenLandType
        | Modification::AddChosenType
        | Modification::SetChosenCreatureType
        // Off the battlefield only (`GameState::add_zone_types`).
        | Modification::OffBattlefieldToo
        | Modification::GraveyardOnly
        | Modification::EveryZoneToo => {}
        Modification::AddColors(cs) => c.colors = c.colors.union(*cs),
        Modification::SetColors(cs) | Modification::CdaColors(cs) => c.colors = *cs,
        Modification::AddKeywords(k) => {
            // CR 702.108b, 702.25b: a triggered keyword it has already
            // (prowess, flanking, exalted) is another instance, which
            // triggers separately: its ability once more.
            let again = c.keywords.intersection(*k).intersection(KeywordSet::TRIGGERED);
            if !again.is_empty() {
                for kw in again.iter() {
                    if let Some(a) = state.pool.keyword_trigger(kw) {
                        c.abilities.push(a);
                    }
                }
            }
            c.keywords = c.keywords.and_again(*k);
            if !KeywordSet::of([crate::card::Keyword::DoesntUntap]).contains_all(*k) {
                c.supertypes = c.supertypes.set_rules_only(false);
            }
        }
        Modification::AddAbility(a) => {
            c.supertypes = c.supertypes.set_rules_only(false);
            if granted_twice(state, *a) || !c.abilities.contains(a) {
                c.abilities.push(*a);
            }
            // A granted protection from a quality (CR 702.16): the keyword
            // `protected_from` checks before looking for it.
            if matches!(
                state.pool.ability(*a),
                crate::card::AbilityDef::Protection(_)
            ) {
                c.keywords = c.keywords.with(crate::card::Keyword::ProtectionFromFilter);
            }
            if matches!(
                state.pool.ability(*a),
                crate::card::AbilityDef::HexproofFrom(_) | crate::card::AbilityDef::Untargetable(_)
            ) {
                c.keywords = c.keywords.with(crate::card::Keyword::HexproofFromFilter);
            }
            if matches!(state.pool.ability(*a), crate::card::AbilityDef::Landwalk(_)) {
                c.keywords = c.keywords.with(crate::card::Keyword::LandwalkFilter);
            }
        }
        Modification::RemoveKeywords(k) | Modification::CantHaveKeywords(k) => {
            // Every instance of it (the extra ones are abilities).
            if k.intersects(KeywordSet::TRIGGERED) {
                c.abilities.retain(|a| {
                    !k.iter()
                        .any(|kw| state.pool.keyword_trigger(kw) == Some(*a))
                });
            }
            c.keywords = c.keywords.difference(*k);
            // CR 702.11e: losing hexproof loses "hexproof from" too.
            if k.contains(crate::card::Keyword::Hexproof)
                && c.keywords.contains(crate::card::Keyword::HexproofFromFilter)
            {
                lose_hexproof_from(c, state);
            }
        }
        Modification::RemoveShields => {
            use crate::card::{AbilityDef as A, Keyword as K};
            c.keywords = c.keywords.difference(KeywordSet::of([
                K::Hexproof,
                K::HexproofFromFilter,
                K::Shroud,
                K::Indestructible,
                K::ProtectionFromWhite,
                K::ProtectionFromBlue,
                K::ProtectionFromBlack,
                K::ProtectionFromRed,
                K::ProtectionFromGreen,
                K::ProtectionFromFilter,
                K::ProtectionFromColoredSpells,
                K::ProtectionFromSpellsAndCast,
            ]));
            c.abilities.retain(|a| match state.pool.ability(*a) {
                A::HexproofFrom(_) | A::Protection(_) => false,
                A::Triggered(t) => !crate::engine::is_ward_ability(t),
                _ => true,
            });
        }
        Modification::RemoveAllAbilities => {
            keep_changeling_types(c);
            c.keywords = crate::card::KeywordSet::NONE;
            c.abilities.clear();
            c.supertypes = c.supertypes.lose_land_mana().lose_printed();
        }
        // CR 605.1a-b: activated abilities that add mana with no target
        // (not loyalty abilities), and triggered mana abilities, stay.
        Modification::RemoveAllButManaAbilities => {
            use crate::card::AbilityDef as A;
            keep_changeling_types(c);
            c.supertypes = c.supertypes.lose_printed();
            c.keywords = crate::card::KeywordSet::NONE;
            c.abilities.retain(|a| match state.pool.ability(*a) {
                A::TapForMana(_)
                | A::ManaTrigger { .. }
                | A::SacForMana(_)
                | A::RestrictedMana { .. } => true,
                A::Activated(x) => x.is_mana_ability(),
                _ => false,
            });
        }
        Modification::SetPt { power, toughness } => {
            let mv = i32::try_from(state.mana_value(&state.objects[id])).unwrap_or(0);
            let v = |p: &PtValue, cur: i32| match p {
                PtValue::Fixed(n) => *n,
                PtValue::ManaValue => mv,
                PtValue::Counters(k) => {
                    i32::try_from(state.objects[id].counters(*k)).unwrap_or(i32::MAX)
                }
                PtValue::Unchanged => cur,
            };
            c.power = pt16(v(power, c.power()));
            c.toughness = pt16(v(toughness, c.toughness()));
        }
        Modification::ModifyPt { power, toughness } => {
            c.power = pt16(c.power() + power);
            c.toughness = pt16(c.toughness() + toughness);
        }
        Modification::SwitchPt => std::mem::swap(&mut c.power, &mut c.toughness),
    }
    let _ = id;
}

/// CR 702.11e: an object that loses hexproof loses its "hexproof from
/// [quality]" abilities. (`HexproofFromFilter` stands for `Untargetable`
/// too, "can't be the target of ...", which isn't hexproof and stays.)
#[cold]
fn lose_hexproof_from(c: &mut Characteristics, state: &GameState) {
    use crate::card::AbilityDef as A;
    c.abilities
        .retain(|a| !matches!(state.pool.ability(*a), A::HexproofFrom(_)));
    if !c
        .abilities
        .iter()
        .any(|a| matches!(state.pool.ability(*a), A::Untargetable(_)))
    {
        c.keywords = c
            .keywords
            .difference(KeywordSet::of([crate::card::Keyword::HexproofFromFilter]));
    }
}

/// The layer 6 effects permanents have from their own state, in timestamp
/// order among the others (CR 613.7), so that a later "loses
/// indestructible" takes the indestructible of a counter.
fn own_keywords(work: &Work<'_>, live: &mut Vec<Live>) {
    use crate::state::AltCast;
    let state = work.state;
    for id in &work.ids {
        let o = &state.objects[*id];
        if o.zone != Zone::Battlefield {
            continue;
        }
        let mut push_part = |timestamp: Timestamp, part: Modification, n: u32| {
            live.push(Live {
                origin: Origin::Own(*id),
                source: None,
                controller: None,
                timestamp,
                affected: Some(std::iter::once(*id).collect()),
                filter: None,
                parts: (0..n).map(|_| part.clone()).collect(),
                started: false,
                dead: false,
            });
        };
        // CR 702.99a: the trigger of each card encoded on it, from when
        // the card was encoded, the time it was exiled (CR 613.7).
        if !state.encoded.is_empty() {
            read_off_board();
            let trigger = state.pool.builtin(crate::card::Builtin::Cipher);
            for (card, _) in state.encoded.iter().filter(|(_, c)| c == id) {
                if let Some(o) = state.objects.get(*card) {
                    push_part(o.timestamp, Modification::AddAbility(trigger), 1);
                }
            }
        }
        let stamped = |k: crate::card::CounterKind| {
            state
                .counter_stamps
                .iter()
                .find(|(x, kind, _)| x == id && *kind == k)
                .map_or(o.timestamp, |s| s.2)
        };
        for (k, n) in &o.counters {
            if *n > 0
                && let Some(a) = state.pool.hexproof_from(*k)
            {
                push_part(stamped(*k), Modification::AddAbility(a), 1);
            }
        }
        let mut push = |timestamp: Timestamp, kw: crate::card::Keyword, n: u32| {
            push_part(
                timestamp,
                Modification::AddKeywords(KeywordSet::of([kw])),
                n,
            );
        };
        // CR 122.1b: a keyword counter. Each exalted counter is an instance
        // of exalted (CR 113.2c), which triggers separately.
        for (k, n) in &o.counters {
            if *n > 0
                && let Some(kw) = k.keyword()
            {
                let each = state.pool.keyword_trigger(kw).is_some();
                push(stamped(*k), kw, if each { *n } else { 1 });
            }
        }
        // CR 701.60c: a suspected creature has menace and "This creature
        // can't block", from when it became suspected (CR 613.7): one that
        // loses all abilities later loses them.
        if o.suspected() {
            let stamp = state
                .suspect_stamps
                .iter()
                .find(|(x, _)| x == id)
                .map_or(o.timestamp, |s| s.1);
            push(stamp, crate::card::Keyword::Menace, 1);
            push(stamp, crate::card::Keyword::CantBlock, 1);
        }
        // CR 702.62a: a creature cast by suspend gains haste; CR 702.136a:
        // so does one by riot.
        if o.riot_haste() || o.alt == AltCast::Suspend {
            push(o.timestamp, crate::card::Keyword::Haste, 1);
        }
        // CR 702.109a, 702.152a: a dashed or blitzed creature has haste by a
        // static ability of its own, which any effect removing all its
        // abilities removes, however old (CR 613.8a). One that has become a
        // copy of something else, or was turned face down, doesn't have
        // that ability (CR 707.2, 708.2a).
        let has_it = |d: crate::card::CardRef| {
            let d = state.pool.get(d);
            match o.alt {
                AltCast::Dash => d.dash.is_some(),
                AltCast::Blitz => d.blitz,
                _ => false,
            }
        };
        if matches!(o.alt, AltCast::Dash | AltCast::Blitz)
            && (has_it(o.def)
                // Under the top card of a merged permanent (CR 702.140e).
                || state.merged.iter().any(|m| {
                    m.perm == *id && m.top == o.def && m.defs.iter().any(|d| has_it(*d))
                }))
        {
            push(0, crate::card::Keyword::Haste, 1);
        }
    }
}

/// CR 613.4c: +1/+1 and -1/-1 counters apply in layer 7c.
fn apply_counters(work: &mut Work<'_>, layer: Layer) {
    if layer != Layer::L7cModifyPt {
        return;
    }
    let mut hone: SmallVec<[(ObjId, u32); 2]> = SmallVec::new();
    for (i, id) in work.ids.iter().enumerate() {
        let o = &work.state.objects[*id];
        if o.zone != Zone::Battlefield {
            continue;
        }
        // CR 613.4c: every power/toughness counter, +1/+1 and -1/-1 and
        // the rarer kinds alike.
        let (mut dp, mut dt) = (0i32, 0i32);
        for (k, n) in &o.counters {
            if let Some((p, t)) = k.pt() {
                let n = i32::try_from(*n).unwrap_or(i32::MAX / 4);
                dp = dp.saturating_add(p.saturating_mul(n));
                dt = dt.saturating_add(t.saturating_mul(n));
            } else if *k == crate::card::CounterKind::Hone
                && let Some(to) = o.attached_to
                // CR 122.1j: not one on an Aura or a Fortification.
                && work.chars[i].has_subtype(crate::card::Subtype::EQUIPMENT)
            {
                hone.push((to, *n));
            }
        }
        if dp == 0 && dt == 0 {
            continue;
        }
        let c = &mut work.chars[i];
        c.power = pt16(c.power() + dp);
        c.toughness = pt16(c.toughness() + dt);
    }
    // Hone counters (Dwalin, Weaponmaster): "Each hone counter on an
    // Equipment grants +1/+0 to equipped creature."
    for (to, n) in hone {
        if let Some(&i) = work.index.get(&to)
            && work.state.objects[to].zone == Zone::Battlefield
        {
            let c = &mut work.chars[i];
            c.power = pt16(c.power() + i32::try_from(n).unwrap_or(i32::MAX / 4));
        }
    }
}

/// A filter's "token" / "nontoken" for a static ability's condition (CR
/// 111.1): whether the object is a token is its own state, not a
/// characteristic.
fn is_token_ok(state: &GameState, filter: &crate::card::ObjFilter, id: ObjId) -> bool {
    filter
        .status
        .token
        .is_none_or(|t| (state.objects[id].kind == crate::state::ObjKind::Token) == t)
}
