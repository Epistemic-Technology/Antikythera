//! Object and zone primitives: creation, zone changes (CR 400.7), drawing,
//! tapping, life, damage, destruction. Events that can be replaced (zone
//! changes, damage, life gain, draws, counters) go through `propose`, which
//! runs stage 1 of the pipeline (`replace`) and then performs what is left.

use rand::seq::SliceRandom;
use smallvec::SmallVec;

use super::replace::{Enter, Proposed};
use crate::card::CounterKind;
use crate::card::{AbilityId, CardRef, DefFlags, Keyword, TurnEvent};
use crate::event::Event;
use crate::ids::{ObjId, PlayerId};
use crate::state::{
    Affected, AltCast, CastInfo, Chosen, GameObject, GameState, LastKnown, ObjKind, Target, Zone,
};

/// The kinds of counters a player can have here (CR 122.1).
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub(in crate::engine) enum PlayerCounter {
    Poison,
    Energy,
    Rad,
}

impl PlayerCounter {
    /// "poison counter", as a label for choosing it.
    pub const fn label(self) -> &'static str {
        match self {
            PlayerCounter::Poison => "poison counter",
            PlayerCounter::Energy => "energy counter",
            PlayerCounter::Rad => "rad counter",
        }
    }
}

impl GameState {
    // ----- the event pipeline ------------------------------------------------------

    /// Stage 2 of the pipeline: make an event happen (see `propose`). For
    /// zone changes, the new object's id.
    pub(super) fn perform(&mut self, ev: Proposed) -> Option<ObjId> {
        match ev {
            Proposed::Damage {
                source,
                target,
                amount,
                combat,
            } => {
                self.deal_damage_now(source, target, amount, combat);
                None
            }
            Proposed::GainLife { player, amount } => {
                self.life_result(player, i32::try_from(amount).unwrap_or(i32::MAX), false);
                None
            }
            Proposed::LoseLife {
                player,
                amount,
                floor,
            } => {
                self.life_result(player, -i32::try_from(amount).unwrap_or(i32::MAX), floor);
                None
            }
            Proposed::Draw { player } => self.draw_now(player),
            Proposed::ZoneChange {
                obj,
                to,
                to_top,
                controller,
                mut enter,
            } => {
                // "Creature cards in graveyards and libraries can't enter
                // the battlefield." (Grafdigger's Cage): it stays put.
                if to == Zone::Battlefield
                    && self.player_static_sources > 0
                    && self.enter_banned(obj)
                {
                    return None;
                }
                // CR 111.8: a token that has left the battlefield stays
                // where it is until it ceases to exist.
                if self.objects.get(obj).is_some_and(|o| {
                    o.kind == ObjKind::Token
                        && matches!(
                            o.zone,
                            Zone::Exile | Zone::Graveyard | Zone::Hand | Zone::Library
                        )
                }) {
                    return None;
                }
                // "Lands you control enter untapped." (Spelunking): over
                // an instruction to put it onto the battlefield tapped;
                // with a replacement that taps it (its own "enters
                // tapped"), the player orders the two (CR 616.1; its
                // ruling), untapped the first option.
                if enter.tapped
                    && to == Zone::Battlefield
                    && self.replacement_sources > 0
                    && let Some(def) = self.enters_untapped(obj, controller)
                    && (!enter.tapped_replaced
                        || self.choose_mid(
                            controller,
                            crate::decision::DecisionKind::YouMay { def },
                            vec![
                                crate::decision::Choice::Accept,
                                crate::decision::Choice::Decline,
                            ],
                        ) == 0)
                {
                    enter.tapped = false;
                }
                Some(self.move_object_now(obj, to, to_top, controller, enter))
            }
            Proposed::AddCounters { obj, kind, n } => {
                self.add_counters_now(obj, kind, n);
                None
            }
            Proposed::Destroy { obj, by_rule, .. } => {
                self.destroy_now(obj, by_rule);
                None
            }
        }
    }

    // ----- objects and zones -------------------------------------------------

    /// A card whose static abilities work from a graveyard (CR 113.6b) is
    /// put into one (`enters`) or leaves it. "As long as this card is in
    /// your graveyard, lands you control have '{T}: Add {G} or {W}.'"
    /// (Riftstone Portal): such a grant gates the same slow paths a
    /// permanent's does.
    fn count_graveyard_static(&mut self, def: CardRef, enters: bool) {
        let flags = self.pool.get(def).flags();
        let abilities = u32::from(flags.grants_abilities());
        let triggers = u32::from(flags.grants_triggers());
        if enters {
            self.graveyard_static_cards += 1;
            self.grant_sources += abilities;
            self.trigger_grant_sources += triggers;
        } else {
            self.graveyard_static_cards = self.graveyard_static_cards.saturating_sub(1);
            self.grant_sources = self.grant_sources.saturating_sub(abilities);
            self.trigger_grant_sources = self.trigger_grant_sources.saturating_sub(triggers);
        }
        self.cbump();
    }

    #[allow(clippy::too_many_lines)] // one count after another
    pub(super) fn new_object(&mut self, def: CardRef, owner: PlayerId, zone: Zone) -> ObjId {
        let timestamp = self.tick();
        if zone == Zone::Graveyard && self.pool.get(def).graveyard_active() {
            self.player_mut(owner).flashback_in_graveyard += 1;
        }
        if zone == Zone::Exile && self.pool.get(def).exile_cast {
            self.player_mut(owner).exile_cast_cards += 1;
        }
        if zone == Zone::Graveyard && self.pool.get(def).flags().has_graveyard_trigger() {
            self.graveyard_trigger_cards += 1;
        }
        if zone == Zone::Graveyard && self.pool.get(def).graveyard_statics {
            self.count_graveyard_static(def, true);
        }
        if zone == Zone::Exile && self.pool.get(def).exile_works {
            self.exile_works_cards += 1;
        }
        // A card with dredge anywhere in the game: one effect can put it
        // into a graveyard and then draw ("Discard your hand, then draw
        // two cards", Dangerous Wager with Shenanigans in hand), and the
        // draw then asks (CR 702.52a) with no action in between.
        // "Land cards in your graveyard have dredge 2." (The Necrobloom):
        // counted the same way.
        // So does a card that lets a player reveal what they draw.
        if self.pool.get(def).dredge > 0
            || self.pool.get(def).land_dredge > 0
            || self.pool.get(def).may_reveal_draw
        {
            self.dredge_cards += 1;
        }
        self.grave_order_cards += u32::from(self.pool.get(def).grave_order.is_some());
        if self.pool.get(def).pick_cost {
            self.pick_cost_cards += 1;
        }
        // Per game, not per pool: a flag on the pool made every game
        // snapshot at each attack and plan hand abilities at each payment.
        if self.pool.attack_costs || self.pool.attack_options || self.pool.hand_mana {
            let (mut attack, mut option, mut hand) = (0, 0, 0);
            for a in &self.pool.get(def).abilities {
                match a {
                    crate::card::AbilityDef::AttackCost(_) => attack += 1,
                    crate::card::AbilityDef::AttackOption(_) => option += 1,
                    crate::card::AbilityDef::Activated(ab)
                        if ab.from_hand && ab.cost.exile_hand && ab.is_mana_ability() =>
                    {
                        hand += 1;
                    }
                    _ => {}
                }
            }
            self.attack_cost_cards += attack;
            self.attack_option_cards += option;
            self.hand_mana_cards += hand;
        }
        // Per game, not per pool: what `may_need_mid_decision` looks over the
        // battlefield for.
        if self.pool.transforms_ask && !self.as_transforms_cards {
            let d = self.pool.get(def);
            self.as_transforms_cards = d.asks_as_it_transforms()
                || d.faces
                    .iter()
                    .any(|f| self.pool.get(*f).asks_as_it_transforms());
        }
        if !self.altars && self.pool.get(def).flags().has_mana_ability() {
            self.altars = self.pool.get(def).ability_ids.iter().any(|a| {
                matches!(self.pool.ability(*a), crate::card::AbilityDef::Activated(ab)
                    if ab.cost.sacrifices_chosen() && ab.is_mana_ability())
            });
        }
        if !self.enter_as_host_cards && self.pool.get(def).flags().has_replacements() {
            self.enter_as_host_cards = self.pool.get(def).abilities.iter().any(|a| {
                matches!(a, crate::card::AbilityDef::Replacement(r)
                    if r.replacement == crate::card::Replacement::EnterAsCopy { attached: true })
            });
        }
        // A Saga with read ahead chooses its chapter as it enters (CR
        // 702.155b), however it gets there.
        // So does an Aura put onto the battlefield other than by resolving
        // (CR 303.4f): a token copy of a Role (Replicator copying a Cursed
        // Role) or an Aura card returned is attached to what its
        // controller chooses. Only whether the count is zero matters.
        // Its other face may be the one that enters (craft, "return it
        // transformed").
        self.legends |= self.may_be_legendary(def);
        let chooses = |d: &crate::card::CardDef| d.flags().has_enters_choice() || d.read_ahead;
        let d = self.pool.get(def);
        if chooses(d)
            || d.faces.iter().any(|f| chooses(self.pool.get(*f)))
            || (self.enters_choice_cards == 0 && self.pool.get(def).enchant().is_some())
        {
            self.enters_choice_cards += 1;
        }
        if self.pool.get(def).abilities.iter().any(|a| {
            matches!(a, crate::card::AbilityDef::Replacement(r)
                if matches!(r.replaces, crate::card::Replaces::ThisToGraveyard))
        }) || self.pool.get(def).opponent_discard_enters
        {
            self.own_graveyard_replacers += 1;
        }
        if self.pool.get(def).opponent_discard_top {
            self.discard_top_cards += 1;
        }
        // Grist, the Hunger Tide: a creature card off the battlefield.
        if self.pool.get(def).off_battlefield.is_some() {
            self.off_battlefield_cards += 1;
        }
        // A copy of a card made in exile to be cast (CR 707.12) is counted
        // there ("cards you own in exile", Crackling Drake) until it is
        // cast or ceases to exist (`remove_from_game`). A card brought
        // from outside the game into a library or a hand (a wish) changes
        // what a static counting those reads.
        if (zone == Zone::Exile && self.exile_static_sources > 0)
            || (zone == Zone::Library && self.library_static_sources > 0)
            || (zone == Zone::Hand && self.turn_static_sources > 0)
        {
            self.cbump();
        }
        self.objects.insert(GameObject {
            def,
            card: def,
            except: None,
            cast: CastInfo::default(),
            kind: ObjKind::Card,
            owner,
            controller: owner,
            zone,
            tapped: false,
            damage: 0,
            deathtouch_damage: false,
            controlled_since_turn_start: false,
            marks: 0,
            chosen: Chosen::None,
            alt: AltCast::None,
            timestamp,
            targets: SmallVec::new(),
            counters: SmallVec::new(),
            attached_to: None,
            ability: None,
            revealed: 0,
            sized: crate::state::TokenSize::PRINTED,
        })
    }

    /// The effects that changed the color of the permanent spell `spell`
    /// now apply to `new`, the permanent it became (CR 400.7a) or merged
    /// with (CR 702.140f).
    #[cold]
    pub(super) fn apply_spell_colors(&mut self, spell: ObjId, new: ObjId) {
        let mut i = 0;
        while i < self.spell_colors.len() {
            if self.spell_colors[i].spell != spell {
                i += 1;
                continue;
            }
            let s = self.spell_colors.remove(i);
            self.effects.push(crate::state::ContinuousEffect {
                source: Some(s.source),
                controller: s.controller,
                timestamp: s.timestamp,
                duration: s.duration,
                affected: Affected::Objects(smallvec::smallvec![new]),
                parts: smallvec::smallvec![crate::card::Modification::SetColors(s.colors)],
            });
            self.cbump();
        }
    }

    /// CR 730.3: the cards of a merged permanent that went to a library
    /// or graveyard together (`top`, its top card, and `siblings`), or
    /// those `order_bottomed` gives, in the order their owner chooses:
    /// asked from the top down while two or more are left, the order they
    /// arrived in the first option.
    #[cold]
    #[inline(never)]
    fn order_merged_cards(&mut self, top: ObjId, siblings: &[ObjId]) {
        let Some((zone, owner)) = self.objects.get(top).map(|o| (o.zone, o.owner)) else {
            return;
        };
        if !matches!(zone, Zone::Library | Zone::Graveyard) {
            return;
        }
        let ps = self.player(owner);
        let list: &[ObjId] = if zone == Zone::Library {
            &ps.library
        } else {
            &ps.graveyard
        };
        // Their places in the zone, top (the end of the list) first.
        let mut places: SmallVec<[usize; 4]> = std::iter::once(top)
            .chain(siblings.iter().copied())
            .filter_map(|c| list.iter().position(|x| *x == c))
            .collect();
        if places.len() < 2 {
            return;
        }
        places.sort_unstable_by(|a, b| b.cmp(a));
        let mut left: Vec<ObjId> = places.iter().map(|i| list[*i]).collect();
        let mut order: SmallVec<[ObjId; 4]> = SmallVec::new();
        while left.len() > 1 {
            let options: Vec<crate::decision::Choice> = left
                .iter()
                .map(|c| crate::decision::Choice::Discard {
                    card: *c,
                    def: self.objects[*c].def,
                })
                .collect();
            let k = self.choose_mid(owner, crate::decision::DecisionKind::ChooseCard, options);
            order.push(left.remove(k.min(left.len() - 1)));
        }
        order.extend(left);
        let list = self.player_mut(owner).zone_mut(zone);
        for (i, c) in places.iter().zip(&order) {
            list[*i] = *c;
        }
        // Which is where, only their owner knows (CR 401.4).
        if zone == Zone::Library {
            self.known_only_to(owner, &order);
        }
        self.cbump();
    }

    /// The cards Wheel of Sun and Moon put on the bottom of a library at
    /// the same time (its ruling): their owner orders them. Settled as the
    /// instruction or the pass of state-based actions that moved them ends.
    #[cold]
    #[inline(never)]
    pub(super) fn order_bottomed(&mut self) {
        let mut cards = std::mem::take(&mut self.bottomed);
        cards.retain(|c| {
            self.objects
                .get(*c)
                .is_some_and(|o| o.zone == Zone::Library)
        });
        while let Some(owner) = cards.first().map(|c| self.objects[*c].owner) {
            let (mine, rest): (Vec<ObjId>, Vec<ObjId>) = cards
                .into_iter()
                .partition(|c| self.objects[*c].owner == owner);
            if !self.interchangeable(&mine) {
                self.order_merged_cards(mine[0], &mine[1..]);
            }
            cards = rest;
        }
    }

    /// CR 404.3: cards put into one graveyard at the same time, in the
    /// order their owner chooses. Asked only where a card there cares: one
    /// among them counting creature cards above it (Nether Shadow), or one
    /// just under them looking at the card directly above it (Krovikan
    /// Horror). Settled as `order_bottomed` is.
    #[cold]
    #[inline(never)]
    pub(super) fn order_graved(&mut self) {
        let mut cards = std::mem::take(&mut self.graved);
        cards.retain(|c| self.is_in(*c, Zone::Graveyard));
        while let Some(owner) = cards.first().map(|c| self.objects[*c].owner) {
            let (mine, rest): (Vec<ObjId>, Vec<ObjId>) = cards
                .into_iter()
                .partition(|c| self.objects[*c].owner == owner);
            cards = rest;
            if mine.len() < 2 || self.interchangeable(&mine) {
                continue;
            }
            let above = |c: &ObjId| self.pool.get(self.objects[*c].def).grave_order;
            let grave = &self.player(owner).graveyard;
            let under = grave
                .iter()
                .position(|c| mine.contains(c))
                .and_then(|i| grave.get(i.checked_sub(1)?));
            if mine.iter().any(|c| above(c).is_some()) || under.and_then(above) == Some(0) {
                self.order_merged_cards(mine[0], &mine[1..]);
            }
        }
    }

    /// CR 613.7m: permanents one player controls that entered at once
    /// (`events`) have their timestamps in the order that player chooses.
    /// Asked, the oldest first, only for those whose static abilities
    /// override one another (Magus of the Moon and Harbinger of the Seas
    /// returned by one Living Death); the order they were put there in is
    /// the first option. The players' own come in turn order already.
    #[cold]
    #[inline(never)]
    pub(crate) fn order_entered(&mut self, events: &[Event]) {
        // Where no question was foreseen the order stands
        // (`GameState::may_need_mid_decision`: something that returns with
        // nothing on the stack).
        if !self.mid.armed {
            return;
        }
        let entered: SmallVec<[ObjId; 8]> = events
            .iter()
            .filter_map(|e| match e {
                Event::ZoneChange { new, .. } => Some(*new),
                _ => None,
            })
            .filter(|id| self.is_in(*id, Zone::Battlefield))
            .collect();
        for p in 0..self.num_players() {
            let player = PlayerId(u8::try_from(p).unwrap_or(0));
            let mut left: Vec<ObjId> = entered
                .iter()
                .copied()
                .filter(|id| self.objects[*id].controller == player)
                .filter(|id| {
                    entered
                        .iter()
                        .any(|y| self.objects[*y].controller == player && self.overrides(*id, *y))
                })
                .collect();
            if left.len() < 2 {
                continue;
            }
            // The timestamps they have, oldest first, to be given out again.
            left.sort_by_key(|id| self.effect_timestamp(*id));
            let stamps: SmallVec<[(crate::ids::Timestamp, crate::ids::Timestamp); 4]> = left
                .iter()
                .map(|id| (self.objects[*id].timestamp, self.effect_timestamp(*id)))
                .collect();
            let mut order: SmallVec<[ObjId; 4]> = SmallVec::new();
            while left
                .iter()
                .any(|id| left.iter().any(|x| self.overrides(*id, *x)))
            {
                let options: Vec<crate::decision::Choice> = left
                    .iter()
                    .map(|id| crate::decision::Choice::Discard {
                        card: *id,
                        def: self.objects[*id].def,
                    })
                    .collect();
                let k = self.choose_mid(player, crate::decision::DecisionKind::ChooseCard, options);
                order.push(left.remove(k.min(left.len() - 1)));
            }
            order.extend(left);
            for (id, (own, effect)) in order.iter().zip(stamps) {
                self.objects[*id].timestamp = own;
                self.attached_at.retain(|(o, _)| o != id);
                if effect != own {
                    self.set_effect_timestamp(*id, effect);
                }
            }
        }
        self.cbump();
    }

    /// Whether the static abilities of the permanents `a` and `b` give
    /// another result in the other timestamp order: one sets or removes
    /// what the other changes, on objects both may apply to.
    fn overrides(&self, a: ObjId, b: ObjId) -> bool {
        use crate::card::{AbilityDef, Relation, StaticAbility};
        fn statics(d: &crate::card::CardDef) -> impl Iterator<Item = &StaticAbility> {
            d.abilities.iter().filter_map(|x| match x {
                AbilityDef::Static(sa) => Some(sa),
                _ => None,
            })
        }
        if a == b {
            return false;
        }
        // The one object a static ability applies to, if it is one.
        let only = |id: ObjId, sa: &StaticAbility| {
            if sa.affected.enchanted {
                Some(self.objects[id].attached_to)
            } else {
                (sa.affected.relation == Relation::This).then_some(Some(id))
            }
        };
        statics(self.pool.get(self.objects[a].def)).any(|mine| {
            statics(self.pool.get(self.objects[b].def)).any(|other| {
                let apart = match (only(a, mine), only(b, other)) {
                    (Some(one), Some(two)) => one != two,
                    _ => false,
                };
                !apart
                    && mine
                        .parts
                        .iter()
                        .any(|part| other.parts.iter().any(|p| part.order_matters(p)))
            })
        })
    }

    pub(super) fn remove_from_zone_list(&mut self, id: ObjId) {
        let obj = &self.objects[id];
        let (zone, owner) = (obj.zone, obj.owner);
        let list: &mut Vec<ObjId> = match zone {
            Zone::Battlefield => &mut self.battlefield,
            Zone::Stack => &mut self.stack,
            Zone::Command => return,
            Zone::PhasedOut => {
                self.phased_out.retain(|p| p.id != id);
                return;
            }
            z => self.player_mut(owner).zone_mut(z),
        };
        if let Some(i) = list.iter().position(|x| *x == id) {
            list.remove(i);
        }
    }

    /// Move an object to another zone, subject to replacement effects
    /// ("exile it instead", "enters tapped"). It becomes a new object with a
    /// new id (CR 400.7); the old id is remembered in `lki`. `to_top` places
    /// it on top of a library or stack; otherwise at the bottom. A permanent
    /// entering this way is controlled by its owner.
    pub(super) fn move_object(&mut self, id: ObjId, to: Zone, to_top: bool) -> ObjId {
        // CR 400.7, 101.3: what has moved already is another object, which
        // this instruction doesn't find (a card revealed from the library
        // that Ashiok, Wicked Manipulator exiled for the life paid as
        // another of them entered).
        let Some(o) = self.objects.get(id) else {
            return id;
        };
        let controller = o.owner;
        // CR 702.34a: a spell cast with flashback is exiled "instead of
        // putting it anywhere else any time it would leave the stack": into
        // a library (Commit) or a hand as much as a graveyard.
        let off_stack = o.zone == Zone::Stack && to != Zone::Battlefield;
        let to = if off_stack && self.flashback_exiles(id, o) {
            Zone::Exile
        } else {
            to
        };
        // CR 704.5e, 707.10a: a copy of a spell ceases to exist off the
        // stack; `id` then names nothing.
        if off_stack && o.cast.copy() {
            self.remove_from_game(id);
            return id;
        }
        let returned = to == Zone::Hand && o.zone == Zone::Battlefield;
        let new = self
            .propose(Proposed::ZoneChange {
                obj: id,
                to,
                to_top,
                controller,
                enter: Enter::default(),
            })
            .unwrap_or(id);
        // "If you return four or more nontoken permanents you control this
        // way": wherever a replacement effect sent it.
        if returned
            && let Some(log) = &mut self.this_way
            && let Some(m) = log.moved.iter_mut().rev().find(|m| m.old == id)
        {
            m.returned = true;
        }
        new
    }

    /// Put a permanent onto the battlefield under `controller`'s control
    /// (a resolving permanent spell, CR 608.3), subject to replacement
    /// effects.
    pub(super) fn put_onto_battlefield(&mut self, id: ObjId, controller: PlayerId) -> ObjId {
        self.put_onto_battlefield_with(id, controller, Enter::default())
    }

    /// `put_onto_battlefield` with how the effect says it enters ("with a
    /// +1/+1 counter on it"), before replacement effects.
    pub(super) fn put_onto_battlefield_with(
        &mut self,
        id: ObjId,
        controller: PlayerId,
        enter: Enter,
    ) -> ObjId {
        self.put_onto_battlefield_judged(id, controller, enter, None)
    }

    /// "If its mana cost contains {X}, it enters with ..." (The First
    /// Tyrannic War): with `n` counters if what `id` enters as, a copy of
    /// another permanent perhaps, has {X} in its mana cost (its ruling).
    pub(super) fn put_onto_battlefield_if_x(
        &mut self,
        id: ObjId,
        controller: PlayerId,
        kind: CounterKind,
        n: u32,
    ) -> ObjId {
        self.put_onto_battlefield_judged(id, controller, Enter::default(), Some((kind, n)))
    }

    fn has_x_in_cost(&self, id: ObjId) -> bool {
        self.objects
            .get(id)
            .is_some_and(|o| self.pool.get(o.def).mana_cost.has_x())
    }

    /// `put_onto_battlefield_with`, and with the counters `if_x` if the mana
    /// cost it has once any copy is chosen contains {X}.
    fn put_onto_battlefield_judged(
        &mut self,
        id: ObjId,
        controller: PlayerId,
        mut enter: Enter,
        if_x: Option<(CounterKind, u32)>,
    ) -> ObjId {
        // CR 303.4f: an Aura put onto the battlefield without being cast
        // is attached to an object its controller chooses that it could
        // enchant; with none it stays where it is (CR 303.4g). An effect
        // that attaches it itself says so (`aura_hosted`).
        let hosted = std::mem::take(&mut self.aura_hosted);
        if !self.objects.contains_key(id) {
            return id;
        }
        // CR 304.4, 307.4: an instant or sorcery card can't enter the
        // battlefield; it stays where it is. (Face down it has no such
        // type, and a spell on the stack resolves by its own rules.)
        if let Some(o) = self.objects.get(id)
            && o.kind == ObjKind::Card
            && !matches!(o.zone, Zone::Stack | Zone::Battlefield)
            && {
                let d = self.pool.get(o.def);
                d.types.contains(crate::card::CardType::Instant)
                    || d.types.contains(crate::card::CardType::Sorcery)
            }
        {
            return id;
        }
        self.give_enters_as(id);
        // The copy comes first: a card entering as a copy of an Aura
        // (Estrid's Invocation, returned from exile) is one here.
        let before = self
            .objects
            .get(id)
            .filter(|_| self.enters_choice_cards > 0)
            .map(|o| (o.def, o.except, o.sized));
        self.copy_before_entering(id, controller, &mut enter);
        let controller = self.settled_entering(id, controller, &mut enter);
        if let Some((kind, n)) = if_x.filter(|_| self.has_x_in_cost(id)) {
            enter = enter.add_counters(kind, n);
        }
        let mut host = match self.objects.get(id) {
            Some(o)
                if !hosted
                    // (A token is attached by what creates it.)
                    && o.kind != ObjKind::Token
                    && o.zone != Zone::Stack
                    && o.zone != Zone::Battlefield
                    && self.pool.get(o.def).enchant().is_some() =>
            {
                if let Ok(h) = self.aura_host_for(id, controller) {
                    h
                } else {
                    // It stays where it is, as the card it was.
                    if let Some((def, except, sized)) = before
                        && self.objects[id].def != def
                    {
                        let o = &mut self.objects[id];
                        o.def = def;
                        o.except = except;
                        o.sized = sized;
                        self.copy_counters.retain(|c| c.0 != id);
                        self.except_counters.retain(|c| c.0 != id);
                        self.copy_eot_pending.retain(|c| c.0 != id);
                        self.bump();
                    }
                    return id;
                }
            }
            _ => None,
        };
        // A permanent spell resolving as a copy of an Aura (Copy
        // Enchantment) has no target: its controller chooses what it
        // enchants as it enters, an object or a player.
        if !hosted
            && let Some(o) = self.objects.get(id)
            && o.zone == Zone::Stack
            && o.targets.is_empty()
            && self.pool.get(o.def).enchant().is_some()
        {
            match self.aura_host_for(id, controller) {
                Ok(Some(h)) => {
                    self.objects[id].targets.push(h);
                    host = Some(h);
                }
                Ok(None) => {}
                Err(()) => return self.unhosted_spell(id),
            }
        }
        let entering = self.entering.len();
        self.entering.push(id);
        if self.text_active {
            self.text_entering(id);
        }
        let new = self.put_onto_battlefield_inner(id, controller, enter);
        self.entering.truncate(entering);
        // One that stayed in its graveyard is again as the others there.
        if new == id {
            self.sync_text();
        }
        // CR 701.40f, 701.58f: a card that can't enter face down
        // (Grafdigger's Cage) stays where it is, unmodified.
        if new == id
            && let Some(o) = self.objects.get_mut(id)
            && o.kind == ObjKind::Card
            && !matches!(o.zone, Zone::Stack | Zone::Battlefield)
            && self.pool.is_face_down(o.def)
        {
            o.def = o.card;
            self.bump();
        }
        self.enchant_as_entered(new, host);
        new
    }

    /// The Aura `new`, just put onto the battlefield, is attached to
    /// `host`, the object or player chosen as it entered
    /// (`aura_host_among`; CR 303.4f), if both are there. Entering attached
    /// to an object is becoming attached to it, for "Whenever an Aura
    /// becomes attached to ..." (Siona, Captain of the Pyleas's ruling).
    pub(super) fn enchant_as_entered(&mut self, new: ObjId, host: Option<Target>) {
        if !self
            .objects
            .get(new)
            .is_some_and(|o| o.zone == Zone::Battlefield)
        {
            return;
        }
        match host {
            Some(Target::Object(h)) if self.objects.contains_key(h) => {
                self.objects[new].attached_to = Some(h);
                // Before the event: its triggers read characteristics.
                self.cbump();
                self.settle_linked_copies();
                self.emit(Event::Attached { obj: new, to: h });
            }
            // (`GameObject::attached_player`.)
            Some(p @ Target::Player(_)) => {
                self.objects[new].targets.clear();
                self.objects[new].targets.push(p);
                self.cbump();
            }
            _ => {}
        }
    }

    /// CR 303.4g: a permanent spell resolving as an Aura with nothing it
    /// could enchant is put into its owner's graveyard instead of entering
    /// (Copy Enchantment's ruling). The object it became.
    #[cold]
    #[inline(never)]
    fn unhosted_spell(&mut self, id: ObjId) -> ObjId {
        self.leave_stack(id);
        self.current_object(id).unwrap_or(id)
    }

    /// What `id` enters as a copy of, chosen before it is put onto the
    /// battlefield other than by resolving.
    fn copy_before_entering(&mut self, id: ObjId, controller: PlayerId, enter: &mut Enter) {
        // "You may have this land enter tapped as a copy of any land on
        // the battlefield" (Vesuva), a Clone put onto the battlefield or a
        // token copy of a Clone card: the copy is chosen before other
        // replacement effects apply (CR 614.12). A resolving spell chose
        // already (`choose_copy_on_resolving`).
        if self.enters_choice_cards > 0 && self.objects[id].zone != Zone::Stack {
            let face = self.entering_face(id);
            if self.pool.get(face).enters_as_copy().is_some()
                && self.choose_copy_on_entering(id, controller) == Some(true)
            {
                enter.tapped = true;
            }
        }
    }

    /// What was settled about `id` entering as it became a copy
    /// (`EnterNote::Under`, `EnterNote::Tapped`): under whose control.
    fn settled_entering(
        &mut self,
        id: ObjId,
        mut controller: PlayerId,
        enter: &mut Enter,
    ) -> PlayerId {
        use crate::state::EnterNote;
        if self.enter_notes.is_empty() {
            return controller;
        }
        self.enter_notes.retain(|(o, n)| match n {
            EnterNote::Under(p) if *o == id => {
                controller = *p;
                false
            }
            EnterNote::Tapped if *o == id => {
                enter.tapped = true;
                false
            }
            _ => true,
        });
        controller
    }

    fn put_onto_battlefield_inner(
        &mut self,
        id: ObjId,
        controller: PlayerId,
        mut enter: Enter,
    ) -> ObjId {
        // Dominion Saboteur: the copied permanent's counters
        // (`choose_copy_on_entering`); an entering permanent carries at
        // most fourteen kinds (`Enter::add_counters`).
        if !self.copy_counters.is_empty() {
            for (_, k, n) in self.copy_counters.iter().filter(|c| c.0 == id) {
                enter = enter.add_counters(*k, *n);
            }
            self.copy_counters.retain(|c| c.0 != id);
        }
        // Kept until it has entered: a copy effect that applies to the
        // event (Essence of the Wild) takes these away again (CR 707.9e).
        for (_, k, n) in self.except_counters.iter().filter(|c| c.0 == id) {
            enter = enter.add_counters(*k, *n);
        }
        // "The token enters with half that many +1/+1 counters on it"
        // (Ochre Jelly).
        if let Some((k, n)) = self.token_counters
            && n > 0
            && self.objects[id].kind == ObjKind::Token
        {
            enter = enter.add_counters(k, n);
        }
        let new = self.propose(Proposed::ZoneChange {
            obj: id,
            to: Zone::Battlefield,
            to_top: true,
            controller,
            enter,
        });
        self.except_counters.retain(|c| c.0 != id);
        new.unwrap_or(id)
    }

    /// Whether the card `id`, not on the battlefield, has daybound at night
    /// and won't have it once it enters under `controller` (CR 614.12:
    /// Humility).
    pub(super) fn daybound_lost(&self, id: ObjId, controller: PlayerId) -> bool {
        let o = &self.objects[id];
        self.desig.day_night == crate::state::DayNight::Night
            && o.zone != Zone::Battlefield
            && self.pool.get(o.def).marks.has(crate::card::Marks::DAYBOUND)
            && crate::layers::compute_entering(self, id, controller)
                .supertypes
                .printed_lost()
    }

    /// CR 702.145b: "If it is night and this permanent is represented by a
    /// double-faced card, it enters transformed." The definition a
    /// permanent of the card `card` enters as, on its own: whether another
    /// daybound permanent is there doesn't matter. Not one that won't have
    /// the ability there (`lost`, CR 614.12: Humility).
    pub(super) fn daybound_entering(&self, def: CardRef, card: CardRef, lost: bool) -> CardRef {
        if lost || self.desig.day_night != crate::state::DayNight::Night {
            return def;
        }
        let d = self.pool.get(def);
        if d.marks.has(crate::card::Marks::DAYBOUND)
            // A Clone isn't a double-faced card; a modal one is.
            && self.pool.is_double_faced(card)
            && d.layout == crate::card::Layout::Transform
            && let Some(back) = d.faces.first()
        {
            return *back;
        }
        def
    }

    /// Whether `id`, entering under `controller`, would have lost the
    /// abilities that have it enter with its own counters
    /// (`entering_counters`): loyalty, defense and lore counters come from
    /// intrinsic abilities (CR 306.5b, 310.4b, 714.3a-b), which go with the
    /// others under Humility or Dress Down (CR 614.12).
    #[cold]
    #[inline(never)]
    pub(super) fn own_counters_lost(&self, id: ObjId, controller: PlayerId) -> bool {
        crate::layers::entering_loses_printed(self, id, controller)
    }

    /// Whether a permanent of `def` enters with counters by its own rules
    /// (`entering_counters`): loyalty, defense, a Saga's lore counter,
    /// modular, graft, vanishing, fading.
    pub(super) fn enters_with_own_counters(&self, def: CardRef) -> bool {
        let d = self.pool.get(def);
        (d.types.contains(crate::card::CardType::Planeswalker) && (d.loyalty > 0 || d.loyalty_x))
            || (d.types.contains(crate::card::CardType::Battle) && d.defense > 0)
            || d.final_chapter > 0
            || d.modular + d.graft + d.vanishing + d.fading > 0
    }

    /// Whether a permanent of `def` enters with counters of `kind` by its
    /// own rules (`entering_counters`): what a replacement of one kind of
    /// counter (Hardened Scales, CR 122.6) applies to.
    pub(super) fn enters_with_own_counters_of(&self, def: CardRef, kind: CounterKind) -> bool {
        let d = self.pool.get(def);
        match kind {
            CounterKind::PlusOnePlusOne => d.modular + d.graft > 0,
            CounterKind::Loyalty => {
                d.types.contains(crate::card::CardType::Planeswalker)
                    && (d.loyalty > 0 || d.loyalty_x)
            }
            CounterKind::Defense => {
                d.types.contains(crate::card::CardType::Battle) && d.defense > 0
            }
            CounterKind::Lore => d.final_chapter > 0,
            CounterKind::Time => d.vanishing > 0,
            CounterKind::Fade => d.fading > 0,
            _ => false,
        }
    }

    /// Counters a permanent enters the battlefield with: those the event
    /// says ("with a +1/+1 counter"), and a planeswalker's printed loyalty
    /// (CR 306.5b), less two for each Phyrexian symbol paid with life
    /// (`life_symbols`) if it's compleated (CR 702.150a). `loyalty`: its
    /// loyalty when that isn't the number printed. Nothing off the
    /// battlefield.
    fn entering_counters(
        &self,
        def: CardRef,
        to: Zone,
        enter: Enter,
        life_symbols: u8,
        no_abilities: bool,
        loyalty: Option<u32>,
    ) -> SmallVec<[(CounterKind, u32); 2]> {
        let compleated_less = 2 * u32::from(life_symbols);
        let mut counters = SmallVec::new();
        // "exile it with a void counter on it" (Dauthi Voidwalker): the
        // counters an exile event gives (CR 122.1).
        if to == Zone::Exile {
            for (kind, n) in enter.all_counters() {
                if n > 0 {
                    counters.push((kind, n));
                }
            }
            return counters;
        }
        if to != Zone::Battlefield {
            return counters;
        }
        for (kind, n) in enter.all_counters() {
            if n == 0 {
                continue;
            }
            // (Tribute's beside others of the kind.)
            match counters.iter_mut().find(|(k, _)| *k == kind) {
                Some((_, m)) => *m += n,
                None => counters.push((kind, n)),
            }
        }
        // Its own rules' counters, apart from those the event gives. All of
        // them come from abilities, which it may enter without (Xu-Ifit;
        // Humility, `own_counters_lost`).
        if no_abilities {
            return counters;
        }
        let mut own: SmallVec<[(CounterKind, u32); 2]> = SmallVec::new();
        let mut add = |kind: CounterKind, n: u32| {
            if n == 0 {
                return;
            }
            match own.iter_mut().find(|(k, _)| *k == kind) {
                Some((_, m)) => *m += n,
                None => own.push((kind, n)),
            }
        };
        let d = self.pool.get(def);
        let loyalty = loyalty.unwrap_or(d.loyalty);
        if d.types.contains(crate::card::CardType::Planeswalker) && loyalty > 0 {
            // CR 702.150a: compleated, "that many loyalty counters minus
            // two for each of those mana symbols".
            // Taken off here unless it was ordered among other replacement
            // effects (`OwnScale::Compleated`).
            let ordered = enter
                .own_scales
                .iter()
                .flatten()
                .any(|s| s.scale == super::replace::OwnScale::Compleated);
            let less = if d.compleated && !ordered {
                compleated_less
            } else {
                0
            };
            add(CounterKind::Loyalty, loyalty.saturating_sub(less));
        }
        // CR 310.4b: a battle enters with its printed defense in defense
        // counters.
        if d.types.contains(crate::card::CardType::Battle) {
            add(CounterKind::Defense, d.defense);
        }
        // CR 714.3a: a Saga enters with a lore counter; with read ahead, with
        // the chosen number of them (CR 714.3b), all one effect's.
        if d.final_chapter > 0 {
            add(CounterKind::Lore, 1 + u32::from(enter.read_ahead));
        }
        // CR 702.43a, 702.58a: modular's and graft's counters; CR 702.63a:
        // vanishing's time counters; CR 702.32a: fading's fade counters.
        add(CounterKind::PlusOnePlusOne, d.modular + d.graft);
        add(CounterKind::Time, d.vanishing);
        add(CounterKind::Fade, d.fading);
        // Doubling Season, Hardened Scales and the like on the counters it
        // enters with by its own rules (CR 122.6): the event's were
        // replaced already. "Plus one" adds one to a kind once: not again
        // when the event gave that kind too as it was applied (one event
        // puts them all).
        for (kind, n) in &mut own {
            let bit = super::replace::own_kind_bit(*kind);
            for s in enter.own_scales.iter().flatten() {
                if s.kinds & bit == 0 {
                    continue;
                }
                match s.scale {
                    super::replace::OwnScale::Double => {
                        *n = n.saturating_mul(1 << s.times.min(16));
                    }
                    super::replace::OwnScale::PlusOne => *n = n.saturating_add(u32::from(s.times)),
                    super::replace::OwnScale::Halve => *n >>= s.times.min(31),
                    super::replace::OwnScale::Compleated => {
                        if *kind == CounterKind::Loyalty {
                            *n = n.saturating_sub(compleated_less);
                        }
                    }
                }
            }
            if enter.own_kind == Some(*kind) {
                *n = n.saturating_sub(enter.own_kind_less);
            }
        }
        // "Each planeswalker you control enters with an additional loyalty
        // counter on it" (Oath of Gideon): with those the event gives, not
        // a second entry of the same kind.
        for (kind, n) in own {
            if n == 0 {
                continue;
            }
            match counters.iter_mut().find(|(k, _)| *k == kind) {
                Some((_, m)) => *m += n,
                None => counters.push((kind, n)),
            }
        }
        counters
    }

    /// Whether `id` enters the battlefield with no abilities because the
    /// effect putting it there says so ("It's a Skeleton in addition to its
    /// other types and has no abilities", Xu-Ifit, Osteoharmonist).
    pub(super) fn entering_without_abilities(&self, id: ObjId) -> bool {
        self.this_way
            .as_ref()
            .is_some_and(|log| log.entering_as.contains(&id))
            && self.effects.iter().any(|e| {
                matches!(&e.affected, Affected::Objects(set) if set.contains(&id))
                    && removes_abilities(e)
            })
    }

    /// Whether `id`, entering the battlefield under `controller`, would
    /// lack its own "As this enters, choose ..." ability there (CR
    /// 614.12: judged as it would exist on the battlefield), as under
    /// Blood Sun's "All lands lose all abilities except mana abilities."
    #[cold]
    #[inline(never)]
    pub(super) fn entering_choice_lost(&self, id: ObjId, controller: PlayerId) -> bool {
        let c = crate::layers::compute_entering(self, id, controller);
        !c.abilities.iter().any(|a| {
            matches!(
                self.pool.ability(*a),
                crate::card::AbilityDef::AsEntersChoose(_)
            )
        })
    }

    /// Who knows a card in the hidden zone `to` as it gets there
    /// (`GameObject::revealed`): every player, from a public zone, where
    /// they all saw which card it was (CR 400.2; a face-down permanent or
    /// spell is revealed as it leaves, CR 708.9), into a hand or onto the
    /// top of a library. Of several one resolution puts on top, their
    /// owner doesn't reveal the order (CR 401.4), so only the owner knows
    /// each one's place. On the bottom of a library a single card's place
    /// is known to all; of several, which most effects put there in a
    /// random order, nobody is taken to know (who orders them is told by
    /// `put_on_bottom_in_order`).
    fn seen_moving(&mut self, old: &GameObject, to: Zone, to_top: bool, component: bool) -> u8 {
        let public = match old.zone {
            Zone::Battlefield | Zone::Graveyard | Zone::Stack => true,
            Zone::Exile => !old.exiled_face_down(),
            _ => false,
        };
        // CR 730.3, 712.21: a card of a merged or melded permanent, held
        // apart until now, comes from the battlefield.
        if !(public || component) || old.kind != crate::state::ObjKind::Card {
            return 0;
        }
        if to == Zone::Hand {
            return u8::MAX;
        }
        let owner = 1u8 << old.owner.index().min(7);
        let now = self
            .this_way
            .as_ref()
            .and_then(|w| w.resolving)
            .map(|r| (r, old.owner));
        if !to_top {
            if std::mem::replace(&mut self.put_on_bottom, now) == now && now.is_some() {
                if let Some(&under) = self.player(old.owner).library.first() {
                    self.objects[under].revealed = 0;
                }
                return 0;
            }
            return u8::MAX;
        }
        if std::mem::replace(&mut self.put_on_top, now) == now && now.is_some() {
            if let Some(&top) = self.player(old.owner).library.last() {
                self.objects[top].revealed &= owner;
            }
            return owner;
        }
        u8::MAX
    }

    /// Whether the permanent `id` has an ability that makes others trigger
    /// an additional time, or not at all (`AbilityDef::TriggerAgain`).
    fn changes_triggering(&self, id: ObjId) -> bool {
        self.player_static_sources > 0
            && self.flags_of(&self.objects[id]).has_player_static()
            && self.characteristics(id).is_some_and(|c| {
                c.abilities.iter().any(|a| {
                    matches!(
                        self.pool.ability(*a),
                        crate::card::AbilityDef::TriggerAgain { .. }
                    )
                })
            })
    }

    /// Whether the permanent `id` has lost its own "If this would be put
    /// into a graveyard from anywhere, exile it instead." (CR 613.1f:
    /// Frogify), judged for permanents leaving at once by the battlefield
    /// as it was before any left.
    #[cold]
    #[inline(never)]
    pub(super) fn graveyard_exile_lost(&self, id: ObjId) -> bool {
        match self.lookback.iter().flatten().find(|l| l.id == id) {
            Some(l) => l.graveyard_exile_lost,
            None => self.printed_abilities_lost(id),
        }
    }

    /// Whether the permanent `id` has gained "If this permanent would leave
    /// the battlefield, exile it instead of putting it anywhere else." and
    /// has it still (CR 613.1f), judged for permanents leaving at once as
    /// it was before any left.
    pub(super) fn gained_exile_on_leave(&self, id: ObjId) -> bool {
        self.effects.iter().any(|e| {
            matches!(&e.affected, Affected::Objects(set) if set.contains(&id))
                && e.parts.iter().any(|m| {
                    matches!(m, crate::card::Modification::AddKeywords(ks)
                        if ks.contains(Keyword::ExiledOnLeave))
                })
        }) && self
            .lookback
            .iter()
            .flatten()
            .find(|l| l.id == id)
            .map(|l| l.characteristics)
            .or_else(|| self.characteristics(id))
            .is_some_and(|c| c.has(Keyword::ExiledOnLeave))
    }

    /// The zone change itself (stage 2). A copy effect set on the object
    /// before it enters the battlefield (Clone, a token copy) carries over;
    /// leaving the battlefield, the object is its printed card again (CR
    /// 400.7, 707.?).
    #[allow(clippy::too_many_lines)]
    fn move_object_now(
        &mut self,
        id: ObjId,
        to: Zone,
        to_top: bool,
        controller: PlayerId,
        enter: Enter,
    ) -> ObjId {
        // "If this would be put into a graveyard from anywhere, exile it
        // instead." (a disturbed card's back face, CR 702.146).
        // CR 122.1h: a permanent with a finality counter on it that would
        // be put into a graveyard from the battlefield is exiled instead.
        // CR 702.84a: an unearthed permanent that would leave the
        // battlefield is exiled instead of put anywhere else.
        let to = if (to == Zone::Graveyard
            // A card under a merged permanent goes where that went (CR
            // 730.3d).
            && (!enter.component
                && self.has_graveyard_exile(&self.objects[id])
                && !self.graveyard_exile_lost(id)
                || (self.objects[id].zone == Zone::Battlefield
                    && self.objects[id].counters(CounterKind::Finality) > 0)))
            || (self.objects[id].zone == Zone::Battlefield
                && to != Zone::Battlefield
                && (self.objects[id].exile_on_leave() || self.gained_exile_on_leave(id)))
        {
            Zone::Exile
        } else {
            to
        };
        // CR 603.10a: a permanent leaving alone is looked back at too,
        // with the battlefield as it was, when a static may have granted a
        // triggered ability on a condition the leaving permanent met
        // (sacrificing the only Cleric to Relic Vial still drains), or when
        // it makes abilities trigger again or not at all itself ("If a
        // creature dying at the same time as Drivnod (including Drivnod
        // itself dying) ...", its ruling).
        let look = self.objects[id].zone == Zone::Battlefield
            && self.lookback.is_none()
            && (self.trigger_grant_sources > 0 || self.changes_triggering(id));
        if look {
            self.lookback = Some(self.snapshot_battlefield());
        }
        // One of several leaving at once last existed as it was before any
        // left (CR 608.2h, 603.10a): with what those moved first gave it.
        let characteristics = self
            .lookback
            .as_ref()
            .filter(|_| self.objects[id].zone == Zone::Battlefield)
            .and_then(|lb| lb.iter().find(|l| l.id == id))
            .map(|l| l.characteristics)
            .or_else(|| self.characteristics(id))
            .expect("moving an object that exists");
        // Read before anything changes, like its characteristics.
        let attached = if self.objects[id].zone == Zone::Battlefield {
            self.attached_as_it_leaves(id)
        } else {
            Vec::new()
        };
        // A spell cast this turn, as it last existed on the stack (CR
        // 608.2h): a type Leyline of Transformation gave it or took away
        // while it was there. Only then can it differ from the cast.
        if self.objects[id].zone == Zone::Stack
            && (self.zone_type_sources > 0 || !self.cast_as.is_empty())
        {
            self.note_cast_as(id, characteristics);
        }
        let characteristics_is_land = characteristics.is_land();
        let characteristics_is_artifact = characteristics
            .types
            .contains(crate::card::CardType::Artifact);
        // CR 614.12: an "As this enters, choose ..." the permanent won't
        // have (Blood Sun, Humility) asks nothing.
        let choice_lost = to == Zone::Battlefield
            && self.enters_choice_cards > 0
            && self.objects[id].zone != Zone::Battlefield
            && self
                .pool
                .get(self.objects[id].def)
                .flags()
                .has_enters_choice()
            && self.entering_choice_lost(id, controller);
        let daybound_lost = to == Zone::Battlefield && self.daybound_lost(id, controller);
        // So do the abilities that have it enter with counters.
        let counters_lost = to == Zone::Battlefield
            && self.objects[id].zone != Zone::Battlefield
            && self.enters_with_own_counters(self.objects[id].def)
            && self.own_counters_lost(id, controller);
        // CR 401.5: every player saw the revealed top card, and knows it in
        // the hand it goes to, or as the permanent it is face down.
        let hidden_entering =
            to == Zone::Battlefield && self.pool.is_face_down(self.objects[id].def);
        let shown = (to == Zone::Hand || hidden_entering)
            && self.top_play_sources > 0
            && self.objects[id].zone == Zone::Library
            && self.player(self.objects[id].owner).library.last() == Some(&id)
            && !self.top_is_hidden(self.objects[id].owner)
            && self.top_revealed(self.objects[id].owner);
        // "Players play with their hands revealed.": every player sees a card
        // that goes there, and knows it there once the hand is hidden again
        // (CR 701.20a; `note_shown_hands`).
        let shown = shown
            || (to == Zone::Hand
                && self.hands_may_be_revealed()
                && self.hands_revealed(self.objects[id].owner));
        // A spell's keywords from a static ability or an effect, too: a
        // countered spell with lifelink given so still has it for "that
        // spell deals damage" (Sorcerer Class's ruling, CR 608.2h).
        let mut last = characteristics;
        if self.objects[id].zone == Zone::Stack
            && ((self.pool.stack_grants && self.cost_change_sources > 0)
                || !self.spell_gains.is_empty())
        {
            last.keywords = last.keywords.union(self.stack_spell_keywords(id));
        }
        self.remove_from_zone_list(id);
        let old = self.objects.remove(id).expect("object exists");
        // From here the battlefield is without it: what is read before the
        // bump that ends the move (whether graveyards are bare,
        // `text_moved`) can't come from caches filled with it there.
        if old.zone == Zone::Battlefield {
            self.cbump();
        }
        if old.zone == Zone::Battlefield && self.pool.is_face_down(old.def) {
            self.face_down_count = self.face_down_count.saturating_sub(1);
        }
        if old.zone == Zone::Battlefield && to == Zone::Graveyard && characteristics.is_creature() {
            self.log_event(TurnEvent::Died, old.controller, 1);
            self.died_this_turn.push((
                id,
                old.controller,
                characteristics,
                old.kind == crate::state::ObjKind::Token,
            ));
        }
        // Revolt: under its controller's control as it left.
        if old.zone == Zone::Battlefield {
            self.log_event(TurnEvent::PermanentLeft, old.controller, 1);
            if characteristics.is_creature() {
                self.log_event(TurnEvent::CreatureLeft, old.controller, 1);
            }
            // Void (CR 702.185): "a nonland permanent left the battlefield
            // this turn".
            if !characteristics_is_land {
                self.log_event(TurnEvent::NonlandLeft, old.controller, 1);
            }
            if to == Zone::Graveyard {
                // By the graveyard's owner (CR 404.1: its owner's
                // graveyard): "if an enchantment was put into your
                // graveyard from the battlefield this turn".
                self.log_typed(TurnEvent::ToGraveyard, old.owner, characteristics.types);
                if characteristics_is_artifact {
                    self.log_event(TurnEvent::ArtifactToGraveyard, old.controller, 1);
                }
                if old.zone == Zone::Battlefield && old.counters(CounterKind::Oil) > 0 {
                    self.log_event(TurnEvent::OilToGraveyard, old.controller, 1);
                }
            }
            // "if a permanent was returned to your hand from the
            // battlefield this turn": by its owner.
            if to == Zone::Hand {
                self.log_event(TurnEvent::ReturnedToHand, old.owner, 1);
            }
        }
        // CR 700.11: its owner descended if a permanent card went to their
        // graveyard (a token is no card).
        if to == Zone::Graveyard && old.kind == crate::state::ObjKind::Card {
            let types = self.pool.get(old.card).types_elsewhere();
            if types.is_permanent_type() {
                self.log_event(TurnEvent::Descended, old.owner, 1);
            }
            // "if a creature card was put into your graveyard from anywhere
            // this turn".
            self.log_typed(TurnEvent::CardToGraveyard, old.owner, types);
            if types.contains(crate::card::CardType::Creature) {
                self.log_event(TurnEvent::CreatureCardToGraveyard, old.owner, 1);
            }
            if types.contains(crate::card::CardType::Land) {
                self.log_event(TurnEvent::LandCardToGraveyard, old.owner, 1);
            }
            if old.zone == Zone::Library {
                self.log_event(TurnEvent::LibraryToGraveyard, old.owner, 1);
            }
        }
        // "if one or more cards were put into exile this turn".
        if to == Zone::Exile && old.zone != Zone::Exile {
            if old.kind == crate::state::ObjKind::Card {
                self.log_event(TurnEvent::Exiled, old.owner, 1);
            }
            if old.zone == Zone::Battlefield && characteristics.is_creature() {
                self.log_event(TurnEvent::CreatureExiled, old.controller, 1);
            }
        }
        // "if one or more cards left your graveyard this turn".
        if old.zone == Zone::Graveyard {
            self.log_event(TurnEvent::LeftGraveyard, old.owner, 1);
        }
        let mut old_flags = self.flags_of(&old);
        if old.marks & crate::state::OBJ_MERGED != 0 {
            old_flags = old_flags.union(self.merged_flags(id));
        }
        let (attacking, blocking) = match &self.combat {
            Some(c) if old.zone == Zone::Battlefield => {
                (c.attackers.iter().any(|a| a.id == id), c.is_blocking(id))
            }
            _ => (false, false),
        };
        let stacked = old.zone == Zone::Stack;
        let host_left = old.zone == Zone::Battlefield
            && old.attached_to.is_some_and(|h| {
                self.objects
                    .get(h)
                    .is_none_or(|o| o.zone != Zone::Battlefield)
                    // Not one leaving at the same time.
                    && !self
                        .lookback
                        .as_ref()
                        .is_some_and(|lb| lb.iter().any(|l| l.id == h))
            });
        let mutations = if old.marks & crate::state::OBJ_MERGED == 0 {
            0
        } else {
            u8::try_from(self.times_mutated(id)).unwrap_or(u8::MAX)
        };
        self.lki.insert(
            id,
            LastKnown {
                object: old.clone(),
                characteristics: last,
                moved_to: None,
                attacking,
                blocking,
                attached,
                host_left,
                mutations,
                x: if old.zone == Zone::Stack {
                    self.x_of(id)
                } else {
                    0
                },
                spliced: stacked
                    .then(|| self.splices.iter().find(|s| s.spell == id))
                    .flatten()
                    .map(|s| Box::new(s.clone())),
                division: stacked
                    .then(|| self.divisions.iter().find(|(s, _)| *s == id))
                    .flatten()
                    .map(|d| d.1.clone()),
            },
        );
        // Locked-in effects stop applying to the object (CR 611.2c);
        // nothing else about them changes.
        // "If X is 6 or more, those permanents are 4/4 creatures in addition
        // to their other types." (Dance of the Manse): those effects go
        // with it, so it enters so (its ruling).
        let follow: Vec<crate::state::ContinuousEffect> = match &self.this_way {
            Some(log) if to == Zone::Battlefield && log.entering_as.contains(&id) => self
                .effects
                .iter()
                .filter(|e| matches!(&e.affected, Affected::Objects(set) if set.contains(&id)))
                .cloned()
                .collect(),
            _ => Vec::new(),
        };
        let mut effects_changed = false;
        for e in &mut self.effects {
            if let Affected::Objects(set) = &mut e.affected {
                let n = set.len();
                set.retain(|x| *x != id);
                effects_changed |= set.len() != n;
            }
        }
        if effects_changed {
            self.effects
                .retain(|e| !matches!(&e.affected, Affected::Objects(set) if set.is_empty()));
        }
        let timestamp = self.tick();
        let (def, except) = if to == Zone::Battlefield {
            // CR 709.5d: a Room that wasn't cast as a half enters with
            // neither door unlocked.
            match self.pool.get(old.def).doors.as_deref() {
                Some(d) if d.root == old.def => (d.none, old.except),
                // CR 712.13a's example: a copy enters with its own card's
                // back face up, still the copy.
                _ if self.is_copy(id) => {
                    if self.daybound_entering(old.def, old.card, daybound_lost) != old.def {
                        self.face_status_mut(id).back_up = true;
                    }
                    (old.def, old.except)
                }
                _ => (
                    self.daybound_entering(old.def, old.card, daybound_lost),
                    old.except,
                ),
            }
        } else {
            (old.card, None)
        };
        let def = self.text_moved(def, old.zone, to);
        // CR 601.2b: the Phyrexian symbols its caster paid with life, for
        // compleated (CR 702.150a); forgotten as the spell leaves the
        // stack.
        let life_symbols = if old.zone == Zone::Stack && !self.phyrexian_life.is_empty() {
            match self.phyrexian_life.iter().position(|(s, _)| *s == id) {
                Some(i) => self.phyrexian_life.swap_remove(i).1,
                None => 0,
            }
        } else {
            0
        };
        // CR 306.5b: a loyalty other than the printed number, in its place
        // before anything doubles the counters (CR 614.1c).
        let x_spent = if old.zone == Zone::Stack {
            self.x_of(id)
        } else {
            0
        };
        let set = self
            .excepts(except)
            .find_map(|e| self.pool.get(e).copy_except.as_ref()?.loyalty);
        let loyalty = if let Some(l) = set {
            // "except ... its starting loyalty is 1" (Jace, Mirror Mage).
            Some(l)
        } else if old.zone == Zone::Stack && self.any_except(except, |x| x.loyalty_x) {
            // "The copy ... has starting loyalty X." (Ob Nixilis, the
            // Adversary): the spell's X.
            Some(x_spent)
        } else if self.pool.get(def).loyalty_x {
            // "loyalty X" (Nissa, Steward of Elements; CR 107.3m): the
            // spell's X (0 if it wasn't cast).
            Some(x_spent)
        } else {
            None
        };
        let counters = self.entering_counters(
            def,
            to,
            enter,
            life_symbols,
            counters_lost || follow.iter().any(removes_abilities),
            loyalty,
        );
        self.shield_counters |= counters.iter().any(|(k, _)| *k == CounterKind::Shield);
        self.trigger_counters |= counters.iter().any(|(k, _)| k.triggers());
        // CR 614.12: "As this enters, choose ..." is chosen before it
        // enters, by the player it enters under.
        let early = self
            .entering_chosen
            .take_if(|(o, _)| *o == id)
            .map(|(_, c)| c);
        // A number noted by "as this enters, pay any amount of life" is no
        // `AsEntersChoose`: it is noted only by a permanent that has the
        // ability (Phyrexian Processor).
        let noted = matches!(early, Some(Chosen::NotedLife(_)));
        let chosen = if to == Zone::Battlefield && (noted || !choice_lost) {
            match early {
                Some(c) => c,
                // CR 702.174b: the opponent promised its gift.
                None if old.zone == Zone::Stack && old.chosen != Chosen::None => old.chosen,
                None => self
                    .pool
                    .get(def)
                    .enters_choice()
                    .map_or(Chosen::None, |k| self.choose_kind(controller, k, def)),
            }
        } else {
            Chosen::None
        };
        // CR 722.3a: "enters prepared", only a permanent with a prepare
        // spell.
        let prepared = enter.prepared && to == Zone::Battlefield && self.has_prepare_spell(def);
        if prepared {
            self.prepared_ever += 1;
        }
        let revealed = if shown {
            u8::MAX
        } else if matches!(to, Zone::Hand | Zone::Library) {
            self.seen_moving(&old, to, to_top, enter.component)
        } else if hidden_entering {
            // Who knew the card still does, face down.
            match old.zone {
                Zone::Library => old.revealed,
                Zone::Graveyard => u8::MAX,
                _ => 0,
            }
        } else {
            0
        };
        let new = self.objects.insert(GameObject {
            def,
            card: old.card,
            except,
            kind: old.kind,
            owner: old.owner,
            controller: if to == Zone::Battlefield {
                controller
            } else {
                old.owner
            },
            zone: to,
            tapped: enter.tapped && to == Zone::Battlefield,
            damage: 0,
            deathtouch_damage: false,
            controlled_since_turn_start: false,
            marks: if to == Zone::Battlefield {
                let mut m = crate::state::OBJ_ECHO_DUE;
                if enter.haste {
                    m |= crate::state::OBJ_RIOT_HASTE;
                }
                if prepared {
                    m |= crate::state::OBJ_PREPARED;
                }
                m
            } else {
                0
            },
            chosen,
            // CR 702.62a: a creature cast by suspend has haste.
            alt: if old.zone == Zone::Stack
                && to == Zone::Battlefield
                && matches!(
                    old.alt,
                    AltCast::Suspend
                        | AltCast::Escape
                        | AltCast::GrantedEscape
                        | AltCast::Dash
                        | AltCast::Sneak
                        | AltCast::WebSlinging
                        | AltCast::Impending
                        // "If that creature was cast for its warp cost"
                        // (Full Bore).
                        | AltCast::Warp
                ) {
                old.alt.kept()
            } else if old.zone == Zone::Stack
                && to == Zone::Battlefield
                && old.alt == AltCast::AltCost
                && self.pool.get(old.card).blitz
            {
                // CR 702.152a: cast for its blitz cost, whatever it enters
                // as a copy of.
                AltCast::Blitz
            } else if old.zone == Zone::Stack
                && to == Zone::Battlefield
                && old.alt == AltCast::AltCost
                && self.pool.get(def).prowl
            {
                // CR 702.76a: cast for its prowl cost.
                AltCast::Prowl
            } else if old.zone == Zone::Stack
                && to == Zone::Battlefield
                && matches!(old.alt, AltCast::AltCost | AltCast::Madness)
            {
                // "if its surge cost was paid", "if its madness cost was
                // paid" (`StaticCondition::AltPaid`).
                old.alt
            } else {
                AltCast::None
            },
            // CR 702.33c: a permanent spell's kicker was paid, so the
            // permanent was kicked.
            cast: if old.zone == Zone::Stack && to == Zone::Battlefield {
                old.cast.kept_by_permanent()
            } else if to == Zone::Battlefield
                && matches!(old.zone, Zone::Graveyard | Zone::Exile | Zone::Library)
            {
                // "if it entered from a graveyard" (Breathless Knight), "if
                // it entered from your library" (Fblthp, the Lost).
                let mut c = CastInfo::default();
                c.set_entered_from(old.zone);
                c
            } else if to == Zone::Graveyard && (old.zone == Zone::Battlefield || enter.component) {
                // "that was put there from the battlefield this turn".
                let mut c = CastInfo::default();
                c.set_entered_from(Zone::Battlefield);
                c
            } else if to == Zone::Graveyard && old.zone == Zone::Library {
                // "that were put there from your library this turn".
                let mut c = CastInfo::default();
                c.set_from_library(false);
                c
            } else {
                CastInfo::default()
            },
            timestamp,
            // CR 303.4f: an Aura spell with "Enchant player" enters attached
            // to the player it targets; a permanent's `targets` holds that
            // player (`GameObject::attached_player`).
            targets: if old.zone == Zone::Stack && to == Zone::Battlefield {
                match old.targets.first() {
                    Some(Target::Player(p)) if self.pool.get(def).enchant().is_some() => {
                        SmallVec::from_slice(&[Target::Player(*p)])
                    }
                    _ => SmallVec::new(),
                }
            } else {
                SmallVec::new()
            },
            counters,
            // CR 303.4f: an Aura spell enters attached to its target, so its
            // "When this Aura enters, if enchanted creature ..." sees what
            // it enchants (CR 603.4).
            attached_to: if old.zone == Zone::Stack && to == Zone::Battlefield {
                match old.targets.first() {
                    Some(Target::Object(t)) if self.pool.get(def).enchant().is_some() => Some(*t),
                    _ => None,
                }
            } else {
                None
            },
            ability: None,
            revealed,
            // Copiable values, kept onto the battlefield like `except`.
            sized: if to == Zone::Battlefield {
                old.sized
            } else {
                crate::state::TokenSize::PRINTED
            },
        });
        if prepared {
            self.note_prepared(new);
        }
        // CR 400.7a: an effect that changed the permanent spell's color
        // applies to the permanent too.
        if to == Zone::Battlefield && old.zone == Zone::Stack && !self.text_changes.is_empty() {
            self.text_follows(id, new);
        }
        if to == Zone::Battlefield && old.zone == Zone::Stack && !self.spell_colors.is_empty() {
            self.apply_spell_colors(id, new);
        }
        // An ability an effect gave the spell ("it gains \"When this creature
        // enters, ...\"", Cherished Hatchling) is the permanent's from the
        // moment it enters, so it sees its own entering (CR 400.7a, 603.6a).
        if to == Zone::Battlefield
            && old.zone == Zone::Stack
            && self.spell_grants.iter().any(|g| g.0 == id && g.5.is_some())
        {
            self.apply_spell_grants(id, new);
        }
        if !follow.is_empty() {
            for mut e in follow {
                e.affected = Affected::Objects(smallvec::smallvec![new]);
                // Later than its own static abilities (a crewed Vehicle
                // stays 1/1, Excava's ruling).
                e.timestamp = self.tick();
                self.effects.push(e);
            }
            self.cbump();
        }
        // "enters ... as a Mutant in addition to its other types" (Master
        // Biomancer, CR 614.1c): an effect from the moment it enters.
        if to == Zone::Battlefield
            && let Some(t) = enter.subtype
        {
            let timestamp = self.tick();
            self.effects.push(crate::state::ContinuousEffect {
                source: Some(new),
                controller,
                timestamp,
                duration: crate::state::Duration::Permanent,
                affected: Affected::Objects(smallvec::smallvec![new]),
                parts: smallvec::smallvec![crate::card::Modification::AddSubtype(t)],
            });
            self.cbump();
        }
        if let Some(l) = self.lki.get_mut(&id) {
            l.moved_to = Some(new);
        }
        // Put into a library by one of several moves at once, for a shuffle
        // another of them brings (`shuffle_library_around`).
        if to == Zone::Library && self.lookback.is_some() {
            self.placed_together.push((id, new, to_top));
        }
        if to == Zone::Battlefield && !self.face_statuses.is_empty() {
            for s in self.face_statuses.iter_mut().filter(|s| s.obj == id) {
                s.obj = new;
            }
        }
        // A copy "until end of turn" as it enters (Cursed Mirror).
        if !self.copy_eot_pending.is_empty()
            && let Some(i) = self.copy_eot_pending.iter().position(|p| p.0 == id)
        {
            let (_, back, except, sized) = self.copy_eot_pending.swap_remove(i);
            if to == Zone::Battlefield {
                let own = self.pool.is_double_faced(self.objects[new].card);
                let before = crate::state::Copiable {
                    def: back,
                    except,
                    sized,
                };
                let before = (before, own, crate::state::Chosen::None);
                self.temp_copy(new, before, None, None, false);
            }
        }
        // A copy of a merged permanent entering keeps its merged abilities
        // (CR 730.2a), before the board counts take it in.
        if to == Zone::Battlefield && old.zone != Zone::Battlefield && !self.merged.is_empty() {
            self.merged_entering(id, new);
        }
        // "As this creature enters, choose another creature you control."
        // (Dauntless Bodyguard, CR 614.12): one of the creatures its
        // controller already controls, remembered for "the chosen
        // creature".
        if to == Zone::Battlefield
            && self.enters_choice_cards > 0
            && !choice_lost
            && let Some(
                kind @ (crate::card::ChoiceKind::OtherCreatureYouControl
                | crate::card::ChoiceKind::CreatureToCopy
                | crate::card::ChoiceKind::NonlandPermanent),
            ) = self.pool.get(def).enters_choice()
        {
            // Scheming Fence's: anyone's, or none.
            let any = kind == crate::card::ChoiceKind::NonlandPermanent;
            let copies = kind == crate::card::ChoiceKind::CreatureToCopy;
            let mut options: Vec<crate::decision::Choice> = self
                .battlefield
                .iter()
                .copied()
                .filter(|o| {
                    let c = self.characteristics(*o);
                    *o != new
                        && if any {
                            c.is_some_and(|c| !c.is_land())
                        } else {
                            // Only one there already (CR 614.12).
                            (if copies {
                                !self.entered_together(*o)
                            } else {
                                self.objects[*o].controller == controller
                            }) && c.is_some_and(|c| c.is_creature())
                        }
                })
                .map(|o| crate::decision::Choice::Target(crate::state::Target::Object(o)))
                .collect();
            if any && !options.is_empty() {
                options.push(crate::decision::Choice::Decline);
            }
            if !options.is_empty() {
                let k = self.choose_mid(
                    controller,
                    crate::decision::DecisionKind::ChooseCard,
                    options.clone(),
                );
                if let Some(crate::decision::Choice::Target(crate::state::Target::Object(o))) =
                    options.get(k)
                {
                    self.chosen_links.push((new, *o));
                    // Its values now, whatever becomes of it.
                    if copies {
                        let values = self.copiable(*o);
                        let chosen = self.objects[*o].chosen;
                        let lists = self.one_offs.get_or_insert_default();
                        lists.locked_copies.push((new, values, chosen));
                    }
                    // "The chosen creature gets +3/+3" reads the link.
                    self.cbump();
                }
            }
        }
        // "As this Equipment enters, choose a creature you control it could
        // be attached to. If you do, it enters attached to that creature."
        // (Grifter's Blade, CR 301.5c).
        if to == Zone::Battlefield
            && self.enters_choice_cards > 0
            && !choice_lost
            && self.pool.get(def).enters_choice()
                == Some(crate::card::ChoiceKind::CreatureYouControlAttach)
        {
            let options: Vec<crate::decision::Choice> = self
                .battlefield
                .iter()
                .copied()
                .filter(|o| {
                    *o != new
                        && self.objects[*o].controller == controller
                        && self.characteristics(*o).is_some_and(|c| c.is_creature())
                        && self.is_legal_attachment(crate::card::TargetSpec::Creature, *o)
                        && self.can_be_equipped(*o)
                        && self.attach_only_ok(new, *o)
                        && !self.protected_attachment(new, *o)
                })
                .map(|o| crate::decision::Choice::Target(crate::state::Target::Object(o)))
                .collect();
            if !options.is_empty() {
                let k = self.choose_mid(
                    controller,
                    crate::decision::DecisionKind::ChooseCard,
                    options.clone(),
                );
                if let Some(crate::decision::Choice::Target(crate::state::Target::Object(o))) =
                    options.get(k)
                {
                    self.objects[new].attached_to = Some(*o);
                    self.cbump();
                }
            }
        }
        // CR 110.2a: under another player's control than its owner's, it
        // stays theirs when control is recomputed (`sync_control`).
        if to == Zone::Battlefield && controller != old.owner {
            self.entered_under.push((new, controller));
        }
        // CR 601.2a: who cast the spell it was, if not the player it
        // enters under (Gather Specimens, Aethersnatch).
        if to == Zone::Battlefield && old.zone == Zone::Stack && old.cast.cast_from().is_some() {
            let by = self
                .cast_by_other
                .iter()
                .position(|(o, _)| *o == id)
                .map_or(old.controller, |i| self.cast_by_other.swap_remove(i).1);
            if by != controller {
                self.cast_by_other.push((new, by));
            }
        }
        // CR 714.3a: its controller put a lore counter on the Saga as it
        // entered ("During any turn you put a lore counter on this Saga").
        if to == Zone::Battlefield && self.objects[new].counters(CounterKind::Lore) > 0 {
            self.lore_put_this_turn.push(new);
        }
        // CR 607.2a: a card the resolving ability of a permanent that
        // refers to "cards exiled with" it exiles is linked to it (not
        // one another source's replacement sent there: Toluz's connive
        // discarding under Rest in Peace).
        if let Some(src) = self.linking
            && to == Zone::Exile
            && old.zone != Zone::Exile
            && !enter.redirected
        {
            self.link_exile(src, new, false);
        }
        // CR 607.2a: what the spell's costs exiled ("behold a Kithkin and
        // exile it") is linked to the permanent it becomes.
        // What it exiled as it entered (Mimeoplasm, Revered One), from
        // wherever it entered.
        if !self.linked_exiles.is_empty() && to == Zone::Battlefield {
            for l in &mut self.linked_exiles {
                if l.source == id {
                    l.source = new;
                }
            }
        }
        // "As Tibalt enters, you get an emblem": made by the permanent it
        // becomes.
        if !self.play_emblems.is_empty() && to == Zone::Battlefield {
            for e in &mut self.play_emblems {
                if e.1 == id {
                    e.1 = new;
                }
            }
        }
        // What it devoured or whether its tribute was paid as it entered
        // (noted for the object about to enter).
        if !self.enter_notes.is_empty() && to == Zone::Battlefield {
            for n in &mut self.enter_notes {
                if n.0 == id {
                    n.0 = new;
                }
            }
        }
        // CR 601.2h: the permanent a spell becomes remembers the mana
        // spent to cast it ("if {B} was spent to cast it").
        if !self.spent_mana.is_empty()
            && old.zone == Zone::Stack
            && to == Zone::Battlefield
            && let Some(i) = self.spent_mana.iter().position(|(o, _)| *o == id)
        {
            self.spent_mana[i].0 = new;
        }
        // "if you cast it during your main phase", of a spell that enters
        // as a copy of the card that asks.
        if old.zone == Zone::Stack && to == Zone::Battlefield {
            for held in &mut self.cast_held {
                if held.0 == id {
                    held.0 = new;
                }
            }
        }
        // CR 609.7a: a permanent spell chosen as a source of damage is still
        // the chosen source as the permanent it becomes. CR 400.7b: so is a
        // targeted one whose damage is prevented (Shieldmage Elder, Hallow).
        if old.zone == Zone::Stack && to == Zone::Battlefield {
            for r in &mut self.replacements {
                if r.chosen == Some(id) {
                    r.chosen = Some(new);
                }
                if r.target == Some(Target::Object(id)) {
                    r.target = Some(Target::Object(new));
                }
            }
        }
        // CR 702.51c: the permanent remembers what convoked its spell.
        if !self.convoked.is_empty()
            && old.zone == Zone::Stack
            && to == Zone::Battlefield
            && let Some(i) = self.convoked.iter().position(|(o, _)| *o == id)
        {
            self.convoked[i].0 = new;
        }
        // "If a creature card was exiled this way" (CR 608.2c).
        if let Some(log) = &mut self.this_way {
            log.moved.push(crate::state::Moved {
                old: id,
                new,
                from: old.zone,
                to,
                owner: old.owner,
                sacrificed: false,
                destroyed: false,
                milled: false,
                drawn: false,
                returned: false,
                modified: false,
            });
        }
        // CR 702.109a: a dashed permanent returns to its owner's hand at
        // the beginning of the next end step.
        // Spider Climb cast any time a sorcery couldn't have been: its
        // permanent is sacrificed at the beginning of the next cleanup step.
        let cleanup = old.cast.instant_timing();
        if to == Zone::Battlefield
            && old.zone == Zone::Stack
            && (matches!(old.alt, AltCast::Dash | AltCast::Warp)
                || cleanup
                || old.alt == AltCast::AltCost && self.pool.get(old.card).blitz)
        {
            // CR 702.185a: a warped permanent is exiled at the next end
            // step.
            let ability = self.pool.builtin(if cleanup {
                crate::card::Builtin::CleanupSacrifice
            } else if old.alt == AltCast::AltCost {
                crate::card::Builtin::BlitzSacrifice
            } else if old.alt == AltCast::Warp {
                crate::card::Builtin::WarpExile
            } else {
                crate::card::Builtin::DashReturn
            });
            // CR 603.7d, 608.3g: its controller is the spell's, though the
            // permanent entered under another player's control (Gather
            // Specimens): that player can't sacrifice it (CR 701.21a).
            self.delayed_triggers.push(crate::state::DelayedTrigger {
                controller: old.controller,
                ability: crate::state::StackAbility {
                    ability,
                    source: new,
                    def,
                    trigger_obj: Some(new),
                    trigger_player: None,
                    trigger_amount: 0,
                },
                this_turn: false,
                forever: false,
                watch_source: false,
                turn: self.turn_number,
                until: crate::state::DelayedUntil::ThisTurn,
                chosen: crate::state::Chosen::None,
            });
        }
        if old.zone == Zone::Battlefield {
            // CR 506.4: a permanent that leaves the battlefield leaves combat.
            self.note_combat_left(id);
            self.remove_from_combat(id);
            self.count_sources(old_flags, self.legend_of(&old), false);
        }
        if to == Zone::Battlefield {
            self.entered_this_turn.push((controller, new));
            self.log_event(TurnEvent::Entered, controller, 1);
            let flags = self.flags_of(&self.objects[new]);
            self.count_sources(flags, self.legend_of(&self.objects[new]), true);
            self.note_legend_shift(new);
            if self.pool.is_face_down(def) {
                self.face_down_count += 1;
                // "if a face-down creature entered the battlefield under
                // your control this turn".
                self.log_event(TurnEvent::FaceDownEntered, controller, 1);
            }
        }
        match to {
            Zone::Battlefield => self.battlefield.push(new),
            Zone::Stack => self.stack.push(new),
            Zone::Command => {}
            Zone::Library => {
                let lib = &mut self.player_mut(old.owner).library;
                if to_top {
                    lib.push(new);
                } else {
                    lib.insert(0, new);
                }
            }
            z => self.player_mut(old.owner).zone_mut(z).push(new),
        }
        if to == Zone::Graveyard && self.grave_order_cards > 0 && old.kind == ObjKind::Card {
            self.graved.push(new);
        }
        if old.kind == ObjKind::Token && to != Zone::Battlefield {
            self.stray_tokens.push(new);
            // It ceases to exist at the next check, also when it never was
            // on the battlefield (Hallowed Moonlight exiles it instead).
            self.sba_touch();
        }
        if to == Zone::Graveyard
            && old.kind == ObjKind::Card
            && self
                .exile_casts
                .as_ref()
                .is_some_and(|e| !e.any_graveyard.is_empty())
        {
            self.note_any_graveyard(new);
        }
        if old.kind == ObjKind::Card && self.pool.get(old.card).graveyard_active() {
            if old.zone == Zone::Graveyard {
                let n = &mut self.player_mut(old.owner).flashback_in_graveyard;
                *n = n.saturating_sub(1);
            }
            if to == Zone::Graveyard {
                self.player_mut(old.owner).flashback_in_graveyard += 1;
            }
        }
        if old.kind == ObjKind::Card && self.pool.get(old.card).exile_cast {
            if old.zone == Zone::Exile {
                let n = &mut self.player_mut(old.owner).exile_cast_cards;
                *n = n.saturating_sub(1);
            }
            if to == Zone::Exile {
                self.player_mut(old.owner).exile_cast_cards += 1;
            }
        }
        // A static ability that works from the graveyard starts or stops
        // applying (CR 113.6b).
        if old.kind == ObjKind::Card
            && self.pool.get(old.card).graveyard_statics
            && (old.zone == Zone::Graveyard || to == Zone::Graveyard)
        {
            if old.zone == Zone::Graveyard {
                self.count_graveyard_static(old.card, false);
            }
            if to == Zone::Graveyard {
                self.count_graveyard_static(old.card, true);
            }
        }
        if old.kind == ObjKind::Card && self.pool.get(old.card).flags().has_graveyard_trigger() {
            if old.zone == Zone::Graveyard {
                self.graveyard_trigger_cards = self.graveyard_trigger_cards.saturating_sub(1);
            }
            if to == Zone::Graveyard {
                self.graveyard_trigger_cards += 1;
            }
        }
        if old.zone == Zone::Exile
            && (old.cast.adventure()
                || matches!(
                    old.alt,
                    AltCast::Foretold | AltCast::Plotted | AltCast::Airbent
                ))
        {
            let n = &mut self.player_mut(old.owner).adventures_in_exile;
            *n = n.saturating_sub(1);
        }
        if old.kind == ObjKind::Card && self.pool.get(old.card).exile_works {
            if old.zone == Zone::Exile {
                self.exile_works_cards = self.exile_works_cards.saturating_sub(1);
            }
            if to == Zone::Exile {
                self.exile_works_cards += 1;
            }
        }
        if old.zone == Zone::Exile && old.alt == AltCast::Suspended {
            self.suspended_count = self.suspended_count.saturating_sub(1);
        }
        if old.zone == Zone::Battlefield && !self.attached_at.is_empty() {
            self.attached_at.retain(|(s, _)| *s != id);
        }
        if old.zone == Zone::Stack && !self.x_values.is_empty() {
            // CR 107.3m: the permanent's enters triggers keep the spell's X.
            if to == Zone::Battlefield {
                let x = self.x_of(id);
                if x > 0 {
                    self.entered_x.push((new, x));
                }
            }
            self.x_values.retain(|(s, _)| *s != id);
        }
        if old.zone == Zone::Stack && !self.divisions.is_empty() {
            self.divisions.retain(|(s, _)| *s != id);
        }
        if old.zone == Zone::Stack && !self.splices.is_empty() {
            self.splices.retain(|s| s.spell != id);
        }
        // A static counting cards in hand (Empyrial Armor) sees hand moves.
        let hand_static = (old.zone == Zone::Hand || to == Zone::Hand)
            && self.turn_static_sources > 0
            && self
                .battlefield
                .iter()
                .any(|b| self.pool.get(self.objects[*b].def).hand_static);
        // "As long as you own a card in exile that has an Adventure".
        let exile_static =
            (old.zone == Zone::Exile || to == Zone::Exile) && self.exile_static_sources > 0;
        // "As long as a library has twenty or fewer cards in it" (a draw).
        let library_static =
            (old.zone == Zone::Library || to == Zone::Library) && self.library_static_sources > 0;
        if old.zone == Zone::Battlefield
            || to == Zone::Battlefield
            || effects_changed
            || hand_static
            || exile_static
            || library_static
            // A card no longer encoded on a creature (CR 702.99c).
            || (old.zone == Zone::Exile && self.encoded.iter().any(|(card, _)| *card == id))
        {
            self.cbump();
        } else if old.zone == Zone::Graveyard || to == Zone::Graveyard {
            // Graveyards feed characteristic-defining abilities
            // (Tarmogoyf), conditions (threshold) and counts, all of them
            // off the board.
            self.off_board_bump();
            self.sba_touch();
        } else {
            self.bump();
        }
        // "If it's neither day nor night, it becomes day as this creature
        // enters." (CR 731.1)
        if to == Zone::Battlefield
            && self.mark_sources > 0
            && self.desig.day_night == crate::state::DayNight::Neither
            && self
                .marks_in_force(new)
                .has(crate::card::Marks::BECOMES_DAY)
        {
            self.set_day_night(true);
        }
        if !self.designated.is_empty() {
            self.designated.retain(|d| d.0 != id);
        }
        if !self.doors_kept.is_empty() {
            self.doors_kept.retain(|k| k.0 != id);
        }
        // CR 730.3: a merged permanent's other components go where it
        // goes; a copy of one keeps its merged abilities onto the
        // battlefield (as `except` does).
        let components = if self.merged.is_empty() {
            SmallVec::new()
        } else {
            let before = self.merged.len();
            let c = self.merged_zone_change(id);
            self.merged_leaving = self.merged.len() < before;
            c
        };
        if old.zone == Zone::Battlefield
            && !look
            && self.lookback.is_some()
            && !self.pending_triggers.is_empty()
        {
            self.untrigger_from_anywhere(id);
        }
        // What it is on the battlefield, not what it was where it came from:
        // a creature spell enters as a land, too, under Ashaya, Soul of the
        // Wild (its ruling).
        if to == Zone::Battlefield
            && let Some(c) = self.characteristics(new)
        {
            if c.is_land() {
                // Landfall: "you had a land enter the battlefield under
                // your control this turn".
                self.log_event(TurnEvent::LandEntered, controller, 1);
            } else {
                self.log_event(TurnEvent::NonlandEntered, controller, 1);
            }
            if c.types.contains(crate::card::CardType::Artifact) {
                self.log_event(TurnEvent::ArtifactEntered, controller, 1);
            }
            if c.is_creature() {
                self.log_event(TurnEvent::CreatureEntered, controller, 1);
                self.creatures_entered.push((controller, new));
            }
            if self.pool.entered_counts {
                self.entered_as.push((controller, new, c));
                // "This creature can't be blocked if you had another Wizard
                // enter ..." reads the list.
                self.cbump();
            }
        }
        // "instead it enters tapped and attacking" (Kira Nerys, Firebrand;
        // CR 506.3a): attacking the opponent, planeswalker, or battle its
        // controller chooses (its ruling), what the first attacking
        // creature they control attacks first. Now that it is on the
        // battlefield, where it is seen whether it is a creature (CR
        // 506.3a), and before its enters event.
        if let Some(at) = enter.attacking_at
            && to == Zone::Battlefield
        {
            self.enter_attacking(new, at);
        } else if enter.attacking
            && to == Zone::Battlefield
            && let Some(c) = &self.combat
            && let Some(at) = c
                .attackers
                .iter()
                .find(|a| {
                    self.objects
                        .get(a.id)
                        .is_some_and(|o| o.controller == controller)
                })
                .map(|a| a.attacking)
        {
            let at = self.entering_default(Some(at));
            let at = self.choose_entering_defender(controller, at);
            self.enter_attacking(new, at);
        }
        self.emit(Event::ZoneChange {
            old: id,
            new,
            def: old.def,
            from: old.zone,
            to,
        });
        if look {
            self.lookback = None;
        }
        self.merged_leaving = false;
        // CR 603.8: a state trigger triggers as soon as the game state
        // matches, though it no longer does once the instruction is done
        // (the only other artifact exiled and returned by Cloudshift).
        // Permanents leaving at once are judged when all have.
        if self.state_trigger_sources > 0
            && old.zone == Zone::Battlefield
            && self.lookback.is_none()
        {
            self.check_state_triggers();
        }
        // A permanent that can't have counters put on it enters with none
        // (Tatterkite returned by undying; Solemnity).
        if to == Zone::Battlefield
            && self.counter_deniers > 0
            && self.objects[new].counters.iter().any(|(_, n)| *n > 0)
            && self
                .characteristics(new)
                .is_some_and(|c| c.has(Keyword::CantHaveCounters))
        {
            self.objects[new].counters = SmallVec::default();
            self.cbump();
        }
        // CR 122.6: counters a permanent enters with are put on it, so a
        // Saga's first lore counter triggers its chapter I (CR 714.3a).
        if to == Zone::Battlefield && self.objects[new].counters.iter().any(|(_, n)| *n > 0) {
            let entered: SmallVec<[(CounterKind, u32); 2]> =
                self.objects[new].counters.iter().copied().collect();
            // CR 122.6a: its controller puts them, whoever's effect had it
            // enter.
            let on = self.objects[new].controller;
            let by = on;
            let creature = self.characteristics(new).is_some_and(|c| c.is_creature());
            for (kind, n) in entered {
                if n > 0 {
                    // Tribute's are put by the player who paid it (CR
                    // 702.104a), beside its controller's of the kind.
                    let tribute = enter
                        .tribute
                        .filter(|_| kind == CounterKind::PlusOnePlusOne)
                        .filter(|(p, _)| *p != by);
                    let (by, other) = match tribute {
                        Some((p, t)) if t >= n => (p, None),
                        Some(other) => (by, Some(other)),
                        None => (by, None),
                    };
                    if let Some((p, t)) = other {
                        self.log_event(TurnEvent::PlusCountersBy, p, 1);
                        if self.tallied(TurnEvent::CountersOnCreatureBy, p) == 0
                            && self.characteristics(new).is_some_and(|c| c.is_creature())
                        {
                            self.log_event(TurnEvent::CountersOnCreatureBy, p, 1);
                        }
                        for (by, n) in [(by, n - t), (p, t)] {
                            self.emit(Event::CountersAdded {
                                obj: new,
                                kind,
                                n,
                                by,
                                before: 0,
                                share: crate::event::CounterShare::Part,
                            });
                        }
                    }
                    if kind == CounterKind::PlusOnePlusOne {
                        self.log_event(TurnEvent::PlusCountersBy, by, 1);
                        self.log_event(TurnEvent::PlusCountersOn, on, 1);
                        // "each +1/+1 counter you've put on creatures under
                        // your control this turn" (Iridescent Hornbeetle's
                        // ruling): without what tribute's payer put.
                        let own = n - other.map_or(0, |(_, t)| t);
                        if by == on && creature {
                            self.log_event(TurnEvent::PlusCountersOnOwnCreatures, by, own);
                        }
                    }
                    self.note_counters_put(new, by, kind);
                    if let Some((p, _)) = other {
                        self.note_counters_put(new, p, kind);
                    }
                    // Asked once per player each turn (the cache was bumped
                    // as it entered).
                    if self.tallied(TurnEvent::CountersOnCreatureBy, by) == 0
                        && self.characteristics(new).is_some_and(|c| c.is_creature())
                    {
                        self.log_event(TurnEvent::CountersOnCreatureBy, by, 1);
                    }
                    // CR 702.155c: a Saga with read ahead entering with
                    // lore counters triggers only its chosen chapter.
                    let before = if kind == CounterKind::Lore
                        && self.pool.get(self.objects[new].def).read_ahead
                    {
                        n - 1
                    } else {
                        0
                    };
                    if self.pool.object_firsts {
                        self.note_object_event(new, crate::card::ObjEvent::CountersPut);
                        if kind == CounterKind::Charge {
                            self.note_object_event(new, crate::card::ObjEvent::ChargeCountersPut);
                        }
                        if kind == CounterKind::PlusOnePlusOne {
                            self.note_object_event(new, crate::card::ObjEvent::PlusOneCountersPut);
                        }
                    }
                    self.emit(Event::CountersAdded {
                        obj: new,
                        kind,
                        n: n - before,
                        by,
                        before,
                        share: if other.is_some() {
                            crate::event::CounterShare::Total
                        } else {
                            crate::event::CounterShare::All
                        },
                    });
                    if kind == CounterKind::Lore {
                        self.note_final_chapter(new, before, n - before);
                    }
                }
            }
        }
        // CR 709.5h: a Room entering with a door unlocked (its half was
        // cast) unlocks that door as it enters.
        if to == Zone::Battlefield
            && let Some(doors) = self.pool.get(def).doors.as_deref()
        {
            let unlocked = doors.unlocked(def);
            for door in 0..2u8 {
                if unlocked[usize::from(door)] {
                    self.emit(Event::Unlocked {
                        obj: new,
                        door,
                        fully: unlocked == [true, true],
                    });
                }
            }
        }
        // CR 730.3, 712.21: the one permanent left, and each of its cards was
        // put into the new zone from the battlefield, by the same event:
        // what replaced it (Rest in Peace, Dauthi Voidwalker's void counter)
        // did so for each (CR 730.3d).
        let part = Enter {
            component: true,
            redirected: enter.redirected,
            counters: enter.counters.filter(|_| to == Zone::Exile),
            more: if to == Zone::Exile {
                enter.more
            } else {
                Default::default()
            },
            ..Enter::default()
        };
        if !components.is_empty() {
            let mut siblings: SmallVec<[ObjId; 3]> = SmallVec::new();
            let token = old.kind == crate::state::ObjKind::Token;
            for c in components {
                if self
                    .objects
                    .get(c)
                    .is_some_and(|o| o.zone == Zone::PhasedOut)
                {
                    let owner = self.objects[c].owner;
                    // CR 730.3e: what replaces a "card" being put into the
                    // zone (Leyline of the Void) passed over the permanent,
                    // a token, and moves its components that are cards.
                    let moved = if token && self.objects[c].kind == crate::state::ObjKind::Card {
                        self.propose(super::replace::Proposed::ZoneChange {
                            obj: c,
                            to,
                            to_top,
                            controller: owner,
                            enter: part,
                        })
                        .unwrap_or(c)
                    } else {
                        self.move_object_now(c, to, to_top, owner, part)
                    };
                    siblings.push(moved);
                }
            }
            if matches!(to, Zone::Library | Zone::Graveyard) && !siblings.is_empty() {
                self.order_merged_cards(new, &siblings);
            }
            if to != Zone::Battlefield && !siblings.is_empty() {
                let objects = &self.objects;
                self.merged_left.retain(|(top, _)| {
                    objects
                        .get(*top)
                        .is_some_and(|o| o.zone != Zone::Battlefield)
                });
                self.merged_left.push((new, siblings));
            }
        }
        // CR 712.21: a melded permanent leaving the battlefield puts both
        // its cards into the new zone.
        if old.zone == Zone::Battlefield
            && !self.melded.is_empty()
            && let Some(i) = self.melded.iter().position(|(p, _)| *p == id)
        {
            let (_, other) = self.melded.swap_remove(i);
            if self
                .objects
                .get(other)
                .is_some_and(|o| o.zone == Zone::PhasedOut)
            {
                let owner = self.objects[other].owner;
                let sibling = self.move_object_now(other, to, to_top, owner, part);
                // CR 712.21a: their owner arranges them.
                self.order_merged_cards(new, &[sibling]);
                // CR 712.21c: an effect that finds the new object finds
                // both cards (`merged_siblings`).
                if to != Zone::Battlefield {
                    let objects = &self.objects;
                    self.merged_left.retain(|(top, _)| {
                        objects
                            .get(*top)
                            .is_some_and(|o| o.zone != Zone::Battlefield)
                    });
                    self.merged_left.push((new, smallvec::smallvec![sibling]));
                }
            }
        }
        if old.zone == Zone::Battlefield
            && (self.lookback.is_some()
                || !self.linked_exiles.is_empty()
                || !self.phased_out.is_empty())
        {
            self.left_until.push(id);
            self.end_untils();
        }
        if old.zone == Zone::Battlefield {
            self.settle_linked_copies();
        }
        new
    }

    /// Link `card`, in exile, to the permanent `source` (CR 607.2a), or
    /// mark an existing link as lasting until it leaves (CR 610.3).
    pub(super) fn link_exile(&mut self, source: ObjId, card: ObjId, until: bool) {
        // By an ability it has from another card, or had before it became
        // a copy: linked to none of those it has now.
        let shelved = self
            .linking_for
            .filter(|(s, ..)| *s == source)
            .map(|(s, def, _)| (s, Some(def)));
        let lent = self.linking_for.is_some_and(|f| f.2) && shelved.is_some();
        let source_now = if shelved.is_some() {
            ObjId::default()
        } else {
            source
        };
        if let Some(l) = self
            .linked_exiles
            .iter_mut()
            .find(|l| l.source == source_now && l.shelved == shelved && l.card == card)
        {
            l.until |= until;
        } else {
            self.linked_exiles.push(crate::state::LinkedExile {
                source: source_now,
                card,
                until,
                to_hand: false,
                to_graveyard: false,
                chosen: false,
                turn: self.turn_number,
                on_return: None,
                host: None,
                shelved,
                lent,
            });
            // A static reading the cards exiled with its source (Mirror
            // Golem's protection, Urborg Scavengers' keywords): the link
            // is made after the move bumped the cache.
            if self.exile_static_sources > 0 {
                self.cbump();
            }
            // CR 730.3c: the other cards of a merged permanent it exiled.
            for c in self.merged_siblings(&[], card) {
                self.link_exile(source, c, until);
            }
        }
        // "you may play a card exiled with Raphael": this one too.
        if self
            .exile_casts
            .as_ref()
            .is_some_and(|e| !e.one_of_plays.is_empty())
        {
            self.open_one_of(source, card);
        }
        // "You may play that card until you exile another card with this
        // creature." (CR 607.2a): a new card linked to the source ends
        // the permission for the ones before it.
        if let Some(e) = &mut self.exile_casts
            && e.playable.iter().any(|pe| {
                pe.until == crate::card::PlayUntil::UntilAnotherExiled
                    && pe.source == source
                    && pe.card != card
            })
        {
            e.playable.retain(|pe| {
                pe.until != crate::card::PlayUntil::UntilAnotherExiled
                    || pe.source != source
                    || pe.card == card
            });
        }
        // A permission to cast the linked cards with a rider ("Mana of any
        // type can be spent to cast those spells", a finality counter):
        // offers and payment look for it from now on (`permission_rider`).
        // The source's own, or an emblem's it made.
        let makers = self
            .play_emblems
            .iter()
            .filter(|(_, m)| *m == source)
            .map(|(e, _)| *e);
        if std::iter::once(source).chain(makers).any(|s| {
            self.objects.get(s).is_some_and(|s| {
                self.pool.get(s.def).ability_ids.iter().any(|a| {
                    matches!(self.pool.ability(*a), crate::card::AbilityDef::PlayExiled { more, .. }
                        if more.spend != crate::card::SpendAs::Normal || more.finality)
                })
            })
        }) {
            self.exile_casts.get_or_insert_with(Box::default).riders = true;
        }
        // Counts and conditions read the links, which are off the board.
        self.off_board_bump();
        self.sba_touch();
    }

    /// How many cards `source`'s abilities have exiled this game, those
    /// that have left exile too ("if three or more cards have been
    /// exiled with this artifact", Colfenor's Urn's ruling).
    pub(crate) fn count_ever_exiled_with(&self, source: ObjId) -> usize {
        self.linked_exiles
            .iter()
            .filter(|l| l.source == source)
            .count()
    }

    /// How many cards `source` exiled are still in exile, all or
    /// matching `f` (CR 607.2a).
    pub(crate) fn count_exiled_with(
        &self,
        source: ObjId,
        f: Option<&crate::card::ObjFilter>,
        you: PlayerId,
    ) -> usize {
        self.exiled_with(source)
            .filter(|id| self.card_matches(*id, f, you))
            .count()
    }

    /// The card types among the cards `source` exiled (CR 607.2a).
    /// Whether the cards exiled with `source` share a card type: the card
    /// types common to all of them aren't none (with no cards, they do).
    pub(crate) fn exiled_with_share_type(&self, source: ObjId) -> bool {
        let mut shared: Option<crate::card::TypeSet> = None;
        for id in self.exiled_with(source) {
            let t = self.base_characteristics(&self.objects[id]).types;
            shared = Some(shared.map_or(t, |s| {
                crate::card::TypeSet::of(s.iter().filter(|x| t.contains(*x)))
            }));
        }
        shared.is_none_or(|s| !s.is_empty())
    }

    /// The keywords of a "The same is true for ..." list `set` that the
    /// cards `ids` have as printed (with `creature`, only creature cards),
    /// and their landwalk, protection and "hexproof from" abilities the
    /// list's families take in (`KeywordSet::families`; Death-Mask
    /// Duplicant: "gains all landwalk and protection abilities of the
    /// imprinted creature cards").
    pub(crate) fn shared_keywords(
        &self,
        set: crate::card::KeywordSet,
        ids: impl Iterator<Item = ObjId>,
        creature: bool,
    ) -> (
        crate::card::KeywordSet,
        smallvec::SmallVec<[crate::card::AbilityId; 4]>,
    ) {
        self.shared_keywords_of(
            set,
            ids.map(|id| self.base_characteristics(&self.objects[id]))
                .filter(|c| !creature || c.types.contains(crate::card::CardType::Creature)),
        )
    }

    /// `shared_keywords` from the characteristics of the holders.
    pub(crate) fn shared_keywords_of(
        &self,
        set: crate::card::KeywordSet,
        holders: impl Iterator<Item = crate::state::Characteristics>,
    ) -> (
        crate::card::KeywordSet,
        smallvec::SmallVec<[crate::card::AbilityId; 4]>,
    ) {
        use crate::card::{AbilityDef, Keyword, KeywordSet};
        let want = set.families();
        let markers = KeywordSet::NONE
            .with(Keyword::LandwalkFilter)
            .with(Keyword::ProtectionFromFilter)
            .with(Keyword::HexproofFromFilter);
        let mut had = KeywordSet::NONE;
        let mut abilities = smallvec::SmallVec::new();
        for c in holders {
            had = had.union(c.keywords);
            if !c.keywords.intersects(want.intersection(markers)) {
                continue;
            }
            for a in &c.abilities {
                let keep = match self.pool.ability(*a) {
                    AbilityDef::Landwalk(_) => want.contains(Keyword::LandwalkFilter),
                    AbilityDef::Protection(_) => want.contains(Keyword::ProtectionFromFilter),
                    AbilityDef::HexproofFrom(_) => want.contains(Keyword::HexproofFromFilter),
                    _ => false,
                };
                if keep && !abilities.contains(a) {
                    abilities.push(*a);
                }
            }
        }
        (want.intersection(had).difference(markers), abilities)
    }

    /// The card types of the cards `source` exiled (CR 607.2a; a card
    /// exiled face down has none, CR 406.3a).
    pub(crate) fn card_types_exiled_with(&self, source: ObjId) -> crate::card::TypeSet {
        let mut types = crate::card::TypeSet::default();
        for id in self.exiled_with(source) {
            types = types.union(self.base_characteristics(&self.objects[id]).types);
        }
        types
    }

    pub(crate) fn types_exiled_with(&self, source: ObjId) -> u32 {
        let mut types = crate::card::TypeSet::default();
        for id in self.exiled_with(source) {
            // CR 406.3a: a card exiled face down has no card types.
            types = types.union(self.base_characteristics(&self.objects[id]).types);
        }
        types.len()
    }

    /// How many different mana values the cards exiled with `source` have
    /// (a card exiled face down has none, CR 406.3a).
    pub(crate) fn mana_values_exiled_with(&self, source: ObjId) -> u32 {
        let mut seen: Vec<u32> = self
            .exiled_with(source)
            .map(|id| &self.objects[id])
            .filter(|o| !o.exiled_face_down())
            .map(|o| self.mana_value(o))
            .collect();
        seen.sort_unstable();
        seen.dedup();
        u32::try_from(seen.len()).unwrap_or(u32::MAX)
    }

    /// Cards `you` own in exile, and with `graveyard` in their graveyard
    /// too, all or matching `f` ("cards you own in exile and in your
    /// graveyard"). A token is not a card (CR 111.8).
    pub(crate) fn owned_in_exile(
        &self,
        you: PlayerId,
        f: Option<&crate::card::ObjFilter>,
        graveyard: bool,
        source: Option<ObjId>,
    ) -> usize {
        let ps = self.player(you);
        let yard: &[ObjId] = if graveyard { &ps.graveyard } else { &[] };
        // "each foretold card you own in exile" (CR 702.143a): what the
        // card waits for, not a characteristic; the rest of the filter
        // judges the card as it is in exile.
        let unforetold;
        let (f, foretold) = match f {
            Some(g) if g.status.foretold => {
                let mut h = g.clone();
                h.status.foretold = false;
                unforetold = h;
                (Some(&unforetold), true)
            }
            _ => (f, false),
        };
        ps.exile
            .iter()
            .chain(yard.iter())
            .filter(|id| self.objects[**id].kind != crate::state::ObjKind::Token)
            .filter(|id| !foretold || self.objects[**id].alt == crate::state::AltCast::Foretold)
            .filter(|id| {
                // "that are Oozes or are named Slime Against Humanity":
                // a name is the source's.
                f.is_none_or(|f| {
                    let o = &self.objects[**id];
                    let c = self.zone_characteristics(**id, o);
                    f.matches(**id, o.owner, &c, source, Some(you)) && self.status_ok(f, **id)
                })
            })
            .count()
    }

    /// The total mana value of the cards `owned_in_exile` counts ("the
    /// total mana value of cards you own in exile"): a face-down card's
    /// is 0 (CR 708.2).
    pub(crate) fn owned_in_exile_mana_value(
        &self,
        you: PlayerId,
        f: Option<&crate::card::ObjFilter>,
        graveyard: bool,
        source: Option<ObjId>,
    ) -> u32 {
        let ps = self.player(you);
        let yard: &[ObjId] = if graveyard { &ps.graveyard } else { &[] };
        ps.exile
            .iter()
            .chain(yard.iter())
            .filter(|id| self.objects[**id].kind != crate::state::ObjKind::Token)
            .map(|id| {
                let o = &self.objects[*id];
                let c = self.zone_characteristics(*id, o);
                if f.is_some_and(|f| {
                    !f.matches(*id, o.owner, &c, source, Some(you)) || !self.status_ok(f, *id)
                }) || o.marks & crate::state::OBJ_FACE_DOWN_EXILE != 0
                {
                    0
                } else {
                    self.mana_value(o)
                }
            })
            .sum()
    }

    /// Whether a card outside the battlefield matches `f` (all do without
    /// one), judged by its card's characteristics.
    pub(in crate::engine) fn card_matches(
        &self,
        id: ObjId,
        f: Option<&crate::card::ObjFilter>,
        you: PlayerId,
    ) -> bool {
        f.is_none_or(|f| {
            let o = &self.objects[id];
            let c = self.zone_characteristics(id, o);
            f.matches(id, o.owner, &c, None, Some(you)) && self.status_ok(f, id)
        })
    }

    /// `CountExpr::ExiledStat` and `CountExpr::ExiledColors` for the
    /// cards exiled with `source` (CR 607.2a, 702.167c): their printed
    /// values, or what a characteristic-defining ability gives them (CR
    /// 604.3), a face-down card having none (CR 406.3); 0 for any other
    /// count.
    pub(crate) fn exiled_with_count(&self, source: ObjId, count: &crate::card::CountExpr) -> u32 {
        use crate::card::{CountExpr, Stat};
        let mut sum: i64 = 0;
        let mut colors = crate::mana::ColorSet::default();
        for id in self.exiled_with(source) {
            let o = &self.objects[id];
            if o.exiled_face_down() {
                continue;
            }
            let mut c = self.zone_characteristics(id, o);
            if matches!(count, CountExpr::ExiledStat(Stat::Power | Stat::Toughness))
                && self.pool.get(o.def).has_cda()
                && let Some((power, toughness)) =
                    crate::layers::off_battlefield_pt_in_pass(self, id, o.controller)
            {
                c.power = power;
                c.toughness = toughness;
            }
            match count {
                CountExpr::ExiledStat(Stat::Power) => sum += i64::from(c.power()),
                CountExpr::ExiledStat(Stat::Toughness) => sum += i64::from(c.toughness()),
                CountExpr::ExiledStat(Stat::ManaValue) => {
                    sum += i64::from(self.mana_value(o));
                }
                _ => {
                    for col in c.colors.iter() {
                        colors = colors.with(col);
                    }
                }
            }
        }
        if matches!(count, CountExpr::ExiledColors) {
            return u32::try_from(colors.iter().count()).unwrap_or(0);
        }
        u32::try_from(sum.max(0)).unwrap_or(u32::MAX)
    }

    /// The players with an unused permission to play one of the cards
    /// exiled with `source` this turn (`ExileCasts::one_of_plays`) may play
    /// `card`, one of them.
    #[cold]
    #[inline(never)]
    pub(super) fn open_one_of(&mut self, source: ObjId, card: ObjId) {
        let Some(e) = &mut self.exile_casts else {
            return;
        };
        for &(player, s, _) in &e.one_of_plays {
            if s != source
                || e.playable.iter().any(|pe| {
                    pe.card == card
                        && pe.player == player
                        && pe.source == source
                        && pe.own_ends == crate::state::ONE_OF
                })
            {
                continue;
            }
            e.playable.push(crate::state::PlayableExile {
                one_of: None,
                two: false,
                card,
                player,
                until: crate::card::PlayUntil::ThisTurn,
                cond: None,
                own_ends: crate::state::ONE_OF,
                cast_only: false,
                free: false,
                source,
                adventure: false,
                faces: crate::state::PlayableExile::FACES_ALL,
                rider: crate::card::CastRider::default(),
            });
        }
    }

    /// The cards `source` exiled that are still in exile (CR 607.2a).
    pub(crate) fn exiled_with(&self, source: ObjId) -> impl Iterator<Item = ObjId> + '_ {
        self.exiled_by(source, None)
    }

    /// `exiled_with` for an ability `source` has from the card `lent`
    /// (`lent`): what that card's abilities exiled there (CR 607.5).
    pub(crate) fn exiled_by(
        &self,
        source: ObjId,
        lent: Option<CardRef>,
    ) -> impl Iterator<Item = ObjId> + '_ {
        self.linked_exiles
            .iter()
            .filter(move |l| {
                l.is_of(source, lent)
                    && self
                        .objects
                        .get(l.card)
                        .is_some_and(|o| o.zone == Zone::Exile)
            })
            .map(|l| l.card)
    }

    /// The cards `source` exiled that are still in exile, for one of its
    /// abilities that may be one it had before it became a copy: with none
    /// under its abilities now, those exiled under the ones before ("becomes
    /// a copy of that creature until end of turn. Return the exiled card ...
    /// at the beginning of the next end step", Identity Thief; Valki, God of
    /// Lies activated twice, his ruling).
    pub(in crate::engine) fn exiled_with_or_before(
        &self,
        source: ObjId,
        lent: Option<CardRef>,
    ) -> Vec<ObjId> {
        let own: Vec<ObjId> = self.exiled_by(source, lent).collect();
        if !own.is_empty() || lent.is_some() {
            return own;
        }
        self.linked_exiles
            .iter()
            .filter(|l| {
                !l.lent
                    && l.shelved.is_some_and(|s| s.0 == source && s.1.is_some())
                    && self.is_in(l.card, Zone::Exile)
            })
            .map(|l| l.card)
            .collect()
    }

    /// The card `source` has `ability` from, if it is none of its own ("has
    /// all activated abilities of ..."): it is linked to no ability of
    /// `source` but others from that card (CR 607.5), and to no choice made
    /// for them (CR 607.5a).
    pub(in crate::engine) fn lent(&self, source: ObjId, ability: AbilityId) -> Option<CardRef> {
        let owner = self.pool.ability_owner(ability)?;
        let o = match self.objects.get(source) {
            Some(o) => o,
            // The components of a merged permanent that has left aren't known
            // here, and what lends its triggered abilities hardly exists.
            None if matches!(
                self.pool.ability(ability),
                crate::card::AbilityDef::Triggered(_)
            ) =>
            {
                return None;
            }
            None => &self.lki.get(&source)?.object,
        };
        if o.def == owner {
            return None;
        }
        self.lent_far(source, o, owner)
    }

    /// `lent` for an ability its source's definition doesn't have.
    #[cold]
    #[inline(never)]
    fn lent_far(
        &self,
        source: ObjId,
        o: &crate::state::GameObject,
        owner: CardRef,
    ) -> Option<CardRef> {
        let owner = self.pool.unchanged_text(owner);
        // One card's faces, flipped half, levels and states share what they
        // exiled.
        let same = |d: CardRef| {
            let d = self.pool.unchanged_text(d);
            let def = self.pool.get(d);
            d == owner
                || def.faces.contains(&owner)
                || def.stages.contains(&owner)
                || self.pool.get(owner).faces.contains(&d)
                || self.pool.flip_card(d) == Some(owner)
        };
        let own = same(o.def)
            || same(o.card)
            || self.excepts(o.except).any(same)
            || self
                .temp_copies
                .iter()
                .any(|t| t.obj == source && (same(t.def) || self.excepts(t.except).any(same)))
            || self
                .merged
                .iter()
                .any(|m| m.perm == source && m.defs.iter().any(|d| same(*d)));
        (!own).then_some(owner)
    }

    /// `linking_for` as `sa` begins to resolve.
    pub(in crate::engine) fn links_for(
        &self,
        sa: &crate::state::StackAbility,
    ) -> Option<(ObjId, CardRef, bool)> {
        if let Some(card) = self.lent(sa.source, sa.ability) {
            return Some((sa.source, card, true));
        }
        // CR 607.2a: its own ability, but it has become a copy of something
        // else since: linked once it is itself again.
        if self.temp_copies.is_empty() || !self.pool.ability_links_exile(sa.ability) {
            return None;
        }
        let owner = self.pool.ability_owner(sa.ability)?;
        let now = self.objects.get(sa.source)?;
        let before = |t: &crate::state::TempCopy| t.obj == sa.source && t.def == owner;
        (now.def != owner && sa.def == owner && self.temp_copies.iter().any(before))
            .then_some((sa.source, owner, false))
    }

    /// CR 610.3, 610.4: what lasted "until this leaves the battlefield" for
    /// the permanents that have left (`GameState::left_until`) is undone
    /// immediately after the event they left in: not while others are still
    /// leaving in it (`GameState::lookback`; Day of Judgment destroying two
    /// Banisher Priests and what a returning Clone could have copied).
    pub(in crate::engine) fn end_untils(&mut self) {
        if self.lookback.is_some() || self.left_until.is_empty() {
            return;
        }
        let left = std::mem::take(&mut self.left_until);
        if !self.linked_exiles.is_empty() {
            self.return_exiled_until(&left);
        }
        if !self.phased_out.is_empty() {
            self.phase_in_until(&left);
        }
    }

    /// Whether an effect lasting "until this leaves the battlefield" can
    /// still begin: `source` hasn't left (CR 610.3b, 610.4c). One that is
    /// phased out hasn't (CR 702.26d).
    pub(in crate::engine) fn not_left(&self, source: ObjId) -> bool {
        self.is_in(source, Zone::Battlefield) || self.phased_out.iter().any(|x| x.id == source)
    }

    /// CR 610.3: the cards the permanents `left` exiled "until this leaves
    /// the battlefield" return to the battlefield under their owners'
    /// control (610.3c), without using the stack, all at once (610.3d).
    #[cold]
    #[inline(never)]
    fn return_exiled_until(&mut self, left: &[ObjId]) {
        type Back = (
            ObjId,
            ObjId,
            Option<Zone>,
            Option<(AbilityId, PlayerId, CardRef)>,
        );
        let mut back: SmallVec<[Back; 2]> = SmallVec::new();
        self.linked_exiles.retain(|l| {
            let of = l.shelved.map_or(l.source, |s| s.0);
            let mine = (l.until && left.contains(&of)) || l.host.is_some_and(|h| left.contains(&h));
            if mine {
                let to = if l.to_hand {
                    Some(Zone::Hand)
                } else if l.to_graveyard {
                    Some(Zone::Graveyard)
                } else {
                    None
                };
                back.push((l.card, of, to, l.on_return));
            }
            !mine
        });
        if back.is_empty() {
            return;
        }
        // What entered before this has entered; these enter together.
        if !self.held_keep {
            self.release_enters();
        }
        let holding = self.held_enters.is_some();
        if !holding {
            self.held_enters = Some(Vec::new());
        }
        for (card, source, to, on_return) in back {
            if let Some(o) = self.objects.get(card)
                && o.zone == Zone::Exile
            {
                let owner = o.owner;
                if let Some(to) = to {
                    // CR 610.3: to its owner's hand or graveyard, where it
                    // was.
                    self.move_object(card, to, false);
                } else {
                    let new = self.put_onto_battlefield_with(card, owner, Enter::default());
                    // "When an exiled card enters under your control this
                    // way, ..." (Lagrella, the Magpie): a delayed ability
                    // (CR 603.7) about the card that came back, if it came
                    // back under that player's control.
                    if let Some((ability, controller, def)) = on_return
                        && self.objects.get(new).is_some_and(|o| {
                            o.zone == Zone::Battlefield && o.controller == controller
                        })
                    {
                        let timestamp = self.tick();
                        self.pending_triggers.push(crate::state::PendingTrigger {
                            controller,
                            ability: crate::state::StackAbility {
                                ability,
                                source,
                                def,
                                trigger_obj: Some(new),
                                trigger_player: None,
                                trigger_amount: 0,
                            },
                            timestamp,
                            trigger_other: None,
                        });
                    }
                }
            }
        }
        if !self.held_keep {
            self.release_enters();
        }
        if !holding {
            self.held_enters = None;
        }
    }

    /// Maintain the per-board counts that gate the engine's slow paths as
    /// a permanent with these flags arrives on (`add`) or leaves the
    /// battlefield.
    pub(super) fn count_sources(&mut self, flags: DefFlags, legendary: bool, add: bool) {
        let d = |on: bool| u32::from(on);
        if flags.watches() {
            self.watching_changed();
        }
        if add {
            // Sticky (`GameState::renamed`).
            self.renamed |= flags.has_renames();
            self.token_copy_sources += d(flags.has_token_copies());
            self.cant_sac_sources += d(flags.has_cant_sac());
            self.trigger_sources += d(flags.has_triggers());
            self.replacement_sources += d(flags.has_replacements());
            self.control_sources += d(flags.has_control_static());
            self.legendary_count += d(legendary);
            self.activated_sources += d(flags.has_activated());
            self.life_cda_sources += d(flags.has_life_cda());
            self.tap_static_sources += d(flags.has_tap_static());
            self.cost_change_sources += d(flags.has_cost_change());
            self.restricted_mana_sources += d(flags.has_restricted_mana());
            self.mana_trigger_sources += d(flags.has_mana_trigger());
            self.turn_static_sources += d(flags.has_turn_static());
            self.attack_rule_sources += d(flags.has_attack_rule());
            self.grant_sources += d(flags.grants_abilities());
            self.trigger_grant_sources += d(flags.grants_triggers());
            self.spent_watchers += d(flags.watches_spent());
            self.valiant_watchers += d(flags.has_valiant());
            self.player_target_watchers += d(flags.watches_player_targets());
            self.counter_deniers += d(flags.denies_counters());
            self.state_trigger_sources += d(flags.has_state_trigger());
            self.mark_sources += d(flags.has_marks());
            self.room_count += d(flags.has_room());
            self.saga_count += d(flags.has_saga());
            self.player_static_sources += d(flags.has_player_static());
            // One of them may change text or graveyards: `sync_text` looks.
            self.text_active |= flags.has_player_static();
            self.top_play_sources += d(flags.has_top_play());
            self.top_static_sources += d(flags.has_top_static());
            self.zone_type_sources += d(flags.has_zone_types());
            self.type_static_sources += d(flags.has_type_statics());
            self.exile_static_sources += d(flags.has_exile_static());
            self.library_static_sources += d(flags.has_library_static());
            self.counter_play_sources += d(flags.has_counter_play());
            // "... and mana of any type can be spent to cast those
            // spells": offers and payment look for permission riders.
            if flags.has_counter_play() {
                self.exile_casts.get_or_insert_with(Box::default).riders = true;
            }
            self.foreign_activated_sources += d(flags.has_foreign_activated());
            self.mana_from_watchers += d(flags.watches_mana_from());
            self.granted_once_sources += d(flags.has_granted_once());
        } else {
            self.token_copy_sources -= d(flags.has_token_copies());
            self.cant_sac_sources -= d(flags.has_cant_sac());
            self.trigger_sources -= d(flags.has_triggers());
            self.replacement_sources -= d(flags.has_replacements());
            self.control_sources -= d(flags.has_control_static());
            self.legendary_count -= d(legendary);
            self.activated_sources -= d(flags.has_activated());
            self.life_cda_sources -= d(flags.has_life_cda());
            self.tap_static_sources -= d(flags.has_tap_static());
            self.cost_change_sources -= d(flags.has_cost_change());
            self.restricted_mana_sources -= d(flags.has_restricted_mana());
            self.mana_trigger_sources -= d(flags.has_mana_trigger());
            self.turn_static_sources -= d(flags.has_turn_static());
            self.attack_rule_sources -= d(flags.has_attack_rule());
            self.grant_sources -= d(flags.grants_abilities());
            self.trigger_grant_sources -= d(flags.grants_triggers());
            self.spent_watchers -= d(flags.watches_spent());
            self.valiant_watchers -= d(flags.has_valiant());
            self.player_target_watchers -= d(flags.watches_player_targets());
            self.counter_deniers -= d(flags.denies_counters());
            self.state_trigger_sources -= d(flags.has_state_trigger());
            self.mark_sources -= d(flags.has_marks());
            self.room_count -= d(flags.has_room());
            self.saga_count -= d(flags.has_saga());
            self.player_static_sources -= d(flags.has_player_static());
            self.top_play_sources -= d(flags.has_top_play());
            self.top_static_sources -= d(flags.has_top_static());
            self.zone_type_sources -= d(flags.has_zone_types());
            self.type_static_sources -= d(flags.has_type_statics());
            self.exile_static_sources -= d(flags.has_exile_static());
            self.library_static_sources -= d(flags.has_library_static());
            self.counter_play_sources -= d(flags.has_counter_play());
            self.foreign_activated_sources -= d(flags.has_foreign_activated());
            self.mana_from_watchers -= d(flags.watches_mana_from());
            self.granted_once_sources -= d(flags.has_granted_once());
            // Whatever it controlled goes back (CR 611.2c does not apply to
            // static abilities).
            self.control_dirty |= flags.has_control_static();
        }
    }

    /// CR 111.2: create a token under `controller`'s control. The token is
    /// made in the command zone and put onto the battlefield through the
    /// pipeline, so "enters" effects and triggers see it.
    pub(super) fn create_token(&mut self, def: CardRef, controller: PlayerId) -> ObjId {
        self.create_token_with(def, controller, false)
    }

    /// `create_token`, the token entering tapped if `tapped` ("create a
    /// tapped Powerstone token").
    pub(super) fn create_token_with(
        &mut self,
        def: CardRef,
        controller: PlayerId,
        tapped: bool,
    ) -> ObjId {
        self.create_token_entering(
            def,
            controller,
            Enter {
                tapped,
                ..Enter::default()
            },
        )
    }

    /// `create_token`, the token entering as `enter` says ("an Incubator
    /// token with two +1/+1 counters on it", CR 122.6).
    pub(super) fn create_token_entering(
        &mut self,
        def: CardRef,
        controller: PlayerId,
        enter: Enter,
    ) -> ObjId {
        // Copies of a permanent instead (Moonlit Meditation): made from
        // it, with its copy exceptions and size.
        if let Some((d, host)) = self.token_copy_host
            && d == def
            && self
                .objects
                .get(host)
                .is_some_and(|o| o.zone == Zone::Battlefield)
        {
            return self.create_token_copy(host, controller, None, enter.tapped);
        }
        let id = self.new_object(def, controller, Zone::Command);
        self.objects[id].kind = ObjKind::Token;
        let new = self.put_onto_battlefield_with(id, controller, enter);
        self.log_event(crate::card::TurnEvent::TokensCreated, controller, 1);
        self.emit(Event::TokenCreated {
            obj: new,
            def,
            controller,
        });
        new
    }

    /// CR 707.2, 111.4: create a token that is a copy of `of` (its copiable
    /// values, exceptions included), with `except`'s own exceptions if
    /// given.
    pub(super) fn create_token_copy(
        &mut self,
        of: ObjId,
        controller: PlayerId,
        except: Option<CardRef>,
        tapped: bool,
    ) -> ObjId {
        let (def, was, sized, front) = {
            let o = &self.objects[of];
            (
                self.pool.unchanged_text(o.def),
                o.except,
                o.sized,
                self.front_if_transformed(o),
            )
        };
        let status = self.face_status(of).copied();
        let copy_back = status.filter(|s| s.copy).map(|s| s.back_up);
        let single =
            status.is_some_and(|s| s.single) || !self.pool.is_double_faced(self.objects[of].card);
        let new = self.create_token_copy_of((def, front), (except, was), sized, controller, tapped);
        self.copy_maker(of, new);
        // CR 730.2a: a merged permanent's abilities from under its top
        // card are copiable values.
        if !self.merged.is_empty() {
            self.inherit_merged(of, new);
        }
        // CR 707.8a: the token is double-faced only if what it copies is.
        // Of a double-faced card that is itself a copy, each face is.
        if self.pool.is_double_faced(def)
            && (copy_back.is_some() || single)
            && self.objects.contains_key(new)
        {
            let s = self.face_status_mut(new);
            s.copy = copy_back.is_some();
            s.back_up = copy_back == Some(true);
            s.single = single;
        }
        new
    }

    /// The front face of `o`, on the battlefield or last known there, if
    /// its back face is up: a token copy of it has both (CR 707.8a).
    pub(super) fn front_if_transformed(&self, o: &crate::state::GameObject) -> Option<CardRef> {
        // Not a copy: its own card's back face shows.
        let d = self.pool.get(o.card);
        (o.zone == Zone::Battlefield
            && d.layout == crate::card::Layout::Transform
            && d.faces.first() == Some(&self.pool.unchanged_text(o.def)))
        .then_some(o.card)
    }

    /// A token copy of the definition `def` with the copy exceptions `was`
    /// of what it copies and over them those of `own` (CR 707.2, 707.9b):
    /// what `create_token_copy` makes, also from an object's last known
    /// information.
    pub(super) fn create_token_copy_of(
        &mut self,
        (def, front): (CardRef, Option<CardRef>),
        (own, was): (Option<CardRef>, Option<CardRef>),
        sized: crate::state::TokenSize,
        controller: PlayerId,
        tapped: bool,
    ) -> ObjId {
        let x = self.except_over(own, was);
        let def = self.undesignated_def(def, None);
        // CR 303.4f: a token copy of an Aura enters attached to an object
        // or player its controller chooses that it could enchant (Yenna,
        // Redtooth Regent's ruling); with none, it isn't created (CR
        // 303.4g).
        let id = self.new_object(def, controller, Zone::Command);
        {
            let t = &mut self.objects[id];
            t.kind = ObjKind::Token;
            t.except = x;
            t.sized = sized;
        }
        let host = self.aura_host_for(id, controller);
        // An instant or sorcery can't enter the battlefield (CR 304.4,
        // 307.4): no token copy of one is created (Mimic Vat's ruling, of a
        // manifested instant it exiled).
        let d = self.pool.get(def);
        let (Ok(host), false) = (host, d.is_instant() || d.is_sorcery()) else {
            self.remove_from_game(id);
            return id;
        };
        // CR 707.8a: a copy of a permanent with its back face up is
        // double-faced too, and enters with its back face up.
        if let Some(front) = front {
            self.objects[id].card = front;
        }
        if let Some(own) = own {
            self.note_except_counters(id, controller, own, 0);
        }
        // "create a tapped token that's a copy of ..." (CR 614.1c).
        let new = self.put_onto_battlefield_with(
            id,
            controller,
            Enter {
                tapped,
                ..Enter::default()
            },
        );
        self.enchant_as_entered(new, host);
        self.log_event(crate::card::TurnEvent::TokensCreated, controller, 1);
        self.emit(Event::TokenCreated {
            obj: new,
            def,
            controller,
        });
        new
    }

    /// Whether the face-down permanent `id` would lose its card's abilities
    /// were it face up: worked out on a copy of the game with it so.
    #[cold]
    #[inline(never)]
    pub(super) fn loses_abilities_face_up(&self, id: ObjId) -> bool {
        let mut st = Box::new(self.clone());
        let o = &st.objects[id];
        let (old_flags, card) = (st.flags_of(o), st.face_up_def(id));
        st.count_sources(old_flags, false, false);
        st.face_down_count = st.face_down_count.saturating_sub(1);
        st.objects[id].def = card;
        let flags = st.flags_of(&st.objects[id]);
        let legend = st.legend_of(&st.objects[id]);
        st.count_sources(flags, legend, true);
        st.cbump();
        st.printed_abilities_lost(id)
    }

    /// CR 708.8: a face-down permanent turns face up as the card it is, or
    /// as what it copies (CR 708.10), still flipped if it was (CR 110.5c);
    /// megamorph adds a +1/+1 counter if its cost was `paid` (CR 702.37b).
    pub(super) fn turn_face_up(&mut self, id: ObjId, paid: bool) {
        let old_flags = self.flags_of(&self.objects[id]);
        let up = self.face_up_values(id);
        let card = self.shown_half(id, up.def);
        let mega = self.face_up_morph(id).is_some_and(|d| {
            matches!(
                self.pool.get(d).morph.as_deref(),
                Some((_, crate::card::MorphKind::Megamorph))
            )
        });
        self.count_sources(old_flags, false, false);
        self.face_down_count = self.face_down_count.saturating_sub(1);
        if let Some(s) = self.face_statuses.iter_mut().find(|s| s.obj == id) {
            s.under = None;
        }
        let o = &mut self.objects[id];
        o.def = card;
        o.except = up.except;
        o.sized = up.sized;
        self.turn_components_up(id, card);
        // CR 708.8: the copy effect applies as it turns up, so what it
        // copies has "as this is turned face up" abilities that apply too.
        let mut card = card;
        if self
            .pool
            .get(card)
            .enters_as_copy()
            .is_some_and(|(_, w)| w.face_up)
        {
            self.cbump();
            if !self.printed_abilities_lost(id) {
                self.turn_up_copying(id, card);
                card = self.objects[id].def;
            }
        }
        let (flags, legend) = (
            self.flags_of(&self.objects[id]),
            self.legend_of(&self.objects[id]),
        );
        self.count_sources(flags, legend, true);
        // "As this creature enters or is turned face up, it becomes your
        // choice of 5/1 or 1/5." (Aquamorph Entity): chosen as it turns
        // face up (CR 708.8).
        self.cbump();
        // CR 613.7f: a new timestamp.
        let t = self.tick();
        self.set_effect_timestamp(id, t);
        // CR 708.11: only an ability it has once face up applies: none
        // under Humility.
        let d = self.pool.get(card);
        let works = (d.choose_face_up
            || d.abilities
                .iter()
                .any(|a| matches!(a, crate::card::AbilityDef::AsTurnedFaceUp { .. })))
            && !self.printed_abilities_lost(id);
        let face_up_choice = {
            let d = self.pool.get(card);
            if works && d.choose_face_up {
                d.enters_choice()
            } else {
                None
            }
        };
        if let Some(k) = face_up_choice {
            let p = self.objects[id].controller;
            let ch = self.choose_kind(p, k, card);
            if let Some(o) = self.objects.get_mut(id) {
                o.chosen = ch;
            }
        }
        self.cbump();
        // CR 708.11: "As this creature is turned face up, put ... counters
        // on it", applied while it turns face up.
        let pool = std::sync::Arc::clone(&self.pool);
        // CR 614.1e, 614.16: a replacement effect, its controller's, puts
        // them, whatever turned it up: Doubling Season doubles them.
        let by = self.objects[id].controller;
        let outer = self.effect_controller.replace(by);
        let paying = std::mem::replace(&mut self.paying_cost, false);
        for a in &pool.get(card).abilities {
            if works && let crate::card::AbilityDef::AsTurnedFaceUp { kind, n } = a {
                let n = self.eval_num_of(*n, id, by);
                self.add_counters(id, *kind, n);
            }
        }
        if mega && paid {
            self.add_counters(id, CounterKind::PlusOnePlusOne, 1);
        }
        self.paying_cost = paying;
        self.effect_controller = outer;
        self.emit(Event::TurnedFaceUp { obj: id });
    }

    /// A card just exiled "face down" (CR 406.3): hidden from every player
    /// but `looker` with `ExileFace::Look` (the effect lets them look at
    /// it), until it leaves exile (a new object, face up, CR 400.7).
    pub(super) fn turn_face_down_in_exile(
        &mut self,
        id: ObjId,
        face: crate::card::ExileFace,
        looker: PlayerId,
    ) {
        if face == crate::card::ExileFace::Up {
            return;
        }
        let Some(o) = self.objects.get_mut(id) else {
            return;
        };
        if o.zone != Zone::Exile {
            return;
        }
        o.marks |= crate::state::OBJ_FACE_DOWN_EXILE;
        let by = self.this_way.as_ref().and_then(|w| w.resolving);
        let objects = &self.objects;
        self.exile_piles
            .retain(|(c, _)| *c != id && objects.get(*c).is_some_and(|o| o.zone == Zone::Exile));
        self.exile_piles.push((id, by.unwrap_or(id)));
        let o = &mut self.objects[id];
        o.revealed = if face == crate::card::ExileFace::Look {
            1 << looker.index().min(7)
        } else {
            0
        };
        // "You may look at cards exiled with this creature.", hideaway
        // (CR 702.75a): the controller of the permanent it is linked to.
        let sources: SmallVec<[ObjId; 2]> = self
            .linked_exiles
            .iter()
            .filter(|l| l.card == id)
            .map(|l| l.source)
            .collect();
        for s in sources {
            if let Some(so) = self.objects.get(s)
                && so.zone == Zone::Battlefield
                && self.lets_look_exiled(so.def)
            {
                let bit = 1 << so.controller.index().min(7);
                self.objects[id].revealed |= bit;
            }
        }
        // Face down it has no characteristics (CR 406.3a): what counts the
        // cards in exile counts them again (Crackling Drake).
        self.off_board_bump();
        self.sba_touch();
    }

    /// CR 406.4: `p` chooses one of `cands`, cards in exile: a face-down
    /// card they may not look at only by its pile, from which one is then
    /// taken at random. Each pile is offered as one face-down card. `None`
    /// for the last option with `done`, to choose nothing.
    pub(super) fn pick_exiled(
        &mut self,
        p: PlayerId,
        cands: &[ObjId],
        done: bool,
    ) -> Option<ObjId> {
        let mut options: Vec<crate::decision::Choice> = Vec::new();
        let mut groups: Vec<Vec<ObjId>> = Vec::new();
        let mut keys: Vec<Option<(ObjId, PlayerId)>> = Vec::new();
        for card in cands.iter().copied() {
            let object = &self.objects[card];
            let hidden = object.exiled_face_down() && !self.knows(p, card);
            let key = hidden.then(|| {
                let by = self.exile_piles.iter().find(|(c, _)| *c == card);
                (by.map_or(card, |pile| pile.1), object.owner)
            });
            if hidden && let Some(at) = keys.iter().position(|k| *k == key) {
                groups[at].push(card);
                continue;
            }
            options.push(crate::decision::Choice::Discard {
                card,
                def: if hidden {
                    self.pool.face_down(false)
                } else {
                    object.def
                },
            });
            groups.push(vec![card]);
            keys.push(key);
        }
        if done {
            options.push(crate::decision::Choice::Done);
        }
        let chosen = if options.len() == 1 {
            0
        } else {
            self.choose_mid(p, crate::decision::DecisionKind::ChooseCard, options)
        };
        let pile = groups.get(chosen)?;
        let at = if pile.len() == 1 {
            0
        } else {
            rand::Rng::random_range(&mut self.rng, 0..pile.len())
        };
        Some(pile[at])
    }

    /// Whether a permanent with this definition lets its controller look
    /// at the face-down cards exiled with it: "You may look at cards
    /// exiled with this creature." (`AbilityDef::PlayExiled::look`), or
    /// hideaway's "The player who controls the permanent that exiled this
    /// card may look at this card in the exile zone." (CR 702.75a).
    fn lets_look_exiled(&self, def: CardRef) -> bool {
        self.pool.get(def).abilities.iter().any(|a| match a {
            crate::card::AbilityDef::PlayExiled { look, .. } => *look,
            crate::card::AbilityDef::Triggered(t) => {
                matches!(
                    t.effects.as_slice(),
                    [crate::card::Effect::Hideaway { keyword: true, .. }]
                )
            }
            _ => false,
        })
    }

    /// CR 406.3, 702.75a: a permanent that lets its controller look at
    /// the face-down cards exiled with it has a new controller, who may
    /// look at them from now on (and, having looked, keeps knowing them
    /// while they stay exiled, whoever controls it later).
    pub(super) fn grant_exile_looks(&mut self, source: ObjId, to: PlayerId) {
        let Some(def) = self.objects.get(source).map(|o| o.def) else {
            return;
        };
        if !self.lets_look_exiled(def) {
            return;
        }
        let cards: SmallVec<[ObjId; 4]> = self
            .linked_exiles
            .iter()
            .filter(|l| l.source == source)
            .map(|l| l.card)
            .collect();
        let bit = 1 << to.index().min(7);
        for c in cards {
            if let Some(o) = self.objects.get_mut(c)
                && o.exiled_face_down()
            {
                o.revealed |= bit;
            }
        }
        self.bump();
    }

    /// CR 708.2a: a face-up permanent turned face down by an effect that
    /// lists no characteristics is a 2/2 face-down creature with no text
    /// (no ward, even if its card has disguise). It stays the same object,
    /// and what it was is kept beside it (`FaceStatus::under`);
    /// what anyone has looked at is forgotten.
    pub(super) fn turn_face_down(&mut self, id: ObjId) {
        let o = &self.objects[id];
        let (old_flags, legend) = (self.flags_of(o), self.legend_of(o));
        // CR 613.2b: the face-down status goes over any copy effect, which
        // is still there once it is face up. (Bestowed or made an Aura, it
        // is its card again.)
        let mut under = self.copiable(id);
        under.def = self.pool.aura_card(under.def).unwrap_or(under.def);
        let own = self.face_up_values(id);
        // "until this creature is turned face down" (Vesuvan Shapeshifter):
        // its own copy effect, whose exceptions it has, has ended.
        let card = self.objects[id].card;
        let ended = self
            .pool
            .get(card)
            .enters_as_copy()
            .is_some_and(|(_, w)| w.face_up)
            && self.excepts(under.except).any(|x| x == card);
        if under != own && !ended {
            self.face_status_mut(id).under = Some(under);
        }
        self.count_sources(old_flags, legend, false);
        let face_down = self.pool.face_down(false);
        let o = &mut self.objects[id];
        o.def = face_down;
        o.except = None;
        o.sized = crate::state::TokenSize::PRINTED;
        o.revealed = 0;
        self.turn_components_down(id);
        self.note_legend_shift(id);
        self.face_down_count += 1;
        self.turned_face_down.push(id);
        let flags = self.flags_of(&self.objects[id]);
        self.count_sources(flags, false, true);
        // CR 613.7f: a new timestamp.
        let t = self.tick();
        self.set_effect_timestamp(id, t);
        self.cbump();
    }

    /// CR 707: `id` becomes a copy of `of`, keeping `except`'s exceptions
    /// (CR 707.9b). Counters, damage, and attachments stay; the board
    /// counts follow the new definition.
    pub(super) fn become_copy(&mut self, id: ObjId, of: ObjId, except: Option<CardRef>) {
        let (def, was, sized, chosen) = {
            let o = &self.objects[of];
            (o.def, o.except, o.sized, o.chosen)
        };
        let x = self.except_over(except, was);
        let def = self.undesignated_def(def, Some(id));
        self.mark_copy(id);
        self.set_copy_def(id, def, x, sized);
        self.mark_back_copy(id);
        self.objects[id].chosen = self.copied_choice(def, chosen);
        if !self.merged.is_empty() {
            self.inherit_merged(of, id);
        }
        self.renew_abilities(id);
        self.copy_maker(of, id);
        self.emit(Event::BecameCopy { obj: id, of: def });
    }

    /// What a permanent that becomes a copy of `def` has chosen, `chosen`
    /// being what the copied object did: nothing was chosen for the
    /// abilities it copied, and a choice made for its own isn't used by them
    /// (CR 607.2d). But the power and toughness "as this enters, it becomes
    /// your choice of ..." set are copiable values (CR 707.2).
    pub(super) fn copied_choice(
        &self,
        def: CardRef,
        chosen: crate::state::Chosen,
    ) -> crate::state::Chosen {
        if self.pool.get(def).choice_copied {
            chosen
        } else {
            crate::state::Chosen::None
        }
    }

    /// `id` just became a copy (CR 707.2): the abilities it copied are new
    /// ones, though it copied the same object before, so "activate only
    /// once each turn", "activate only once" (exhaust), "triggers only once
    /// each turn" and the like start over for them (the rulings of Lazav,
    /// the Multifarious). Not for those the copy's exceptions give or
    /// other effects grant, nor what belongs to the permanent: a loyalty
    /// ability activated (CR 606.3), having attacked, its counters.
    pub(super) fn renew_abilities(&mut self, id: ObjId) {
        let used = self.activated_once.iter().any(|x| x.0 == id)
            || self.activated_ever.iter().any(|x| x.0 == id)
            || self.limited_this_turn.iter().any(|x| x.0 == id)
            || self.done_this_turn.iter().any(|x| x.0 == id)
            || self.resolved_this_turn.iter().any(|x| x.0 == id)
            || self.grave_types_used.iter().any(|x| x.0 == id)
            || self.modes_chosen.iter().any(|x| x.0 == id);
        if !used {
            return;
        }
        let o = &self.objects[id];
        let kept: SmallVec<[AbilityId; 4]> = self
            .excepts(o.except)
            .flat_map(|x| self.pool.get(x).except_ability_ids.iter().copied())
            .collect();
        let copied: SmallVec<[AbilityId; 8]> = self
            .base_characteristics(o)
            .abilities
            .iter()
            .copied()
            .filter(|a| !kept.contains(a))
            .collect();
        let old = |o: ObjId, a: AbilityId| o != id || !copied.contains(&a);
        self.activated_once.retain(|x| old(x.0, x.1));
        self.activated_ever.retain(|x| old(x.0, x.1));
        self.borrowed_uses.retain(|x| old(x.by, x.ability));
        self.limited_this_turn.retain(|x| old(x.0, x.1));
        self.done_this_turn.retain(|x| old(x.0, x.1));
        self.resolved_this_turn.retain(|x| old(x.0, x.1));
        self.grave_types_used.retain(|x| old(x.0, x.1));
        self.modes_chosen.retain(|x| old(x.0, x.1));
        self.cbump();
    }

    /// What an object copying `def` becomes, without the designations that
    /// aren't copiable and that a definition here stands for; those of
    /// `own`, the copying object as it was, stay with it (`None` for a new
    /// token). CR 709.5b-d: a copy of a Room has both its halves but not
    /// its unlocked doors. CR 716.2, 719.3: a copy of a Class is level 1
    /// and a copy of a Case isn't solved, but a solved Case that becomes a
    /// copy of another Case stays solved. CR 710.1: a copy of a flip card
    /// is that card, unflipped: `set_copy_def` puts the copying object's
    /// own status over it.
    pub(super) fn undesignated_def(&self, def: CardRef, own: Option<ObjId>) -> CardRef {
        // CR 707.2: a bestowed permanent, or one an effect made an Aura
        // (Lightform, a Licid), is copied as what its card is: the effect
        // that changed its types isn't copied.
        let def = self.pool.unchanged_text(def);
        let def = self.pool.aura_card(def).unwrap_or(def);
        // CR 707.2, 110.5a: status isn't copied: the copy of a flipped
        // permanent isn't flipped, that of a face-down one is face up.
        let def = self.pool.flip_card(def).unwrap_or(def);
        let def = self.pool.face_up_copy(def);
        let d = self.pool.get(def);
        if !d.stages.is_empty() {
            return own.map_or(d.stages[0], |id| self.staged(def, id));
        }
        let Some(d) = d.doors.as_deref() else {
            return def;
        };
        if def == d.root {
            return def;
        }
        d.def_for(own.map_or([false, false], |id| self.doors_unlocked_on(id)))
    }

    /// The unlocked designations of `id` (CR 709.5c), a Room or a permanent
    /// that was one before a copy effect: its definition's, or those noted
    /// as it stopped being a Room (`GameState::doors_kept`).
    fn doors_unlocked_on(&self, id: ObjId) -> [bool; 2] {
        let def = self.copiable(id).def;
        if let Some(d) = self.pool.get(def).doors.as_deref() {
            return d.unlocked(def);
        }
        self.doors_kept
            .iter()
            .find(|k| k.0 == id)
            .map_or([false, false], |k| k.1)
    }

    /// CR 611.2b: the copy effects whose duration ends now (`None`: "until
    /// end of turn", at cleanup; `Some(p)`: "until your next turn", as
    /// `p`'s turn begins): each permanent still the same object, and
    /// still that copy, gets back the values it had.
    #[cold]
    #[inline(never)]
    pub(super) fn end_temp_copies(&mut self, next_turn_of: Option<PlayerId>) {
        self.end_temp_copies_where(|_, t| {
            t.next_turn_of == next_turn_of && t.linked.is_none() && !t.end_step
        });
    }

    /// "until the next end step": the copy effects ending as an end step
    /// begins.
    #[cold]
    #[inline(never)]
    pub(super) fn end_step_copies(&mut self) -> bool {
        self.end_temp_copies_where(|_, t| t.end_step)
    }

    /// CR 611.2b: the copy effects lasting while their source is on the
    /// battlefield ("until this Aura leaves the battlefield") or attached
    /// to the copy ("for as long as this Equipment remains attached to
    /// it") whose source no longer is; checked by `settle_linked_copies`
    /// and with the state-based actions. Whether any ended.
    #[cold]
    #[inline(never)]
    pub(super) fn expire_linked_copies(&mut self) -> bool {
        self.end_temp_copies_where(|st, t| {
            let Some((src, attached)) = t.linked else {
                return false;
            };
            !st.objects.get(src).is_some_and(|o| {
                o.zone == Zone::Battlefield && (!attached || o.attached_to == Some(t.obj))
            })
        })
    }

    /// The copy effects that depend on an attachment or on their source
    /// being there start and end as it does, not at the next check of
    /// state-based actions (CR 611.3a, 611.2b): called as a permanent has
    /// left the battlefield or become attached. Not while others are still
    /// leaving in the same event (`GameState::lookback`): a creature dying
    /// with its Metamorphic Alteration dies as the copy (its ruling).
    #[inline]
    pub(super) fn settle_linked_copies(&mut self) {
        if self.temp_copies.is_empty() && !self.copies_locked() || self.lookback.is_some() {
            return;
        }
        self.expire_linked_copies();
        if self.copies_locked() {
            self.apply_locked_copies();
        }
    }

    /// "Enchanted creature is a copy of the chosen creature."
    /// (Metamorphic Alteration): what each such Aura is attached to by now
    /// has the values locked in as it entered (CR 707.2), until the Aura is
    /// no longer attached to it (`expire_linked_copies`). An Aura that lost
    /// its abilities goes on doing this: copy effects apply before those
    /// that remove abilities (CR 613.1a, 613.1f, 613.6). Whether any
    /// changed.
    #[cold]
    #[inline(never)]
    pub(super) fn apply_locked_copies(&mut self) -> bool {
        let there = |st: &Self, id: ObjId| {
            st.objects
                .get(id)
                .is_some_and(|o| matches!(o.zone, Zone::Battlefield | Zone::PhasedOut))
        };
        let mut locked = std::mem::take(&mut self.one_offs.get_or_insert_default().locked_copies);
        locked.retain(|(aura, ..)| there(self, *aura));
        let mut any = false;
        for (aura, values, chosen) in &locked {
            let Some(host) = self.objects[*aura].attached_to else {
                continue;
            };
            if self.objects[*aura].zone != Zone::Battlefield
                || !self
                    .objects
                    .get(host)
                    .is_some_and(|o| o.zone == Zone::Battlefield)
                || self
                    .temp_copies
                    .iter()
                    .any(|t| t.obj == host && t.linked == Some((*aura, true)))
            {
                continue;
            }
            let before = self.before_copy(host);
            let def = self.undesignated_def(values.def, Some(host));
            self.mark_copy(host);
            self.set_copy_def(host, def, values.except, values.sized);
            self.mark_back_copy(host);
            self.objects[host].chosen = self.copied_choice(def, *chosen);
            self.renew_abilities(host);
            self.emit(Event::BecameCopy { obj: host, of: def });
            self.temp_copy(host, before, None, Some((*aura, true)), false);
            any = true;
        }
        self.one_offs.get_or_insert_default().locked_copies = locked;
        any
    }

    /// End the copy effects `ends` picks; whether any did.
    fn end_temp_copies_where(
        &mut self,
        ends: impl Fn(&GameState, &crate::state::TempCopy) -> bool,
    ) -> bool {
        // Each with how many of those going on began before it.
        let mut ending: SmallVec<[(crate::state::TempCopy, usize); 2]> = SmallVec::new();
        let all = std::mem::take(&mut self.temp_copies);
        for t in all {
            if ends(self, &t) {
                ending.push((t, self.temp_copies.len()));
            } else {
                self.temp_copies.push(t);
            }
        }
        let any = !ending.is_empty();
        // The latest first, so an earlier copy's values come back last.
        for (t, earlier) in ending.into_iter().rev() {
            // A later copy effect made over this one goes on: once it ends,
            // the permanent goes back to what it was before this one.
            if let Some(over) = self.temp_copies[earlier..]
                .iter_mut()
                .find(|l| l.obj == t.obj && l.def == t.copied)
            {
                over.def = t.def;
                over.except = t.except;
                over.sized = t.sized;
                over.chosen = t.chosen;
                over.own = t.own;
                continue;
            }
            // A copy of a Class or Case may have gained a level or been
            // solved since, and it keeps that; one of a Room may have had a
            // door unlocked or locked (CR 709.5).
            let now = self
                .objects
                .get(t.obj)
                // Also while it is phased out (CR 702.26f), and for a card
                // another was put over (CR 730.2a).
                .filter(|o| matches!(o.zone, Zone::Battlefield | Zone::PhasedOut))
                .map(|_| self.copiable(t.obj).def)
                .filter(|now| {
                    let copied = self.pool.get(t.copied);
                    *now == t.copied
                        || copied.stages.contains(now)
                        || copied
                            .doors
                            .as_deref()
                            .is_some_and(|d| self.pool.get(*now).doors.as_deref() == Some(d))
                });
            if now.is_some() {
                // It keeps the level, or being solved, and the unlocked
                // doors it has by now, which aren't the copy effect's.
                let def = if self.pool.get(t.def).doors.is_some() {
                    self.undesignated_def(t.def, Some(t.obj))
                } else {
                    self.staged(t.def, t.obj)
                };
                self.carry_uses(t.obj, t.def, def);
                let shown = self.objects[t.obj].def;
                // A double-faced permanent is itself again, with the face up
                // that is by now (CR 712.9's example).
                let mut def = def;
                if t.own
                    && let Some(s) = self.face_statuses.iter_mut().find(|s| s.obj == t.obj)
                {
                    s.copy = false;
                    let back = s.back_up;
                    let card = self.objects[t.obj].card;
                    if self.pool.is_double_faced(def)
                        && let Some(b) = self.pool.get(card).faces.first()
                    {
                        def = if back { *b } else { card };
                    }
                }
                let linked = !self.linked_exiles.is_empty();
                if linked && !self.keeps_abilities(self.objects[t.obj].except) {
                    self.shelve_links(t.obj, None);
                }
                self.set_copy_def(t.obj, def, t.except, t.sized);
                self.objects[t.obj].chosen = t.chosen;
                if !self.merged.is_empty() {
                    self.merged_copy_ended(t.obj, shown);
                }
                if linked {
                    self.unshelve_links(t.obj, t.def);
                }
            }
        }
        any
    }

    /// The entry of `id` in `face_statuses`, made if it has none.
    pub(crate) fn face_status_mut(&mut self, id: ObjId) -> &mut crate::state::FaceStatus {
        let i = self
            .face_statuses
            .iter()
            .position(|s| s.obj == id)
            .unwrap_or_else(|| {
                self.face_statuses.push(crate::state::FaceStatus {
                    obj: id,
                    flipped: false,
                    copy: false,
                    back_up: false,
                    single: false,
                    turned_over: 0,
                    under: None,
                });
                self.face_statuses.len() - 1
            });
        &mut self.face_statuses[i]
    }

    /// Whether the double-faced permanent `id` is a copy of something else.
    pub(super) fn is_copy(&self, id: ObjId) -> bool {
        self.face_status(id).is_some_and(|s| s.copy)
    }

    /// `id` is about to become a copy, or to enter as one: a double-faced
    /// permanent keeps which of its own faces is up beside it.
    pub(super) fn mark_copy(&mut self, id: ObjId) {
        let o = &self.objects[id];
        if !self.pool.is_double_faced(o.card) || self.is_copy(id) {
            return;
        }
        let shown = self.pool.unchanged_text(o.def);
        let back = self.pool.get(o.card).faces.first() == Some(&shown);
        let s = self.face_status_mut(id);
        s.copy = true;
        s.back_up = back;
    }

    /// The copiable values of `id` apart from its status (CR 110.5a,
    /// 707.3): a flipped permanent's unflipped card, and under a face-down
    /// one what it is face up.
    pub(super) fn copiable(&self, id: ObjId) -> crate::state::Copiable {
        let o = &self.objects[id];
        if matches!(o.zone, Zone::Battlefield | Zone::PhasedOut) && self.pool.is_face_down(o.def) {
            return self.face_up_values(id);
        }
        // Nor is a text change copied (CR 707.2).
        let def = self.pool.unchanged_text(o.def);
        crate::state::Copiable {
            def: self.pool.flip_card(def).unwrap_or(def),
            except: o.except,
            sized: o.sized,
        }
    }

    /// What `temp_copy` is told of `id`, read before it becomes a copy: the
    /// values to go back to, whether they are a double-faced card's own, and
    /// the choice made for it.
    pub(super) fn before_copy(
        &self,
        id: ObjId,
    ) -> (crate::state::Copiable, bool, crate::state::Chosen) {
        let o = &self.objects[id];
        let own = self.pool.is_double_faced(o.card) && !self.is_copy(id);
        (self.copiable(id), own, o.chosen)
    }

    /// `id` has just become a copy for a while: `before` comes back once
    /// that ends (`TempCopy`).
    pub(super) fn temp_copy(
        &mut self,
        id: ObjId,
        (before, own, chosen): (crate::state::Copiable, bool, crate::state::Chosen),
        next_turn_of: Option<PlayerId>,
        linked: Option<(ObjId, bool)>,
        end_step: bool,
    ) {
        let copied = self.copiable(id).def;
        self.temp_copies.push(crate::state::TempCopy {
            obj: id,
            def: before.def,
            except: before.except,
            sized: before.sized,
            chosen,
            copied,
            own,
            next_turn_of,
            linked,
            end_step,
        });
    }

    /// Whether a copy effect with the exceptions `x` leaves the permanent
    /// abilities of its own ("except it has this ability").
    fn keeps_abilities(&self, x: Option<CardRef>) -> bool {
        self.excepts(x)
            .any(|x| !self.pool.get(x).except_ability_ids.is_empty())
    }

    /// CR 607.5: the abilities a copy effect gives `id` aren't linked to any
    /// it had before, nor those it had to these: what it exiled until now
    /// isn't "exiled with" it (Mirage Mirror, twice an Unlicensed Hearse).
    /// `back` is the definition that had the abilities, for
    /// `unshelve_links`.
    fn shelve_links(&mut self, id: ObjId, back: Option<CardRef>) {
        for l in &mut self.linked_exiles {
            if l.source == id {
                l.source = ObjId::default();
                l.shelved = Some((id, back));
            }
        }
        self.off_board_bump();
    }

    /// The copy effect on `id` has ended: it has the abilities of `def`
    /// again, and what they exiled.
    fn unshelve_links(&mut self, id: ObjId, def: CardRef) {
        for l in &mut self.linked_exiles {
            if l.shelved == Some((id, Some(def))) {
                l.source = id;
                l.shelved = None;
            }
        }
        self.off_board_bump();
    }

    /// Give `id` the copiable values of `def` with `x`'s exceptions (and
    /// an X/X token's X, `sized`), as a copy effect does or as one ends:
    /// what it exiled isn't linked to the abilities it has now (CR 607.5).
    pub(super) fn set_copy_def(
        &mut self,
        id: ObjId,
        def: CardRef,
        x: Option<CardRef>,
        sized: crate::state::TokenSize,
    ) {
        if !self.linked_exiles.is_empty() && !self.keeps_abilities(x) {
            self.shelve_links(id, Some(self.copiable(id).def));
        }
        // CR 709.5c: a permanent's unlocked designations outlast its being
        // a Room.
        if self.pool.get(self.copiable(id).def).doors.is_some()
            && self.pool.get(def).doors.is_none()
        {
            let unlocked = self.doors_unlocked_on(id);
            self.doors_kept.retain(|k| k.0 != id);
            self.doors_kept.push((id, unlocked));
        }
        self.show_def(id, def, x, sized);
    }

    /// `id` has the values of `def` with `x`'s exceptions (and
    /// an X/X token's X, `sized`), as its status modifies them (CR 707.3):
    /// a flipped permanent has a flip card's flipped half, and a face-down
    /// one stays as it is, to be that once it is face up (CR 708.10).
    pub(super) fn show_def(
        &mut self,
        id: ObjId,
        def: CardRef,
        x: Option<CardRef>,
        sized: crate::state::TokenSize,
    ) {
        let o = &self.objects[id];
        if matches!(o.zone, Zone::Battlefield | Zone::PhasedOut) && self.pool.is_face_down(o.def) {
            self.face_status_mut(id).under = Some(crate::state::Copiable {
                def,
                except: x,
                sized,
            });
            self.note_legend_shift(id);
            self.cbump();
            return;
        }
        // One that is phased out isn't counted (`phase_in` does).
        let counted = o.zone != Zone::PhasedOut;
        let def = self.shown_half(id, def);
        let (old_flags, old_legend) = {
            let o = &self.objects[id];
            (self.flags_of(o), self.legend_of(o))
        };
        if counted {
            self.count_sources(old_flags, old_legend, false);
        }
        let o = &mut self.objects[id];
        o.def = def;
        o.except = x;
        o.sized = sized;
        let (flags, legend) = {
            let o = &self.objects[id];
            (self.flags_of(o), self.legend_of(o))
        };
        // A copy of a legend may end, or one stop being a copy.
        self.legends |= legend;
        self.legends_shift |= legend || old_legend;
        self.note_legend_shift(id);
        if counted {
            self.count_sources(flags, legend, true);
        }
        self.cbump();
    }

    /// CR 701.21: sacrifice a permanent. Indestructible does not matter.
    /// "Spells and abilities your opponents control can't cause you to
    /// sacrifice permanents." (Sigarda, Host of Herons; CR 101.2, 701.21):
    /// whether what is resolving is an opponent's and `who` has that. Not
    /// even by choice, their rulings say ("unless you sacrifice ...").
    pub(super) fn sacrifice_barred(&self, who: PlayerId) -> bool {
        self.player_static_sources > 0
            && self
                .this_way
                .as_ref()
                .and_then(|l| l.controller)
                .is_some_and(|c| c != who)
            && (self.has_player_static(who, crate::card::PlayerStaticKind::NoOpponentSacrifice)
                || self.has_player_static(
                    who,
                    crate::card::PlayerStaticKind::NoOpponentDiscardOrSacrifice,
                ))
    }

    pub(super) fn sacrifice(&mut self, id: ObjId) {
        let Some(o) = self.objects.get(id) else {
            return;
        };
        if o.zone != Zone::Battlefield || !self.can_be_sacrificed(id) {
            return;
        }
        let (def, who) = (o.def, o.controller);
        if self.sacrifice_barred(who) {
            return;
        }
        // "If you've sacrificed an artifact this turn".
        // "the number of permanents you've sacrificed this turn".
        let ch = self.characteristics(id);
        let types = ch.as_ref().map_or(crate::card::TypeSet::EMPTY, |c| c.types);
        // "If you've sacrificed a Food this turn": as it last existed.
        if let Some(ch) = ch {
            self.sacrificed_this_turn.push((id, who, ch));
        }
        self.log_typed(TurnEvent::Sacrificed, who, types);
        self.emit(Event::Sacrificed { obj: id, def });
        // "If the modified creature was sacrificed": judged now, while its
        // Equipment and Auras are still attached (CR 700.9).
        let modified = self.this_way.is_some()
            && self.modified(
                id,
                |a| {
                    self.characteristics(a)
                        .is_some_and(|c| c.has_subtype(crate::card::Subtype::EQUIPMENT))
                },
                |a| {
                    self.characteristics(a)
                        .is_some_and(|c| c.has_subtype(crate::card::Subtype::AURA))
                },
            );
        self.move_object(id, Zone::Graveyard, true);
        self.note_moved_how(id, true);
        if modified
            && let Some(m) = self
                .this_way
                .as_mut()
                .and_then(|l| l.moved.iter_mut().rev().find(|m| m.old == id))
        {
            m.modified = true;
        }
    }

    /// Mark the zone change of `id` just logged "this way" as a sacrifice
    /// or a destruction (`Moved::sacrificed`).
    fn note_moved_how(&mut self, id: ObjId, sacrificed: bool) {
        if let Some(m) = self
            .this_way
            .as_mut()
            .and_then(|l| l.moved.iter_mut().rev().find(|m| m.old == id))
        {
            if sacrificed {
                m.sacrificed = true;
            } else {
                m.destroyed = true;
            }
        }
    }

    /// Put `id` into its owner's library at `place`. Where the owner has a
    /// choice ("on their choice of the top or bottom", "second from the
    /// top or on the bottom"), they make it as the object moves.
    pub(super) fn put_in_library(&mut self, id: ObjId, place: crate::card::LibraryPlace) {
        use crate::card::LibraryPlace;
        let Some(o) = self.objects.get(id) else {
            return;
        };
        let (owner, def, from) = (o.owner, o.def, o.zone);
        // CR 704.5e, 707.10a: a copy of a spell ceases to exist off the
        // stack; it is no card for the library.
        // One cast with flashback is exiled instead (CR 702.34a), with no
        // place in the library to choose. The library is shuffled all the
        // same (CR 701.24d).
        if o.zone == Zone::Stack && (o.cast.copy() || self.flashback_exiles(id, o)) {
            if o.cast.copy() {
                self.remove_from_game(id);
            } else {
                self.move_object(id, Zone::Exile, true);
            }
            if place == LibraryPlace::Shuffle {
                self.shuffle_library(owner);
            }
            return;
        }
        let choose = |s: &mut Self| {
            s.choose_mid(
                owner,
                crate::decision::DecisionKind::TopOrBottom { def },
                vec![
                    crate::decision::Choice::Accept,
                    crate::decision::Choice::Decline,
                ],
            ) == 0
        };
        // `n`th from the top, or `None` for the bottom.
        let depth = match place {
            // `BeneathTop` is counted before it gets here (`apply_effect`).
            LibraryPlace::Top | LibraryPlace::Shuffle | LibraryPlace::BeneathTop(_) => Some(1),
            LibraryPlace::Bottom => None,
            LibraryPlace::FromTop(n) => Some(n),
            // Chosen by the effect's controller before this (`apply_effect`);
            // the owner if it gets here.
            LibraryPlace::TopOrBottom | LibraryPlace::ChosenTopOrBottom => {
                choose(self).then_some(1)
            }
            LibraryPlace::FromTopOrBottom(n) => choose(self).then_some(n),
        };
        let new = self.move_object(id, Zone::Library, depth.is_some());
        if !self
            .objects
            .get(new)
            .is_some_and(|o| o.zone == Zone::Library)
        {
            return;
        }
        if place == LibraryPlace::Shuffle {
            self.shuffle_library(owner);
            return;
        }
        // Its owner put it there from their hand (Brainstorm) and knows it.
        if from == Zone::Hand {
            self.objects[new].revealed |= 1 << owner.index().min(7);
        }
        // CR 401.7: "Nth from the top" of a library with fewer than N-1
        // other cards is the bottom.
        if let Some(n) = depth
            && n > 1
        {
            // CR 730.3a, 712.21a: all the cards of a merged or melded
            // permanent go there, in the order they are in.
            let mut cards = self.merged_siblings(&[], new);
            cards.push(new);
            let lib = &mut self.player_mut(owner).library;
            let (block, mut rest): (Vec<ObjId>, Vec<ObjId>) =
                lib.iter().copied().partition(|c| cards.contains(c));
            let at = rest.len().saturating_sub(usize::from(n) - 1);
            rest.splice(at..at, block);
            *lib = rest;
            self.bump();
        }
    }

    /// `shuffle_library` as part of an event that may also have put cards
    /// on the top or bottom of that library (CR 701.24g): all but those are
    /// shuffled, and they stay there. `shuffled` is the card this shuffle
    /// is for.
    pub(super) fn shuffle_library_around(&mut self, p: PlayerId, shuffled: Option<ObjId>) {
        self.placed_together
            .retain(|(_, new, _)| Some(*new) != shuffled);
        let lookback = self.lookback.as_deref().unwrap_or_default();
        let held: SmallVec<[(ObjId, bool); 2]> = self
            .player(p)
            .library
            .iter()
            .filter_map(|id| {
                self.placed_together
                    .iter()
                    .find(|(old, new, _)| new == id && lookback.iter().any(|l| l.id == *old))
                    .map(|(_, new, top)| (*new, *top))
            })
            .collect();
        self.player_mut(p)
            .library
            .retain(|id| !held.iter().any(|(h, _)| h == id));
        self.shuffle_library(p);
        let lib = &mut self.player_mut(p).library;
        let bottom = held.iter().filter(|(_, top)| !top).map(|(id, _)| *id);
        lib.splice(0..0, bottom);
        lib.extend(held.iter().filter(|(_, top)| *top).map(|(id, _)| *id));
        self.bump();
    }

    pub(super) fn shuffle_library(&mut self, p: PlayerId) {
        let mut lib = std::mem::take(&mut self.player_mut(p).library);
        lib.shuffle(&mut self.rng);
        // Nobody knows where a card is in a shuffled library (CR 701.24).
        for id in &lib {
            self.objects[*id].revealed = 0;
        }
        // A token shuffled away isn't a card and isn't kept in the library
        // (CR 111.7): nothing later in the resolution reveals, draws or
        // counts it (the rulings of Warp World and Lich's Mirror).
        let tokens: SmallVec<[ObjId; 4]> = lib
            .iter()
            .copied()
            .filter(|id| self.objects[*id].kind == ObjKind::Token)
            .collect();
        self.player_mut(p).library = lib;
        for t in tokens {
            self.remove_from_game(t);
        }
        self.bump();
        // "Whenever an opponent shuffles their library" (CR 701.24).
        self.emit(Event::Acted {
            player: p,
            obj: None,
            action: crate::card::KeywordAction::Shuffle,
            n: 1,
        });
    }

    /// `p` rolls a `sides`-sided die (CR 706.1a): a result from 1 to
    /// `sides`, equally likely, from the game's random number generator
    /// (as a shuffle draws on it, so a game replays from its seed and a
    /// search resamples it with the hidden cards, `GameState::determinize`).
    pub(super) fn roll_die(&mut self, p: PlayerId, sides: u8) -> u8 {
        let mut result = rand::Rng::random_range(&mut self.rng, 1..=sides.max(1));
        // "instead roll that many dice plus one and ignore the lowest
        // roll" (CR 706.6): one more die for each such ability, the
        // highest kept.
        if self.player_static_sources > 0 {
            let extra = self
                .player_statics()
                .filter(|(who, k)| *who == p && *k == crate::card::PlayerStaticKind::DiceAdvantage)
                .count();
            for _ in 0..extra {
                result = result.max(rand::Rng::random_range(&mut self.rng, 1..=sides.max(1)));
            }
        }
        self.emit(Event::RolledDie {
            player: p,
            sides,
            result,
        });
        result
    }

    /// Reveal a card in a hand (CR 701.20a): every player has seen it,
    /// and knows it until it moves (`GameObject::revealed`). Anything not
    /// in a hand is only announced.
    pub(super) fn reveal_in_hand(&mut self, id: ObjId) {
        let Some(o) = self.objects.get_mut(id) else {
            return;
        };
        if o.zone == Zone::Hand {
            o.revealed = u8::MAX;
        }
        let def = o.def;
        self.emit(Event::Revealed { obj: id, def });
    }

    /// The cards in a hand an ability keeps revealed (Telepathy) have been
    /// seen: they stay known in it when the ability is gone.
    #[cold]
    pub(super) fn note_shown_hands(&mut self) {
        let shown: SmallVec<[PlayerId; 4]> = self
            .players_in_game()
            .filter(|p| self.hands_revealed(*p))
            .collect();
        for p in shown {
            for i in 0..self.player(p).hand.len() {
                let id = self.player(p).hand[i];
                self.objects[id].revealed = u8::MAX;
            }
        }
    }

    /// "Target player reveals their hand" (CR 701.20a): every card in it
    /// is known to every player until it moves.
    pub(super) fn reveal_hand(&mut self, p: PlayerId) {
        for i in 0..self.player(p).hand.len() {
            let id = self.player(p).hand[i];
            self.objects[id].revealed = u8::MAX;
        }
        self.emit(Event::RevealedHand { player: p });
    }

    /// Draw a card (CR 121.1), subject to replacement effects (CR 614.11):
    /// the card drawn, if nothing replaced the draw (not one drawn by what
    /// replaced it).
    pub(super) fn draw(&mut self, p: PlayerId) -> Option<ObjId> {
        // "Players can't draw cards." (CR 101.2): nothing to replace.
        if self.cant_draw(p) {
            return None;
        }
        if self.dredge_cards > 0 && self.dredge(p) {
            return None;
        }
        self.propose(Proposed::Draw { player: p })
    }

    /// Dredge (CR 702.52a): instead of drawing, `p` may mill N cards and
    /// return a card with dredge N from their graveyard to their hand, if
    /// their library has at least N cards (CR 702.52b). Asked before other
    /// replacement effects of the draw, and again after each that leaves a
    /// draw (`dredge_instead`). Whether they did.
    #[cold]
    #[inline(never)]
    pub(super) fn dredge(&mut self, p: PlayerId) -> bool {
        use crate::decision::{Choice, DecisionKind};
        let library = self.player(p).library.len();
        // "Land cards in your graveyard have dredge 2." (The Necrobloom):
        // the greatest such N among `p`'s permanents.
        let land = self
            .permanents_of(p)
            .map(|id| (id, self.pool.get(self.objects[id].def).land_dredge))
            // CR 613.1f: not one that has lost its abilities (Dress Down).
            .filter(|(id, n)| *n > 0 && !self.printed_abilities_lost(*id))
            .map(|(_, n)| n)
            .max()
            .unwrap_or(0);
        let dredge_of = |s: &Self, id: ObjId| {
            let o = &s.objects[id];
            let n = s.pool.get(o.def).dredge;
            if land > 0
                && s.base_characteristics(o)
                    .types
                    .contains(crate::card::CardType::Land)
            {
                n.max(land)
            } else {
                n
            }
        };
        let mut options = vec![Choice::Done];
        for id in &self.player(p).graveyard {
            let o = &self.objects[*id];
            let n = dredge_of(self, *id);
            if n > 0 && usize::from(n) <= library {
                options.push(Choice::Discard {
                    card: *id,
                    def: o.def,
                });
            }
        }
        if options.len() == 1 {
            return false;
        }
        let k = self.choose_mid(p, DecisionKind::ChooseCard, options.clone());
        let Choice::Discard { card, .. } = options[k] else {
            return false;
        };
        self.mill(p, u32::from(dredge_of(self, card)));
        if self
            .objects
            .get(card)
            .is_some_and(|o| o.zone == Zone::Graveyard)
        {
            self.move_object(card, Zone::Hand, false);
        }
        true
    }

    fn draw_now(&mut self, p: PlayerId) -> Option<ObjId> {
        if let Some(top) = self.player(p).library.last().copied() {
            // CR 701.20a: whoever had seen the top card (Delver of Secrets
            // revealed it) knows it in the hand it goes to.
            let seen = self.objects[top].revealed;
            let new = self.move_object(top, Zone::Hand, false);
            self.drawn_this_turn.push(new);
            // Drawn "this way" (`ThisWay::Drawn`).
            if let Some(m) = self
                .this_way
                .as_mut()
                .and_then(|log| log.moved.iter_mut().rev().find(|m| m.old == top))
            {
                m.drawn = true;
            }
            if let Some(o) = self.objects.get_mut(new)
                && o.zone == Zone::Hand
            {
                o.revealed |= seen;
            }
            self.log_event(TurnEvent::Drew, p, 1);
            // The move bumped before the count changed ("as long as you've
            // drawn two or more cards this turn"): drop the cache before
            // anything below reads characteristics.
            if self.turn_static_sources > 0 {
                self.cbump();
            }
            // CR 702.94a: the first card drawn this turn, with miracle, is
            // revealed (always: revealing costs nothing), and its trigger
            // lets its owner cast it for the miracle cost.
            let first = self.tallied(TurnEvent::Drew, p) == 1;
            if first
                && let Some(o) = self.objects.get(new)
                && o.zone == Zone::Hand
            {
                let def = o.def;
                let ability = self.pool.builtin(crate::card::Builtin::Miracle);
                if self.pool.get(def).miracle.is_some() {
                    self.objects[new].revealed = u8::MAX;
                    self.queue_builtin(p, ability, new, def);
                }
                // One a permanent gives cards in hand: another ability, its
                // cost fixed now.
                if self.card_grants_live()
                    && let Some(cost) = self.granted_miracle(new).cloned()
                {
                    self.objects[new].revealed = u8::MAX;
                    self.exile_casts
                        .get_or_insert_with(Box::default)
                        .miracle_granted
                        .push((new, cost, false));
                    self.queue_builtin(p, ability, new, def);
                    if let Some(t) = self.pending_triggers.last_mut() {
                        t.ability.trigger_amount = 1;
                    }
                }
            }
            if first && self.reveals_first_draw(p, new, false) {
                self.reveal_in_library(new);
            }
            if self.pool.one_off_statics && self.reveals_every_draw(p) {
                self.reveal_in_library(new);
            }
            if first && self.dredge_cards > 0 {
                self.may_reveal_first_draw(p, new);
            }
            self.emit(Event::Draw {
                player: p,
                card: new,
            });
            Some(new)
        } else {
            self.player_mut(p).drew_from_empty_library = true;
            self.sba_touch();
            self.emit(Event::DrawFromEmptyLibrary { player: p });
            None
        }
    }

    /// "You may reveal the first card you draw each turn as you draw it."
    /// (God-Eternal Kefnet): asked for an instant or sorcery card only, as
    /// revealing another does nothing; one all players know already is
    /// revealed without asking. One answer serves every such permanent: the
    /// ability of each lets the player cast its copy or not.
    #[cold]
    #[inline(never)]
    fn may_reveal_first_draw(&mut self, p: PlayerId, card: ObjId) {
        use crate::decision::{Choice, DecisionKind};
        let Some(o) = self.objects.get(card).filter(|o| o.zone == Zone::Hand) else {
            return;
        };
        let (def, known) = (o.def, o.revealed == u8::MAX);
        let types = self.base_characteristics(o).types;
        if known
            || !(types.contains(crate::card::CardType::Instant)
                || types.contains(crate::card::CardType::Sorcery))
            || !self.reveals_first_draw(p, card, true)
        {
            return;
        }
        // The player sees what they decide about.
        self.objects[card].revealed |= 1 << p.index().min(7);
        let k = self.choose_mid(
            p,
            DecisionKind::YouMay { def },
            vec![Choice::Accept, Choice::Decline],
        );
        if k == 0 {
            self.reveal_in_library(card);
        }
    }

    /// Whether a permanent of `p`'s reveals the first card they draw in
    /// this turn, just drawn (`TriggerSpec::RevealsFirstDraw`): whatever
    /// the card is; or (`may`) lets them reveal it.
    fn reveals_first_draw(&self, p: PlayerId, card: ObjId, may: bool) -> bool {
        // Gated like the trigger itself: something watches draws.
        self.any_trigger_sources(&Event::Draw { player: p, card })
            && self.battlefield.iter().any(|id| {
                self.objects[*id].controller == p
                    && self.characteristics(*id).is_some_and(|c| {
                        c.abilities.iter().any(|a| {
                            matches!(self.pool.ability(*a),
                                crate::card::AbilityDef::Triggered(t)
                                    if matches!(t.trigger,
                                        crate::card::TriggerSpec::RevealsFirstDraw { yours, may: m, .. }
                                            if m == may && (!yours || self.active_player == p)))
                        })
                    })
            })
    }

    /// Count an event about `id` this turn (`GameState::object_events`).
    #[cold]
    pub(super) fn note_object_event(&mut self, id: ObjId, what: crate::card::ObjEvent) {
        match self
            .object_events
            .iter_mut()
            .find(|(o, w, _)| *o == id && *w == what)
        {
            Some(e) => e.2 = e.2.saturating_add(1),
            None => self.object_events.push((id, what, 1)),
        }
    }

    pub(super) fn tap(&mut self, id: ObjId) {
        if let Some(o) = self.objects.get_mut(id)
            && !o.tapped
        {
            o.tapped = true;
            let who = o.controller.index();
            self.bump();
            if let Some(e) = self.tap_epoch.get_mut(who) {
                *e = e.wrapping_add(1);
            }
            if self.tap_static_sources > 0 {
                self.cbump();
                // An Aura that enchants only a tapped (or untapped)
                // permanent may have become illegal (CR 704.5m).
                self.sba_touch();
            }
            if self.pool.object_firsts {
                self.note_object_event(id, crate::card::ObjEvent::Tapped);
            }
            self.emit(Event::Tapped { obj: id });
        }
    }

    /// Tap `id` by a spell or ability `player` controls: "Whenever you tap
    /// an untapped creature an opponent controls" sees it.
    pub(super) fn tap_by(&mut self, id: ObjId, player: PlayerId) {
        if self.objects.get(id).is_none_or(|o| o.tapped) {
            return;
        }
        self.tap(id);
        if self.objects.get(id).is_some_and(|o| o.tapped) {
            self.emit(Event::TappedBy { obj: id, player });
        }
    }

    pub(super) fn untap(&mut self, id: ObjId) {
        // "Can't become untapped": nothing happens, and a stun counter
        // stays (it is removed only as the permanent would untap). Only a
        // tapped permanent pays for the lookup.
        if self.objects.get(id).is_some_and(|o| o.tapped)
            && self
                .characteristics(id)
                .is_some_and(|c| c.has(Keyword::CantBecomeUntapped))
        {
            return;
        }
        // CR 122.1d: a stun counter is removed instead.
        if self
            .objects
            .get(id)
            .is_some_and(|o| o.tapped && o.counters(CounterKind::Stun) > 0)
        {
            self.remove_counters(id, CounterKind::Stun, 1);
            return;
        }
        if let Some(o) = self.objects.get_mut(id)
            && o.tapped
        {
            o.tapped = false;
            // "For as long as Lwaxana Troi remains tapped": over.
            if !self.trigger_again_links.is_empty() {
                self.trigger_again_links.retain(|l| l.0 != id);
            }
            let Some(o) = self.objects.get_mut(id) else {
                return;
            };
            let who = o.controller.index();
            self.bump();
            if let Some(e) = self.tap_epoch.get_mut(who) {
                *e = e.wrapping_add(1);
            }
            if self.tap_static_sources > 0 {
                self.cbump();
                // An Aura that enchants only a tapped (or untapped)
                // permanent may have become illegal (CR 704.5m).
                self.sba_touch();
            }
            if !self.stack.is_empty() {
                self.note_source_broke(id, crate::state::SourceBroke::Untapped, None);
            }
            // CR 611.2b: "for as long as it remains tapped" may end.
            if self.linked_durations > 0 {
                self.sba_touch();
            }
            self.emit(Event::Untapped { obj: id });
        }
    }

    /// Note `how` of the abilities on the stack whose source is `id`, those
    /// `of` controls if given (`GameState::source_broke`).
    pub(super) fn note_source_broke(
        &mut self,
        id: ObjId,
        how: crate::state::SourceBroke,
        of: Option<PlayerId>,
    ) {
        let (stack, objects) = (&self.stack, &self.objects);
        self.source_broke.retain(|(s, _)| stack.contains(s));
        for s in stack {
            if objects.get(*s).is_some_and(|o| {
                o.ability.is_some_and(|a| a.source == id) && of.is_none_or(|p| o.controller == p)
            }) {
                self.source_broke.push((*s, how));
            }
        }
    }

    /// Whether the resolving ability's source has, since the ability was put
    /// on the stack, met with something that `ends` its duration
    /// (`GameState::source_broke`).
    pub(super) fn source_broke_since(
        &self,
        ctx: &super::casting::EffectCtx,
        ends: impl Fn(crate::state::SourceBroke) -> bool,
    ) -> bool {
        !self.source_broke.is_empty()
            && self.stack.last().is_some_and(|s| {
                self.source_broke
                    .iter()
                    .any(|(b, how)| b == s && ends(*how))
                    && self
                        .objects
                        .get(*s)
                        .and_then(|o| o.ability)
                        .is_some_and(|a| a.source == ctx.source)
            })
    }

    /// CR 119.3: a player gains life, subject to replacement effects and to
    /// "can't gain life" (CR 614.17c: such an event is not replaced).
    pub(super) fn gain_life(&mut self, p: PlayerId, amount: u32) {
        if amount == 0 || self.cant_gain_life(p) || self.life_cant_change(p) {
            return;
        }
        self.propose(Proposed::GainLife { player: p, amount });
    }

    /// CR 119.3: a player loses life (damage and life paid included),
    /// subject to replacement effects.
    pub(super) fn lose_life(&mut self, p: PlayerId, amount: u32) {
        // "Your life total can't change." (CR 119.8).
        if amount == 0 || self.life_cant_change(p) {
            return;
        }
        self.propose(Proposed::LoseLife {
            player: p,
            amount,
            floor: false,
        });
    }

    /// Life lost to damage (CR 120.3a): as `lose_life`, with a life floor
    /// applied once the loss's replacements have (`Proposed::LoseLife`).
    pub(super) fn lose_life_to_damage(&mut self, p: PlayerId, amount: u32) {
        if amount == 0 || self.life_cant_change(p) {
            return;
        }
        self.propose(Proposed::LoseLife {
            player: p,
            amount,
            floor: true,
        });
    }

    /// Give a player poison counters (CR 122.1f). Characteristics may
    /// read them ("as long as an opponent has three or more poison
    /// counters"), and poison changes are rare, so every cached
    /// characteristic is invalidated.
    /// `by` is the player putting them (doubled by their "If you would put
    /// one or more counters on a permanent or player", Innkeeper's Talent).
    pub(super) fn add_poison_by(&mut self, p: PlayerId, n: u32, by: Option<PlayerId>) {
        self.add_player_counters(p, PlayerCounter::Poison, n, by);
    }

    /// The kinds of counters `p` has, with how many (CR 122.1).
    pub(super) fn player_counters(&self, p: PlayerId) -> SmallVec<[(PlayerCounter, u32); 3]> {
        let ps = self.player(p);
        [
            (PlayerCounter::Poison, ps.poison),
            (PlayerCounter::Energy, ps.energy),
            (PlayerCounter::Rad, ps.rad),
        ]
        .into_iter()
        .filter(|(_, n)| *n > 0)
        .collect()
    }

    /// Take counters from `p`, as many as there are.
    pub(super) fn remove_player_counters(&mut self, p: PlayerId, kind: PlayerCounter, n: u32) {
        match kind {
            PlayerCounter::Energy => self.spend_energy(p, n),
            PlayerCounter::Poison => {
                let ps = self.player_mut(p);
                ps.poison = ps.poison.saturating_sub(n);
                self.cbump();
            }
            PlayerCounter::Rad => {
                let ps = self.player_mut(p);
                ps.rad = ps.rad.saturating_sub(n);
                self.cbump();
            }
        }
        self.bump();
    }

    /// Give a player `n` counters of `kind`, `by` whom (CR 122.1), as
    /// replaced ("If you would get one or more counters, ...").
    pub(super) fn add_player_counters(
        &mut self,
        p: PlayerId,
        kind: PlayerCounter,
        n: u32,
        by: Option<PlayerId>,
    ) {
        if kind == PlayerCounter::Energy {
            let n = if n == 0 || self.player_cant_get_counters(p) {
                0
            } else {
                self.counters_to_player(by, p, n, kind)
            };
            self.player_mut(p).energy += n;
            self.bump();
            // "Whenever you get one or more {E}".
            if n > 0 {
                self.emit(Event::Acted {
                    player: p,
                    obj: None,
                    action: crate::card::KeywordAction::GetEnergy,
                    n,
                });
                self.note_player_counters(p, by, n);
            }
            return;
        }
        if n == 0 {
            return;
        }
        let kind_is_poison = kind == PlayerCounter::Poison;
        // "You can't get poison counters." (Melira, Sylvok Outcast).
        if self.player_static_sources > 0
            && self.player_statics().any(|(who, what)| {
                (who == p && kind_is_poison && what == crate::card::PlayerStaticKind::CantGetPoison)
                    || what == crate::card::PlayerStaticKind::PlayersCantGetCounters
            })
        {
            return;
        }
        if !self.player_rules.is_empty()
            && self.player_rule(p, crate::card::PlayerRuleKind::CantGetCountersWhileSource)
        {
            return;
        }
        // "... and you can't get additional poison counters this turn"
        // (Melira, the Living Cure).
        if kind_is_poison && self.rare.as_ref().is_some_and(|r| r.poisoned.contains(&p)) {
            return;
        }
        let n = self.counters_to_player(by, p, n, kind);
        if n == 0 {
            return;
        }
        if kind_is_poison {
            self.player_mut(p).poison += n;
        } else {
            self.player_mut(p).rad += n;
            // CR 728.1: their inherent ability may trigger from now on.
            self.desig.live = true;
        }
        self.cbump();
        self.sba_touch();
        self.note_player_counters(p, by, n);
    }

    /// `by` put `n` counters on `p`, for "whenever you put one or more
    /// counters on a permanent or player" (All Will Be One).
    fn note_player_counters(&mut self, p: PlayerId, by: Option<PlayerId>, n: u32) {
        if self.pool.player_counters
            && let Some(by) = by
        {
            self.emit(Event::PlayerCountersAdded { player: p, by, n });
        }
    }

    /// `source` dealt combat damage to `p`: counted once if it is a Pirate
    /// (`pirate_hits_this_turn`).
    #[cold]
    fn note_pirate_hit(
        &mut self,
        source: ObjId,
        p: PlayerId,
        c: Option<&crate::state::Characteristics>,
    ) {
        let pirate = self.pool.subtype_lookup("Pirate");
        if pirate.is_some_and(|s| c.is_some_and(|c| c.has_subtype(s)))
            && !self.pirate_hits_this_turn.contains(&(source, p))
        {
            self.pirate_hits_this_turn.push((source, p));
        }
    }

    /// Energy `p` paid or lost (CR 107.14): taken away and counted for the
    /// turn ("if you've paid or lost four or more {E} this turn").
    pub(super) fn spend_energy(&mut self, p: PlayerId, n: u32) {
        let e = &mut self.player_mut(p).energy;
        let n = n.min(*e);
        *e -= n;
        if n > 0 {
            self.log_event(crate::card::TurnEvent::EnergyPaid, p, n);
        }
    }

    /// Whether `p` can't get counters: "Players can't get counters."
    /// (Solemnity), or "That player can't get counters for as long as
    /// this creature remains on the battlefield." (Suncleanser).
    pub(super) fn player_cant_get_counters(&self, p: PlayerId) -> bool {
        self.players_cant_get_counters()
            || (!self.player_rules.is_empty()
                && self.player_rule(p, crate::card::PlayerRuleKind::CantGetCountersWhileSource))
    }

    /// "Players can't get counters." (Solemnity, CR 122.1).
    pub(super) fn players_cant_get_counters(&self) -> bool {
        self.player_static_sources > 0
            && self
                .player_statics()
                .any(|(_, kind)| kind == crate::card::PlayerStaticKind::PlayersCantGetCounters)
    }

    /// A record of the turn that static conditions read without a zone
    /// change ("as long as you gained life this turn") got its first entry
    /// for some player: refresh characteristics if such a static is on the
    /// battlefield. At most a few times a turn.
    pub(super) fn history_bump(&mut self) {
        if self.turn_static_sources > 0
            && self
                .battlefield
                .iter()
                .any(|b| self.pool.get(self.objects[*b].def).history_static)
        {
            self.cbump();
        }
    }

    /// A land was played (CR 305.1): counted against the player's land
    /// plays, and in the turn log if not from their hand.
    pub(super) fn land_played(&mut self, player: PlayerId, land: ObjId, from: Zone) {
        self.player_mut(player).lands_played_this_turn += 1;
        // An opponent's hand isn't theirs (Sen Triplets).
        if from != Zone::Hand || self.objects.get(land).is_some_and(|o| o.owner != player) {
            self.log_event(TurnEvent::PlayedNotFromHand, player, 1);
        }
        if from == Zone::Exile {
            self.log_event(TurnEvent::PlayedFromExile, player, 1);
        }
        self.emit(Event::LandPlayed { player, land, from });
    }

    /// Count `n` events of a kind for `p` in the turn log (`TurnLog::tally`;
    /// life for the life kinds), the one place each kind is counted, and
    /// refresh the statics that read it (`history_bump`).
    /// `p` performs a bending action (CR 701.65-701.67, 702.189b): counted
    /// for "if you've done all four this turn", and triggering "Whenever you
    /// waterbend, earthbend, firebend, or airbend".
    /// `id` was exerted (CR 701.43a): "Whenever you exert a creature".
    pub(super) fn note_exert(&mut self, id: ObjId) {
        let Some(player) = self.objects.get(id).map(|o| o.controller) else {
            return;
        };
        self.emit(Event::Acted {
            player,
            obj: Some(id),
            action: crate::card::KeywordAction::Exert,
            n: 1,
        });
    }

    /// `player` performed `action`, or it happened to their `obj`: the
    /// event a `TriggerSpec::Acts` trigger watches.
    pub(super) fn note_act(
        &mut self,
        player: PlayerId,
        obj: Option<ObjId>,
        action: crate::card::KeywordAction,
    ) {
        self.emit(Event::Acted {
            player,
            obj,
            action,
            n: 1,
        });
    }

    pub(super) fn note_bend(&mut self, p: PlayerId, action: crate::card::KeywordAction) {
        use crate::card::{KeywordAction as A, TurnEvent as T};
        let kind = match action {
            A::Waterbend => T::Waterbent,
            A::Earthbend => T::Earthbent,
            A::Firebend => T::Firebent,
            _ => T::Airbent,
        };
        self.log_event(kind, p, 1);
        self.emit(Event::Acted {
            player: p,
            obj: None,
            action,
            n: 1,
        });
    }

    pub(super) fn log_event(&mut self, kind: crate::card::TurnEvent, p: PlayerId, n: u32) {
        let t = &mut self.turn_log.tally[kind as usize][p.index().min(3)];
        *t = t.saturating_add(n);
        self.history_bump();
    }

    /// Count an event of a kind for `p` whose objects had these card types
    /// (`TurnLog::types`; `TurnCount::types`).
    pub(super) fn log_typed(
        &mut self,
        kind: crate::card::TurnEvent,
        p: PlayerId,
        types: crate::card::TypeSet,
    ) {
        let t = &mut self.turn_log.types[kind as usize][p.index().min(3)];
        *t = t.union(types);
        self.log_event(kind, p, 1);
    }

    /// `p` pays `life` life (CR 119.4; a cost, Phyrexian mana, or an
    /// effect's "pay N life"), whoever checked they could. "If you would
    /// pay life while your library has at least that many cards in it,
    /// exile that many cards from the top of your library instead."
    /// (Ashiok, Wicked Manipulator): not optional, never split (its
    /// rulings). Life paid is life lost (CR 119.4), so what replaces a loss
    /// of life applies to it (Bloodletter of Aclazotz); the amount paid
    /// stays `life`.
    pub(super) fn pay_life(&mut self, p: PlayerId, life: i32) {
        if life <= 0 || self.life_cant_change(p) {
            return;
        }
        if self.player_static_sources > 0
            && self.has_player_static(p, crate::card::PlayerStaticKind::PayLifeExiles)
            && self.player(p).library.len() >= usize::try_from(life).unwrap_or(usize::MAX)
        {
            for _ in 0..life {
                let Some(top) = self.library_top_below_entering(p) else {
                    break;
                };
                self.move_object(top, Zone::Exile, true);
            }
            return;
        }
        // Each payment is its own loss of life.
        self.batch_from = self.next_timestamp;
        self.batch_kind = 0;
        self.lose_life(p, life.unsigned_abs());
        // "Whenever you pay life" (Font of Agonies).
        self.emit(Event::Acted {
            player: p,
            obj: None,
            action: crate::card::KeywordAction::PayLife,
            n: u32::try_from(life).unwrap_or(0),
        });
    }

    /// A life gain or loss that has passed through the pipeline: a result
    /// of damage waits for the event's others (`settle_life`).
    fn life_result(&mut self, player: PlayerId, delta: i32, floor: bool) {
        let source = self.life_source;
        if let Some(waiting) = &mut self.life_results {
            waiting.push(crate::state::LifeResult {
                player,
                delta,
                floor,
                source,
            });
        } else {
            self.change_life(player, delta);
        }
    }

    /// "If your life total would be reduced to 0 or less, instead transform
    /// this creature and your life total becomes 3. Then if this creature
    /// didn't transform this way, you lose the game." (Enduring Angel; CR
    /// 614.1a): whether that replaced `p`'s loss of life. The rest of the
    /// same event (combat damage from several creatures) is part of what
    /// was replaced.
    #[cold]
    fn kept_at_three(&mut self, p: PlayerId, delta: i32) -> bool {
        if self.kept_at_three == Some((p, self.batch_from)) {
            return true;
        }
        let life = self.player(p).life;
        if life <= 0 || life + delta > 0 {
            return false;
        }
        let kind = crate::card::PlayerStaticKind::TransformInsteadOfZero;
        let Some(src) = self
            .player_statics_of()
            .find(|(who, k, _)| *who == p && *k == kind)
            .map(|(_, _, src)| src)
        else {
            return false;
        };
        let transformed = self.transform_now(src);
        self.kept_at_three = Some((p, self.batch_from));
        // CR 119.5: the life total becomes 3 by gaining or losing the
        // difference.
        match life {
            ..=2 => {
                self.gain_life(p, (3 - life).unsigned_abs());
            }
            3 => {}
            _ => {
                self.kept_at_three = None;
                self.change_life(p, 3 - life);
                self.kept_at_three = Some((p, self.batch_from));
            }
        }
        if !transformed {
            self.lose_by_effect(p);
        }
        true
    }

    /// Change a life total directly (life loss, or a gain that has passed
    /// through the pipeline).
    pub(super) fn change_life(&mut self, p: PlayerId, delta: i32) {
        if delta == 0 {
            return;
        }
        if delta < 0 && self.player_static_sources > 0 && self.kept_at_three(p, delta) {
            return;
        }
        self.player_mut(p).life += delta;
        self.life_changed(p, delta);
    }

    /// What follows a player's life total changing by `delta`, which it has.
    fn life_changed(&mut self, p: PlayerId, delta: i32) {
        // The total has changed already: what the log reads below must not
        // see a characteristic that counts it as it was (Death's Shadow).
        if self.life_cda_sources > 0 {
            self.cbump();
        }
        if delta < 0 {
            self.log_event(TurnEvent::LifeLost, p, delta.unsigned_abs());
            if let Some(log) = &mut self.this_way {
                log.life_lost = log.life_lost.saturating_add(delta.unsigned_abs());
            }
        } else {
            // "If you've gained 3 or more life this turn" may now hold.
            self.log_event(TurnEvent::LifeGained, p, delta.unsigned_abs());
        }
        let life = self.player(p).life;
        // A life total is a characteristic only through a CDA that reads it.
        if self.life_cda_sources > 0 {
            self.cbump();
        } else {
            self.bump();
        }
        self.sba_touch();
        self.emit(Event::LifeChange {
            player: p,
            delta,
            life,
        });
    }

    /// Deal damage from `source` to `target` (CR 120.3), subject to
    /// prevention and replacement effects (CR 614.2, 615).
    pub(super) fn deal_damage(&mut self, source: ObjId, target: Target, amount: u32, combat: bool) {
        if amount == 0 {
            return;
        }
        // Damage dealt by no instruction (a mana ability's, as a cost is
        // paid) is an event of its own.
        let alone = self.begin_simultaneous_damage();
        if alone {
            self.new_damage();
        }
        // This is no longer ahead (`GameState::damage_ahead`).
        if !self.damage_ahead.is_empty()
            && let Some(i) = self
                .damage_ahead
                .iter()
                .position(|d| d.source == source && d.target == target)
        {
            self.damage_ahead.remove(i);
        }
        self.freeze_for_damage();
        let judging = !self.damage_frozen.is_empty();
        let judged = std::mem::replace(&mut self.damage_judging, judging);
        let open = std::mem::replace(&mut self.damage_open, true);
        // CR 120.1a: an object that is no battle, creature or planeswalker
        // is dealt no damage, so there is none to replace or prevent.
        let dealt = match target {
            Target::Player(_) => true,
            Target::Object(id) => self.can_be_dealt_damage(id),
        };
        if dealt {
            self.propose(Proposed::Damage {
                source,
                target,
                amount,
                combat,
            });
        }
        self.damage_open = open;
        self.damage_judging = judged;
        self.end_simultaneous_damage(alone);
    }

    /// Keep every permanent as it is before the first of the damage dealt at
    /// once (`GameState::damage_frozen`). With nothing that could replace or
    /// prevent damage nothing changes until all of it is dealt.
    fn freeze_for_damage(&mut self) {
        let r = &self.damage_results;
        if self.replacement_sources == 0 && self.replacements.is_empty()
            || !self.damage_frozen.is_empty()
            || !(r.dealt.is_empty() && r.losses.is_empty() && r.poison.is_empty())
        {
            return;
        }
        self.damage_frozen = self
            .battlefield
            .iter()
            .filter_map(|id| Some((*id, self.characteristics(*id)?)))
            .collect();
    }

    /// Whether damage can be dealt to the object `id` (CR 120.1a): a battle,
    /// creature or planeswalker on the battlefield.
    pub(super) fn can_be_dealt_damage(&self, id: ObjId) -> bool {
        self.objects
            .get(id)
            .is_some_and(|o| o.zone == Zone::Battlefield)
            && self
                .characteristics(id)
                .is_some_and(|c| c.is_creature() || c.is_planeswalker() || c.is_battle())
    }

    /// The total toxic N among a source's abilities (CR 702.164c).
    fn toxic_total(&self, c: &crate::state::Characteristics) -> u32 {
        c.abilities
            .iter()
            .map(|a| match self.pool.ability(*a) {
                crate::card::AbilityDef::Toxic(n) => *n,
                _ => 0,
            })
            .sum()
    }

    /// The damage itself (CR 120.4b). Its results wait for the rest of the
    /// damage dealt at once (`GameState::damage_results`), but that it is
    /// marked on a creature. Lifelink applies to the damage dealt (CR
    /// 702.15); deathtouch is remembered for the next SBA check.
    #[allow(clippy::too_many_lines)] // one branch per kind of recipient
    fn deal_damage_now(&mut self, source: ObjId, target: Target, amount: u32, combat: bool) {
        if amount == 0 {
            return;
        }
        let mut src = self.characteristics_or_lki(source);
        // A resolving spell's keywords from a static ability ("Instant and
        // sorcery spells you control have lifelink") or an effect ("That
        // spell gains deathtouch and lifelink").
        if ((self.pool.stack_grants && self.cost_change_sources > 0)
            || !self.spell_gains.is_empty())
            && let Some(c) = src.as_mut()
        {
            c.keywords = c.keywords.union(self.stack_spell_keywords(source));
        }
        let lifelink = src.as_ref().is_some_and(|c| c.has(Keyword::Lifelink));
        let deathtouch = src.as_ref().is_some_and(|c| c.has(Keyword::Deathtouch));
        let mut infect = src.as_ref().is_some_and(|c| c.has(Keyword::Infect));
        // "All damage is dealt as though its source had wither."
        // (Everlasting Torment).
        let wither = infect
            || src.as_ref().is_some_and(|c| c.has(Keyword::Wither))
            || (self.player_static_sources > 0
                && self.rule_in_force(crate::card::RuleKind::AllDamageWither));
        let controller = self
            .objects
            .get(source)
            .map(|o| o.controller)
            .or_else(|| self.lki.get(&source).map(|l| l.object.controller));
        // "red sources you controlled dealt 4 or more noncombat damage this
        // turn" (Temple of Power), its controller's as it was dealt.
        let red_noncombat = (!combat
            && src
                .as_ref()
                .is_some_and(|c| c.colors.contains(crate::mana::Color::Red)))
        .then_some(controller)
        .flatten();
        match target {
            Target::Player(p) => {
                // CR 702.16d: protection from a color (a player's, "you
                // gain protection from the color of your choice")
                // prevents damage from sources of that color.
                if (!self.player_grants.is_empty() && self.player_protected_from(p, source)
                    // "You have protection from each of your opponents."
                    // (CR 702.16j).
                    || self.player_static_sources > 0
                        && (controller.is_some_and(|q| self.protected_from_player(p, q))
                            // "You have protection from the chosen card
                            // name." (Runed Halo).
                            || self.chosen_protected(p, source)))
                    && !self.damage_unpreventable(combat, source)
                {
                    return;
                }
                if let Some(log) = &mut self.this_way {
                    log.damage = log.damage.saturating_add(amount);
                    if !log.damaged_players.contains(&p) {
                        log.damaged_players.push(p);
                    }
                }
                self.log_event(TurnEvent::Damaged, p, 1);
                self.log_event(TurnEvent::DamageTaken, p, amount);
                if src
                    .as_ref()
                    .is_some_and(|c| c.types.contains(crate::card::CardType::Artifact))
                {
                    self.log_event(TurnEvent::ArtifactDamageTaken, p, amount);
                }
                // "that dealt damage to you this turn".
                if !self.damaged_players_this_turn.contains(&(source, p)) {
                    self.damaged_players_this_turn.push((source, p));
                }
                // "if you've been dealt damage by two or more creatures
                // this turn" (Inferno Trap): each source once, the first
                // time it deals damage as a creature.
                if src
                    .as_ref()
                    .is_some_and(crate::state::Characteristics::is_creature)
                    && !self
                        .creature_damaged_players_this_turn
                        .contains(&(source, p))
                {
                    self.creature_damaged_players_this_turn.push((source, p));
                    self.log_event(TurnEvent::DamagedByCreature, p, 1);
                }
                match self
                    .damage_to_players_this_turn
                    .iter_mut()
                    .find(|(s, q, _)| *s == source && *q == p)
                {
                    Some(e) => e.2 = e.2.saturating_add(amount),
                    None => self.damage_to_players_this_turn.push((source, p, amount)),
                }
                if combat && !self.combat_damaged_players_this_turn.contains(&(source, p)) {
                    self.combat_damaged_players_this_turn.push((source, p));
                    if let (Some(ctl), true) = (
                        controller,
                        src.as_ref()
                            .is_some_and(crate::state::Characteristics::is_creature),
                    ) {
                        self.log_event(TurnEvent::CreatureHitPlayer, ctl, 1);
                    }
                }
                if combat {
                    self.combat_hits_this_turn.push(source);
                    if self
                        .pool
                        .history(crate::card::CardPool::HISTORY_PIRATE_HITS)
                    {
                        self.note_pirate_hit(source, p, src.as_ref());
                    }
                }
                if combat {
                    self.log_event(TurnEvent::CombatDamageTaken, p, amount);
                    self.combat_damaged_since_turn |= 1 << p.index().min(7);
                }
                if !combat {
                    self.log_event(TurnEvent::NoncombatDamaged, p, 1);
                } else if src.as_ref().is_some_and(|c| {
                    c.is_creature() && c.supertypes.contains(crate::card::Supertype::Legendary)
                }) {
                    self.log_event(TurnEvent::LegendaryCombatDamaged, p, 1);
                }
                self.note_damage_source(source, combat, amount);
                if let Some(ctl) = red_noncombat {
                    self.log_event(TurnEvent::RedNoncombatDamage, ctl, amount);
                }
                // CR 702.173a: an Assassin's combat damage enables
                // freerunning for its controller this turn.
                if combat
                    && let Some(a) = self.pool.assassin()
                    && let (Some(c), Some(ctl)) = (src.as_ref(), controller)
                    && c.is_creature()
                    && c.has_subtype(a)
                {
                    self.log_event(TurnEvent::AssassinDamage, ctl, 1);
                }
                // CR 702.76a: combat damage by a source with creature types.
                if combat
                    && self.pool.has_prowl()
                    && let (Some(c), Some(ctl)) = (src.as_ref(), controller)
                {
                    let every = crate::card::Subtype::ALL_CREATURE_TYPES;
                    let types: SmallVec<[_; 4]> = if c.every_creature_type() {
                        smallvec::smallvec![every]
                    } else {
                        let of = c.subtypes.iter().filter(|t| t.is_creature_type());
                        of.copied().collect()
                    };
                    for t in types {
                        if !self.prowl_damage.contains(&(ctl, t)) {
                            self.prowl_damage.push((ctl, t));
                        }
                    }
                }
                self.emit(Event::Damage {
                    source,
                    target,
                    amount,
                    combat,
                });
                // CR 702.99a: an encoded creature's trigger.
                if combat && !self.encoded.is_empty() {
                    self.cipher_triggers(source);
                }
                // "As long as you have 0 or less life, all damage is dealt
                // to you as though its source had infect." (Phyrexian
                // Unlife).
                if !infect
                    && self.player_static_sources > 0
                    && self.has_player_static(p, crate::card::PlayerStaticKind::DamageAsInfect)
                {
                    infect = true;
                }
                if infect {
                    // CR 702.90b: damage to a player as poison counters.
                    self.poison_result(p, controller, amount);
                } else {
                    // CR 120.3a: damage to a player causes that much life
                    // loss.
                    let losses = &mut self.damage_results.losses;
                    if let Some(l) = losses.iter_mut().find(|l| l.0 == p) {
                        l.1 = l.1.saturating_add(amount);
                    } else {
                        losses.push((p, amount));
                    }
                }
                // CR 702.164c: toxic adds poison counters with combat damage.
                if combat && let Some(c) = src.as_ref() {
                    let toxic = self.toxic_total(c);
                    if toxic > 0 {
                        self.poison_result(p, controller, toxic);
                    }
                }
            }
            Target::Object(id) => {
                let Some(obj) = self.objects.get(id) else {
                    return;
                };
                if obj.zone != Zone::Battlefield {
                    return;
                }
                let Some(c) = self.characteristics(id) else {
                    return;
                };
                // CR 120.1a.
                if !(c.is_creature() || c.is_planeswalker() || c.is_battle()) {
                    return;
                }
                // CR 702.16d: damage from a source with the quality is
                // prevented.
                if let Some(sc) = src.as_ref()
                    && (c.protected_from(
                        sc,
                        self.objects
                            .get(source)
                            .map_or(crate::state::ProtectionOpposes::all(true), |s| {
                                self.protection_opposes(&c, id, s.controller)
                            }),
                        &self.pool,
                        // Damage from a spell (CR 702.16: "from spells").
                        self.objects
                            .get(source)
                            .is_some_and(|s| s.zone == Zone::Stack && s.ability.is_none()),
                        || self.source_mana_value(source),
                    ) || self.cast_this_turn_protected(&c, source))
                    && !self.damage_unpreventable(combat, source)
                {
                    return;
                }
                if let Some(log) = &mut self.this_way {
                    log.damage = log.damage.saturating_add(amount);
                    if !log.damaged.contains(&id) {
                        log.damaged.push(id);
                    }
                }
                // Before it is marked: what was enough is read as the first
                // of the damage is dealt.
                let i = self.damage_dealt_at(id, &c);
                let dealt = &mut self.damage_results.dealt[i];
                dealt.total = dealt.total.saturating_add(amount);
                dealt.deathtouch |= deathtouch;
                dealt.combat &= combat;
                // "If it was dealt noncombat damage this turn".
                if !combat && amount > 0 && !self.noncombat_damaged_this_turn.contains(&id) {
                    self.noncombat_damaged_this_turn.push(id);
                }
                // CR 120.3c: damage to a planeswalker removes loyalty;
                // CR 120.3e: damage to a creature is marked on it.
                if c.is_planeswalker() {
                    self.removal_result(id, CounterKind::Loyalty, amount);
                }
                // CR 310.6: damage to a battle removes defense counters.
                if c.is_battle() {
                    self.removal_result(id, CounterKind::Defense, amount);
                }
                if c.is_creature() {
                    if combat && !self.combat_damaged_creature_this_turn.contains(&source) {
                        self.combat_damaged_creature_this_turn.push(source);
                    }
                    let o = &mut self.objects[id];
                    if !wither {
                        o.damage += amount;
                    }
                    if deathtouch {
                        o.deathtouch_damage = true;
                    }
                }
                if amount > 0 {
                    match self
                        .damage_dealt_to_this_turn
                        .iter_mut()
                        .find(|(x, _)| *x == id)
                    {
                        Some((_, n)) => *n = n.saturating_add(amount),
                        None => self.damage_dealt_to_this_turn.push((id, amount)),
                    }
                }
                // A planeswalker or battle was dealt damage too ("any
                // target that was dealt damage this turn").
                if !self.damaged_by_this_turn.contains(&(source, id)) {
                    self.damaged_by_this_turn.push((source, id));
                }
                // Who controlled the source as it dealt the damage (CR
                // 609.7: a source's controller then; CR 608.2h: its last
                // known information once it has left its zone, as an
                // evoked Fury sacrificed before its trigger resolves).
                if let Some(by) = controller
                    && !self.damaged_by_player_this_turn.contains(&(by, id))
                {
                    self.damaged_by_player_this_turn.push((by, id));
                }
                if let Some(by) = controller
                    && self
                        .pool
                        .history(crate::card::CardPool::HISTORY_GIANT_DAMAGE)
                {
                    self.note_giant_damage(by, source, id);
                }
                if let Some(by) = controller
                    && self
                        .pool
                        .history(crate::card::CardPool::HISTORY_SPIDER_DAMAGE)
                    && !self.spider_damaged(by, id)
                    && self.characteristics_or_lki(source).is_some_and(|c| {
                        self.pool
                            .subtype_lookup("Spider")
                            .is_some_and(|t| c.has_subtype(t))
                    })
                {
                    let lists = self.one_offs.get_or_insert_default();
                    lists.spider_damage.push((by, id));
                }
                self.bump();
                self.sba_touch();
                self.note_damage_source(source, combat, amount);
                if let Some(ctl) = red_noncombat {
                    self.log_event(TurnEvent::RedNoncombatDamage, ctl, amount);
                }
                self.emit(Event::Damage {
                    source,
                    target,
                    amount,
                    combat,
                });
                // CR 702.80c, 702.90c: damage to a creature from a source
                // with wither or infect is -1/-1 counters.
                // CR 120.3d: the source's controller puts them.
                if wither && c.is_creature() {
                    // Dealt at the same time by several sources, they are
                    // one event for the replacements that apply to them
                    // (Vizier of Remedies' ruling).
                    if let Some(e) = self.wither_batch.iter_mut().find(|e| e.0 == id) {
                        e.2 = e.2.saturating_add(amount);
                    } else {
                        self.wither_batch.push((id, controller, amount));
                    }
                }
            }
        }
        if lifelink && let Some(c) = controller {
            // Damage dealt at the same time by one source is one life
            // gain for its total (CR 120.3f): two blockers, or a blocker
            // and the player trampled over, gain once.
            if let Some(batch) = &mut self.lifelink_batch {
                if let Some(e) = batch.iter_mut().find(|e| e.0 == source && e.1 == c) {
                    e.2 = e.2.saturating_add(amount);
                } else {
                    batch.push((source, c, amount));
                }
            } else {
                self.lifelink_gain(source, c, amount);
            }
        }
    }

    /// Poison counters damage gives `p` (CR 120.3b, 120.3g), one event for
    /// all that `by` gives them at once.
    fn poison_result(&mut self, p: PlayerId, by: Option<PlayerId>, n: u32) {
        let poison = &mut self.damage_results.poison;
        if let Some(e) = poison.iter_mut().find(|e| e.0 == p && e.1 == by) {
            e.2 = e.2.saturating_add(n);
        } else {
            poison.push((p, by, n));
        }
    }

    /// Loyalty or defense counters damage removes from `id` (CR 120.3c,
    /// 120.3h), one removal for all the damage dealt at once.
    fn removal_result(&mut self, id: ObjId, kind: CounterKind, n: u32) {
        let removed = &mut self.damage_results.removed;
        if let Some(e) = removed.iter_mut().find(|e| e.0 == id && e.1 == kind) {
            e.2 = e.2.saturating_add(n);
        } else {
            removed.push((id, kind, n));
        }
    }

    /// The -1/-1 counters wither or infect damage puts on the creature `id`,
    /// put by `by`, the source's controller (CR 120.3d).
    fn wither_counters(&mut self, id: ObjId, by: Option<PlayerId>, n: u32) {
        let was = self.effect_controller;
        if by.is_some() {
            self.effect_controller = by;
        }
        let outer = std::mem::replace(&mut self.damage_counters, true);
        self.add_counters(id, CounterKind::MinusOneMinusOne, n);
        self.damage_counters = outer;
        self.effect_controller = was;
    }

    /// The life a lifelink source's damage gains its controller (CR
    /// 702.15b), with the source known to "whenever a ... spell causes you
    /// to gain life".
    fn lifelink_gain(&mut self, source: ObjId, c: PlayerId, amount: u32) {
        let was = self.life_source.replace(source);
        self.gain_life(c, amount);
        self.life_source = was;
    }

    /// Begin damage dealt at the same time (`GameState::lifelink_batch`):
    /// whether this call began it, for `end_simultaneous_damage`.
    pub(super) fn begin_simultaneous_damage(&mut self) -> bool {
        if self.lifelink_batch.is_some() {
            return false;
        }
        self.lifelink_batch = Some(Vec::new());
        self.damage_sacrificed.clear();
        self.damage_batch_from = self.next_timestamp;
        true
    }

    /// The damage dealt so far has its results now, though what it is part
    /// of goes on: the next instruction, or the next repetition, isn't
    /// dealt at the same time.
    pub(super) fn settle_damage(&mut self) {
        let r = &self.damage_results;
        let waiting = self.lifelink_batch.is_some()
            && !(r.losses.is_empty()
                && r.poison.is_empty()
                && r.dealt.is_empty()
                // All of it may have been prevented.
                && self.damage_frozen.is_empty());
        if waiting && !self.damage_open {
            self.end_simultaneous_damage(true);
            self.begin_simultaneous_damage();
        }
    }

    /// The damage begun by `begin_simultaneous_damage` is done, and is
    /// processed into its results (CR 120.4c), one event: life totals
    /// change by what each player gains (once for each lifelink source) and
    /// loses, players get poison counters, creatures dealt wither or infect
    /// damage get theirs, and planeswalkers and battles lose counters.
    pub(super) fn end_simultaneous_damage(&mut self, began: bool) {
        if !began {
            return;
        }
        let batch = self.lifelink_batch.take().unwrap_or_default();
        // "If any of the sacrificed permanents would deal or be dealt damage
        // at the same time as Dralnu ..., any abilities of the sacrificed
        // permanents that would trigger on that damage don't trigger"
        // (Dralnu, Lich Lord's ruling), whichever was dealt first here.
        if !self.damage_sacrificed.is_empty() {
            let gone = std::mem::take(&mut self.damage_sacrificed);
            let (from, pool) = (self.damage_batch_from, std::sync::Arc::clone(&self.pool));
            self.pending_triggers.retain(|t| {
                t.timestamp < from
                    || !gone.contains(&t.ability.source)
                    || !matches!(pool.ability(t.ability.ability),
                        crate::card::AbilityDef::Triggered(tr)
                            if tr.trigger.watch_mask() & crate::card::WATCH_DAMAGE != 0)
            });
        }
        self.damage_frozen.clear();
        let results = std::mem::take(&mut self.damage_results);
        let withered = std::mem::take(&mut self.wither_batch);
        // CR 120.4b: what triggers on damage being dealt does so before its
        // results.
        self.note_excess(&results.dealt);
        if !self.damage_riders.is_empty() {
            self.follow_life_riders();
        }
        // Every gain and loss is replaced before any life total changes.
        let outer = self.life_results.replace(Vec::new());
        for (p, amount) in results.losses {
            self.lose_life_to_damage(p, amount);
        }
        for (source, c, amount) in batch {
            self.lifelink_gain(source, c, amount);
        }
        let life = std::mem::replace(&mut self.life_results, outer).unwrap_or_default();
        self.settle_life(life);
        for (id, kind, mut n) in results.removed {
            // Deification: all the damage dealt at once would take them all.
            if kind == CounterKind::Loyalty
                && self.player_static_sources > 0
                && let had = self.objects.get(id).map_or(0, |o| o.counters(kind))
                && had > 0
                && n >= had
                && self.keeps_loyalty(id)
            {
                n = had - 1;
            }
            self.remove_counters(id, kind, n);
        }
        for (p, by, n) in results.poison {
            self.add_poison_by(p, n, by);
        }
        for (id, by, n) in withered {
            self.wither_counters(id, by, n);
        }
        self.follow_damage_riders();
    }

    /// Life totals change by all the gains and losses in one damage event
    /// (CR 120.4d).
    fn settle_life(&mut self, mut life: Vec<crate::state::LifeResult>) {
        let floors = self.player_static_sources > 0 || !self.player_rules.is_empty();
        for p in self.players_in_game().collect::<SmallVec<[PlayerId; 4]>>() {
            let before = i64::from(self.player(p).life);
            let sum = |life: &[crate::state::LifeResult]| -> i64 {
                life.iter()
                    .filter(|l| l.player == p)
                    .map(|l| i64::from(l.delta))
                    .sum()
            };
            // "damage that would reduce your life total to less than 1
            // reduces it to 1 instead" (Worship, CR 614.1a: the damage is
            // still dealt in full): judged with the life gained in the same
            // event (CR 120.4d).
            if floors
                && let Some(floor) = self.life_floor(p).map(i64::from)
                && before >= floor
            {
                let mut short = floor - (before + sum(&life));
                for l in life.iter_mut().filter(|l| l.floor && l.player == p) {
                    let less = short.clamp(0, -i64::from(l.delta));
                    l.delta += i32::try_from(less).unwrap_or(0);
                    short -= less;
                }
            }
            let after = before + sum(&life);
            // Enduring Angel replaces the whole loss, as `change_life` has
            // it for a loss outside damage.
            if after < before
                && self.player_static_sources > 0
                && self.kept_at_three(p, i32::try_from(after - before).unwrap_or(i32::MIN))
            {
                life.retain(|l| l.player != p);
                continue;
            }
            self.player_mut(p).life =
                i32::try_from(after).unwrap_or(if after < 0 { i32::MIN } else { i32::MAX });
            // Before the next player's floor is judged, which reads
            // characteristics (Malignus counts an opponent's life).
            if after != before && self.life_cda_sources > 0 {
                self.cbump();
            }
        }
        for l in life.into_iter().filter(|l| l.delta != 0) {
            let was = std::mem::replace(&mut self.life_source, l.source);
            self.life_changed(l.player, l.delta);
            self.life_source = was;
        }
    }

    /// The excess in the damage dealt at once to each permanent (CR
    /// 120.10), by all its sources together: remembered, and what triggers
    /// on it does.
    fn note_excess(&mut self, dealt: &[crate::state::DamageDealt]) {
        for d in dealt {
            let excess = d.excess();
            if excess == 0 {
                continue;
            }
            // "if a creature or planeswalker an opponent controlled was
            // dealt excess damage this turn" (Rith, Liberated Primeval),
            // its controller's, kept only with such a card in the pool.
            if self.pool.history(crate::card::CardPool::HISTORY_EXCESS)
                && self
                    .characteristics_or_lki(d.to)
                    .is_some_and(|c| c.is_creature() || c.is_planeswalker())
            {
                self.log_event(TurnEvent::ExcessDamaged, d.controller, 1);
            }
            // "the excess damage dealt this way" (CR 120.4a).
            if let Some(log) = &mut self.this_way {
                log.excess = log.excess.saturating_add(excess);
                if let Some(i) = log.excess_to.iter().position(|x| *x == d.to) {
                    log.excess_each[i] = log.excess_each[i].saturating_add(excess);
                } else {
                    log.excess_to.push(d.to);
                    log.excess_each.push(excess);
                }
            }
            self.detect_triggers(&Event::ExcessDamage {
                obj: d.to,
                amount: excess,
                combat: d.combat,
            });
        }
    }

    /// `GameState::giant_damage`: `source`, controlled by `by`, dealt
    /// damage to `id`.
    #[cold]
    fn note_giant_damage(&mut self, by: PlayerId, source: ObjId, id: ObjId) {
        let spell = self
            .object_or_lki(source)
            .is_some_and(|o| o.zone == Zone::Stack && o.kind != crate::state::ObjKind::Ability);
        let counts = spell
            || self.characteristics_or_lki(source).is_some_and(|c| {
                ["Giant", "Wizard"].iter().any(|t| {
                    self.pool
                        .subtype_lookup(t)
                        .is_some_and(|t| c.has_subtype(t))
                })
            });
        if counts && !self.giant_damage.contains(&(by, id)) {
            self.giant_damage.push((by, id));
        }
    }

    /// Where `GameState::damage_results` keeps the damage being dealt at
    /// once to the permanent `id`, begun if this is the first of it.
    fn damage_dealt_at(&mut self, id: ObjId, c: &crate::state::Characteristics) -> usize {
        if let Some(i) = self.damage_results.dealt.iter().position(|d| d.to == id) {
            return i;
        }
        let first = self.no_damage_yet(id, c);
        self.damage_results.dealt.push(first);
        self.damage_results.dealt.len() - 1
    }

    /// The permanent `id` with none of the damage dealt at once yet.
    fn no_damage_yet(
        &self,
        id: ObjId,
        c: &crate::state::Characteristics,
    ) -> crate::state::DamageDealt {
        let o = &self.objects[id];
        crate::state::DamageDealt {
            to: id,
            controller: o.controller,
            lethal: c
                .is_creature()
                .then(|| self.lethal_damage(id, c).saturating_sub(o.damage)),
            counters: c
                .is_planeswalker()
                .then(|| o.counters(CounterKind::Loyalty))
                .into_iter()
                .chain(c.is_battle().then(|| o.counters(CounterKind::Defense)))
                .min(),
            total: 0,
            deathtouch: false,
            combat: true,
        }
    }

    /// The damage a permanent can be dealt before any more is excess (CR
    /// 120.4a), by a source with `deathtouch` or not: lethal damage to a
    /// creature, given the damage marked on it (1 from a source with
    /// deathtouch, CR 702.2c), its loyalty to a planeswalker; with both
    /// types the lesser, so the excess is the greatest. Damage from other
    /// sources in the same event counts, marked or not.
    pub(super) fn lethal_left(
        &self,
        id: ObjId,
        c: &crate::state::Characteristics,
        deathtouch: bool,
    ) -> u32 {
        let d = self
            .damage_results
            .dealt
            .iter()
            .find(|d| d.to == id)
            .copied()
            .unwrap_or_else(|| self.no_damage_yet(id, c));
        let left = |n: u32| n.saturating_sub(d.total);
        let lethal = d
            .lethal
            .map(|n| if deathtouch { left(n).min(1) } else { left(n) });
        lethal
            .into_iter()
            .chain(d.counters.map(left))
            .min()
            .unwrap_or(u32::MAX)
    }

    /// Whether what `source` has done may show in a cached characteristic
    /// (`StaticCondition::SourceHistory` is read of the object whose
    /// ability it is): an ability of it, printed, copied, or had now, that
    /// isn't one of those judged afresh as it is used (a spell's, a
    /// triggered or activated ability, a mana ability, enchant). Most
    /// damage sources have none, and skip the bump.
    fn history_may_show(&self, source: ObjId) -> bool {
        use crate::card::AbilityDef as A;
        let fresh = |a: &crate::card::AbilityId| {
            matches!(
                self.pool.ability(*a),
                A::Spell { .. }
                    | A::Modal(_)
                    | A::TapForMana(_)
                    | A::SacForMana(_)
                    | A::Triggered(_)
                    | A::Activated(_)
                    | A::Enchant(_)
            )
        };
        let Some(o) = self.objects.get(source) else {
            return true;
        };
        o.except.is_some()
            || !self.pool.get(o.def).ability_ids.iter().all(fresh)
            || !self.pool.get(o.card).ability_ids.iter().all(fresh)
            || self
                .characteristics(source)
                .is_some_and(|c| !c.abilities.iter().all(fresh))
    }

    /// Remember that `source` dealt damage this turn ("creature that dealt
    /// damage this turn").
    fn note_damage_source(&mut self, source: ObjId, combat: bool, amount: u32) {
        match self
            .damage_by_source_this_turn
            .iter_mut()
            .find(|(s, _)| *s == source)
        {
            Some((_, n)) => *n = n.saturating_add(amount),
            None => self.damage_by_source_this_turn.push((source, amount)),
        }
        // "as long as it hasn't dealt damage yet": refreshed as it first
        // does.
        if self.pool.history(crate::card::CardPool::HISTORY_DAMAGE)
            && !self.dealt_damage_ever.contains(&(source, combat))
        {
            self.dealt_damage_ever.push((source, combat));
            if self.history_may_show(source) {
                self.cbump();
            }
        }
        if !self.dealt_damage_this_turn.contains(&source) {
            self.dealt_damage_this_turn.push(source);
            // "three or more sources you controlled dealt damage this
            // turn": its controller as it dealt the damage.
            let controller = self
                .objects
                .get(source)
                .map(|o| o.controller)
                .or_else(|| self.lki.get(&source).map(|l| l.object.controller));
            if let Some(c) = controller {
                self.log_event(TurnEvent::DamageSource, c, 1);
            }
        }
    }

    /// CR 122.6: put counters on a permanent, subject to replacement
    /// effects.
    pub(super) fn add_counters(&mut self, id: ObjId, kind: CounterKind, n: u32) {
        let on_battlefield = self
            .objects
            .get(id)
            .is_some_and(|o| o.zone == Zone::Battlefield);
        if !on_battlefield || n == 0 {
            return;
        }
        // "Enchanted creature ... can't have counters put on it."
        // (Blossombind).
        if self.counter_deniers > 0
            && self
                .characteristics(id)
                .is_some_and(|c| c.has(Keyword::CantHaveCounters))
        {
            return;
        }
        self.propose(Proposed::AddCounters { obj: id, kind, n });
    }

    fn add_counters_now(&mut self, id: ObjId, kind: CounterKind, n: u32) {
        // "This ability can't cause the total number of ... to be greater
        // than four." (Clockwork Swarm).
        let n = match (self.counter_cap, self.objects.get(id)) {
            (Some((capped, k, cap)), Some(o)) if capped == id && k == kind => {
                n.min(cap.saturating_sub(o.counters(kind)))
            }
            _ => n,
        };
        if self
            .objects
            .get(id)
            .is_none_or(|o| o.zone != Zone::Battlefield || n == 0)
        {
            return;
        }
        // Judged before the counters change it (the cache is refreshed
        // only after them).
        let was_creature = kind == CounterKind::PlusOnePlusOne
            && self.characteristics(id).is_some_and(|c| c.is_creature());
        let Some(o) = self.objects.get_mut(id) else {
            return;
        };
        let before = o.counters(kind);
        o.add_counters(kind, n);
        if kind.is_keyword() {
            let t = self.tick();
            let objects = &self.objects;
            self.counter_stamps.retain(|(x, k, _)| {
                (*x, *k) != (id, kind)
                    && objects.get(*x).is_some_and(|o| o.zone == Zone::Battlefield)
            });
            self.counter_stamps.push((id, kind, t));
        }
        let Some(o) = self.objects.get(id) else {
            return;
        };
        self.shield_counters |= kind == CounterKind::Shield;
        self.trigger_counters |= kind.triggers();
        let by = self.effect_controller.unwrap_or(o.controller);
        let on = o.controller;
        // "During any turn you put a lore counter on this Saga".
        if kind == CounterKind::Lore && by == on && !self.lore_put_this_turn.contains(&id) {
            self.lore_put_this_turn.push(id);
        }
        if kind == CounterKind::PlusOnePlusOne {
            self.log_event(TurnEvent::PlusCountersOn, on, 1);
            self.log_event(TurnEvent::PlusCountersBy, by, 1);
            // "each +1/+1 counter you've put on creatures under your
            // control this turn": judged before the counters change it.
            if by == on && was_creature {
                self.log_event(TurnEvent::PlusCountersOnOwnCreatures, by, n);
            }
        }
        self.note_counters_put(id, by, kind);
        self.cbump();
        // "if you put a counter on a creature this turn": asked once per
        // player each turn, after the bump (the counters may change what
        // the permanent is).
        if self.tallied(TurnEvent::CountersOnCreatureBy, by) == 0
            && self.characteristics(id).is_some_and(|c| c.is_creature())
        {
            self.log_event(TurnEvent::CountersOnCreatureBy, by, 1);
        }
        if self.pool.object_firsts {
            self.note_object_event(id, crate::card::ObjEvent::CountersPut);
            if kind == CounterKind::Charge {
                self.note_object_event(id, crate::card::ObjEvent::ChargeCountersPut);
            }
            if kind == CounterKind::PlusOnePlusOne {
                self.note_object_event(id, crate::card::ObjEvent::PlusOneCountersPut);
            }
        }
        self.emit(Event::CountersAdded {
            obj: id,
            kind,
            n,
            by,
            before,
            share: crate::event::CounterShare::All,
        });
        if kind == CounterKind::Lore {
            self.note_final_chapter(id, before, n);
        }
    }

    /// "you've put one or more +1/+1 counters on this creature this turn":
    /// who put which kind on what, also as it entered (CR 122.6). A static
    /// ability may read it.
    fn note_counters_put(&mut self, id: ObjId, by: PlayerId, kind: CounterKind) {
        if !self.pool.history(crate::card::CardPool::HISTORY_COUNTERS) {
            return;
        }
        let e = (id, by, kind == CounterKind::PlusOnePlusOne);
        if !self.counters_put_this_turn.contains(&e) {
            self.counters_put_this_turn.push(e);
            self.cbump();
        }
    }

    /// The lore counters put on `id` made its final chapter ability
    /// trigger (CR 714.2c, 714.2d).
    fn note_final_chapter(&mut self, id: ObjId, before: u32, n: u32) {
        let Some(last) = self.final_chapter_now(id) else {
            return;
        };
        if before < last && last <= before + n {
            let p = self.objects[id].controller;
            self.note_act(
                p,
                Some(id),
                crate::card::KeywordAction::FinalChapterTriggers,
            );
        }
    }

    /// CR 122.5: remove counters from a permanent.
    /// Remove every counter from a permanent (Vampire Hexmage).
    pub(super) fn remove_all_counters(&mut self, id: ObjId) {
        let counters = self.objects[id].counters.clone();
        for (kind, n) in counters {
            self.remove_counters(id, kind, n);
        }
    }

    /// Put the top `n` cards of `p`'s library into their graveyard (CR 701.13).
    pub(super) fn mill(&mut self, p: PlayerId, n: u32) {
        let n = self.mill_count(p, n);
        self.mill_exactly(p, n);
    }

    /// `mill`, `n` being the number after what replaces it (`mill_count`).
    pub(super) fn mill_exactly(&mut self, p: PlayerId, n: u32) {
        let mut milled = 0;
        // CR 701.17a: the cards are one event, so which they are is settled
        // before any moves. One that is shuffled into the library instead
        // (Nexus of Fate) neither changes the others nor is milled again.
        let cards: SmallVec<[ObjId; 16]> = self
            .player(p)
            .library
            .iter()
            .rev()
            .filter(|c| !self.entering.contains(c))
            .take(n as usize)
            .copied()
            .collect();
        for top in cards {
            milled += 1;
            let new = self.move_object(top, Zone::Graveyard, true);
            // "that were milled this turn" (Raul, Trouble Shooter).
            if let Some(o) = self.objects.get_mut(new)
                && o.zone == Zone::Graveyard
            {
                o.cast.set_from_library(true);
            }
            // Still milled if a replacement effect sent it elsewhere (Rest
            // in Peace; CR 701.17c).
            if let Some(m) = self
                .this_way
                .as_mut()
                .and_then(|log| log.moved.iter_mut().rev().find(|m| m.old == top))
            {
                m.milled = true;
            }
        }
        if milled > 0 {
            self.emit(Event::Milled {
                player: p,
                n: milled,
            });
        }
        if !self.bottomed.is_empty() {
            self.order_bottomed();
        }
        if !self.graved.is_empty() {
            self.order_graved();
        }
    }

    /// Create an emblem for `controller` (CR 114.1): an object in the
    /// command zone whose static abilities apply like a permanent's.
    pub(super) fn create_emblem(&mut self, def: CardRef, controller: PlayerId) -> ObjId {
        let id = self.new_object(def, controller, Zone::Command);
        self.objects[id].kind = ObjKind::Emblem;
        self.emblems.push(id);
        // An emblem never leaves the command zone (CR 114.1).
        let flags = self.pool.get(def).flags();
        self.cost_change_sources += u32::from(flags.has_cost_change());
        // "Islands you control have '{T}: Draw a card.'" (Mu Yanling, Sky
        // Dancer's emblem): a grant from the command zone gates the same
        // slow paths a permanent's does.
        self.grant_sources += u32::from(flags.grants_abilities());
        self.trigger_grant_sources += u32::from(flags.grants_triggers());
        // A player-level static (`player_statics_of`, the card grants).
        self.player_static_sources += u32::from(flags.has_player_static());
        // A replacement ability (Ajani Steadfast's emblem; `candidates`).
        self.replacement_sources += u32::from(flags.has_replacements());
        self.cbump();
        self.emit(Event::EmblemCreated {
            obj: id,
            def,
            controller,
        });
        id
    }

    /// Discard a card from hand (CR 701.8).
    pub(super) fn discard_card(&mut self, p: PlayerId, card: ObjId) {
        if self.discard_barred(p) {
            return;
        }
        self.log_event(TurnEvent::Discarded, p, 1);
        let def = self.objects[card].def;
        if !self
            .pool
            .get(def)
            .types
            .contains(crate::card::CardType::Land)
        {
            self.log_event(TurnEvent::NonlandDiscarded, p, 1);
        }
        self.emit(Event::Discard { player: p, card });
        if self
            .pool
            .get(def)
            .may_watch(&Event::Discard { player: p, card })
        {
            self.discard_this_triggers(p, card, def);
        }
        // Nephalia Academy, asked first: declining it leaves the other
        // ways the card may go (CR 616.1, the affected player's choice).
        if self.discard_top_cards > 0 && self.discard_by_opponent(p) && self.discard_to_top(p, card)
        {
            return;
        }
        // "If a spell or ability an opponent controls causes you to
        // discard this card, put it onto the battlefield instead of putting
        // it into your graveyard." (Wilt-Leaf Liege, CR 701.9b, 614.1): the
        // discard is made by the resolving spell or ability, the top of
        // the stack, of another player's. It is still discarded. Another
        // effect may replace the move too (Leyline of the Void): `p`
        // chooses (CR 616.1).
        if self.pool.get(def).opponent_discard_enters && self.discard_by_opponent(p) {
            self.propose(Proposed::ZoneChange {
                obj: card,
                to: Zone::Graveyard,
                to_top: true,
                controller: p,
                enter: Enter {
                    discard_enters: true,
                    ..Enter::default()
                },
            });
            return;
        }
        // CR 702.35a: a card with madness is discarded into exile, and its
        // trigger lets its owner cast it for the madness cost.
        let granted = self.pool.card_grants && self.granted_madness(card);
        if granted || self.pool.get(self.objects[card].def).madness.is_some() {
            let new = self.move_object(card, Zone::Exile, true);
            if let Some(o) = self.objects.get_mut(new)
                && o.zone == Zone::Exile
            {
                o.alt = AltCast::MadnessExiled;
                if granted {
                    self.exile_casts
                        .get_or_insert_with(Box::default)
                        .madness_granted
                        .push(new);
                }
                let Some(o) = self.objects.get_mut(new) else {
                    return;
                };
                let def = o.def;
                let ability = self.pool.builtin(crate::card::Builtin::Madness);
                self.queue_builtin(p, ability, new, def);
            }
            return;
        }
        let new = self.move_object(card, Zone::Graveyard, true);
        if self
            .objects
            .get(new)
            .is_some_and(|o| o.zone == Zone::Graveyard)
        {
            self.note_discarded(new);
        }
    }

    /// Remember `card`, in a graveyard, as discarded this turn.
    pub(super) fn note_discarded(&mut self, card: ObjId) {
        // Mayhem a permanent may give it later this turn (Green Goblin's
        // "Each nonland card in your graveyard has mayhem."): remembered
        // in a game with such a grant.
        if self.pool.card_grants || self.pool.get(self.objects[card].def).mayhem.is_some() {
            self.mayhem_discarded.push(card);
        }
        self.discarded_this_turn.push(card);
    }

    /// "When you discard this card" (CR 701.9): triggers from the card
    /// itself, controlled by the player discarding it; its source is the
    /// card as it was discarded (it has left the hand once the ability is
    /// put on the stack, and nothing reads it there).
    #[cold]
    #[inline(never)]
    fn discard_this_triggers(&mut self, p: PlayerId, card: ObjId, def: CardRef) {
        let by_opponent = self.discard_by_opponent(p);
        // Who controls the spell or ability making the discard.
        let causer = self
            .stack
            .last()
            .and_then(|s| self.objects.get(*s))
            .map(|o| o.controller);
        let abilities: SmallVec<[crate::card::AbilityId; 2]> = self
            .pool
            .get(def)
            .ability_ids
            .iter()
            .copied()
            .filter(|a| {
                matches!(self.pool.ability(*a),
                    crate::card::AbilityDef::Triggered(t) if t.trigger.discards_this()
                        // "When a spell or ability an opponent controls
                        // causes you to discard this card" (CR 701.9b).
                        && (by_opponent
                            || t.trigger != crate::card::TriggerSpec::DiscardedByOpponent))
            })
            .collect();
        for ability in abilities {
            // "that player loses 5 life" (Psychic Purge): the opponent
            // whose spell or ability it was, not the one who discarded.
            let trigger_player = match self.pool.ability(ability) {
                crate::card::AbilityDef::Triggered(t)
                    if t.trigger == crate::card::TriggerSpec::DiscardedByOpponent =>
                {
                    causer
                }
                _ => Some(p),
            };
            let timestamp = self.tick();
            self.pending_triggers.push(crate::state::PendingTrigger {
                trigger_other: None,
                controller: p,
                ability: crate::state::StackAbility {
                    ability,
                    source: card,
                    def,
                    trigger_obj: Some(card),
                    trigger_player,
                    trigger_amount: 0,
                },
                timestamp,
            });
        }
    }

    /// Whether a discard by `p` now is caused by a spell or ability another
    /// player controls (CR 701.9b): it is made as the top of the stack
    /// resolves, and that object is another player's. A discard as a cost,
    /// to hand size, or by `p`'s own spell or ability isn't.
    /// "If a spell or ability an opponent controls causes you to discard a
    /// card, you may reveal that card and put it on top of your library
    /// instead of putting it anywhere else." (Nephalia Academy, CR 614.1):
    /// `p` may, while controlling such a permanent. The card is still
    /// discarded. Whether it was put there.
    #[cold]
    #[inline(never)]
    fn discard_to_top(&mut self, p: PlayerId, card: ObjId) -> bool {
        use crate::decision::{Choice, DecisionKind};
        let Some(def) = self
            .battlefield
            .iter()
            .map(|id| &self.objects[*id])
            .find(|o| o.controller == p && self.pool.get(o.def).opponent_discard_top)
            .map(|o| o.def)
        else {
            return false;
        };
        if self.choose_mid(
            p,
            DecisionKind::YouMay { def },
            vec![Choice::Accept, Choice::Decline],
        ) != 0
        {
            return false;
        }
        self.reveal_in_hand(card);
        let new = self.move_object(card, Zone::Library, true);
        if self
            .objects
            .get(new)
            .is_some_and(|o| o.zone == Zone::Library)
        {
            self.reveal_in_library(new);
        }
        true
    }

    /// "Spells and abilities your opponents control can't cause you to
    /// discard cards ..." (Tamiyo, Collector of Tales; CR 701.9): whether
    /// what is resolving is an opponent's and `p` has that. Not even by
    /// choice ("unless you discard a card"), as `sacrifice_barred`.
    pub(super) fn discard_barred(&self, p: PlayerId) -> bool {
        self.player_static_sources > 0
            && self.discard_by_opponent(p)
            && self.has_player_static(
                p,
                crate::card::PlayerStaticKind::NoOpponentDiscardOrSacrifice,
            )
    }

    /// Whether `p` can discard `n` cards for what is resolving: an action
    /// that can't be taken in full can't be chosen (CR 608.2d, 118.3).
    pub(super) fn can_discard(&self, p: PlayerId, n: usize) -> bool {
        n == 0 || (self.player(p).hand.len() >= n && !self.discard_barred(p))
    }

    pub(super) fn discard_by_opponent(&self, p: PlayerId) -> bool {
        self.this_way.is_some()
            && self
                .stack
                .last()
                .and_then(|s| self.objects.get(*s))
                .is_some_and(|o| o.controller != p)
    }

    /// Puts one of the pool's built-in triggered abilities (madness,
    /// suspend, cascade) among the pending triggers, from `source`.
    pub(super) fn queue_builtin(
        &mut self,
        controller: PlayerId,
        ability: crate::card::AbilityId,
        source: ObjId,
        def: CardRef,
    ) {
        let timestamp = self.tick();
        self.pending_triggers.push(crate::state::PendingTrigger {
            trigger_other: None,
            controller,
            ability: crate::state::StackAbility {
                ability,
                source,
                def,
                trigger_obj: None,
                trigger_player: None,
                trigger_amount: 0,
            },
            timestamp,
        });
    }

    pub(super) fn remove_counters(&mut self, id: ObjId, kind: CounterKind, n: u32) {
        // "Remove a counter from this creature": one at a time, of the kind
        // the engine picks for the player (-1/-1 first, then kinds that
        // don't change power or toughness, then the rest).
        if kind == CounterKind::Any {
            for _ in 0..n {
                let Some(o) = self.objects.get(id) else {
                    return;
                };
                let has = |k: CounterKind| o.counters(k) > 0;
                let pick = if has(CounterKind::MinusOneMinusOne) {
                    Some(CounterKind::MinusOneMinusOne)
                } else {
                    o.counters
                        .iter()
                        .filter(|(_, c)| *c > 0)
                        .map(|(k, _)| *k)
                        .min_by_key(|k| (k.pt().is_some(), *k == CounterKind::PlusOnePlusOne))
                };
                let Some(k) = pick else {
                    return;
                };
                self.remove_counters(id, k, 1);
            }
            return;
        }
        let Some(o) = self.objects.get_mut(id) else {
            return;
        };
        let n = n.min(o.counters(kind));
        if o.zone != Zone::Battlefield || n == 0 {
            return;
        }
        o.remove_counters(kind, n);
        let defeated = kind == CounterKind::Defense && o.counters(kind) == 0;
        if kind == CounterKind::Oil {
            let p = o.controller;
            self.log_event(TurnEvent::OilRemoved, p, 1);
        }
        self.cbump();
        // CR 611.2b: "for as long as it has a blight counter on it" may end.
        if self.linked_durations > 0 {
            self.sba_touch();
        }
        self.emit(Event::CountersRemoved { obj: id, kind, n });
        // CR 310.12b: a Siege's intrinsic "When the last defense counter is
        // removed from this permanent, exile it, then you may cast it
        // transformed without paying its mana cost."
        if defeated
            && let Some(c) = self.characteristics(id)
            && c.is_battle()
            && c.has_subtype(crate::card::Subtype::SIEGE)
            // (An ability it may have lost: Dress Down.)
            && !self.printed_abilities_lost(id)
        {
            let ability = self.pool.builtin(crate::card::Builtin::SiegeDefeated);
            let controller = self.objects[id].controller;
            self.queue_builtin(controller, ability, id, c.def);
        }
    }

    /// Lock a Room's unlocked door ("Lock or unlock a door of target
    /// Room you control", CR 709.5): the permanent takes the definition of
    /// its remaining unlocked doors. Nothing triggers.
    pub(super) fn lock(&mut self, id: ObjId, door: u8) {
        let Some(o) = self.objects.get(id) else {
            return;
        };
        let Some(doors) = self.pool.get(o.def).doors.as_deref().copied() else {
            return;
        };
        let mut unlocked = doors.unlocked(o.def);
        if !unlocked[usize::from(door)] {
            return;
        }
        unlocked[usize::from(door)] = false;
        let flags = self.flags_of(&self.objects[id]);
        self.count_sources(flags, false, false);
        self.objects[id].def = doors.def_for(unlocked);
        let flags = self.flags_of(&self.objects[id]);
        self.count_sources(flags, false, true);
        self.cbump();
    }

    /// Unlock a Room's door (CR 709.5e-f): the permanent takes the
    /// definition of its new set of unlocked doors.
    pub(super) fn unlock(&mut self, id: ObjId, door: u8) {
        let Some(o) = self.objects.get(id) else {
            return;
        };
        let Some(doors) = self.pool.get(o.def).doors.as_deref().copied() else {
            return;
        };
        let mut unlocked = doors.unlocked(o.def);
        if unlocked[usize::from(door)] {
            return;
        }
        // "Porcelain Gallery's ability overrides all previous effects that
        // set the base power and toughness ... effects that start to apply
        // ... after Porcelain Gallery is unlocked will overwrite this" (its
        // ruling): an unlocked half's static abilities apply as of now. The
        // permanent has one such timestamp, so a half already unlocked with
        // static abilities of its own keeps it.
        let statics = |half: crate::card::CardRef| {
            self.pool
                .get(half)
                .abilities
                .iter()
                .any(|a| matches!(a, crate::card::AbilityDef::Static(_)))
        };
        let other = 1 - door;
        let restamp = statics(doors.half(door))
            && !(unlocked[usize::from(other)] && statics(doors.half(other)));
        unlocked[usize::from(door)] = true;
        if restamp {
            let t = self.tick();
            self.set_effect_timestamp(id, t);
        }
        let flags = self.flags_of(&self.objects[id]);
        self.count_sources(flags, false, false);
        self.objects[id].def = doors.def_for(unlocked);
        let flags = self.flags_of(&self.objects[id]);
        self.count_sources(flags, false, true);
        self.cbump();
        self.emit(Event::Unlocked {
            obj: id,
            door,
            fully: unlocked == [true, true],
        });
    }

    /// Destroy a permanent (CR 701.7), unless it is indestructible (CR
    /// 702.12b). Regeneration shields may replace it (CR 701.15).
    pub(super) fn destroy(&mut self, id: ObjId) {
        self.destroy_with(id, true);
    }

    pub(super) fn destroy_with(&mut self, id: ObjId, regenerate: bool) {
        if self.can_be_destroyed(id) {
            self.destroy_judged(id, regenerate, false);
        }
    }

    /// Destroy permanents all at once ("Destroy all creatures"): which of
    /// them can be, and what replaces the destruction of each, is judged on
    /// the battlefield as it is before any leaves. One that another of them
    /// makes indestructible stays ("only Knight Exemplar is destroyed", its
    /// ruling), and one enchanted by an Aura with umbra armor that would be
    /// destroyed too is saved (Hyena Umbra's ruling).
    pub(super) fn destroy_together(
        &mut self,
        ids: impl IntoIterator<Item = ObjId>,
        regenerate: bool,
    ) {
        let mut ids: SmallVec<[ObjId; 8]> = ids
            .into_iter()
            .filter(|id| self.is_in(*id, Zone::Battlefield) && self.can_be_destroyed(*id))
            .collect();
        // Those another permanent's replacement effect saves go first,
        // while it is still there.
        if ids.len() > 1 && self.replacement_sources > 0 {
            ids.sort_by_cached_key(|id| {
                !self.destruction_replaced_by_another(*id, regenerate, false)
            });
        }
        let together = self.begin_together(ids.len());
        for id in ids {
            // An Aura may have gone in place of what it enchanted.
            if self.is_in(id, Zone::Battlefield) {
                self.destroy_judged(id, regenerate, false);
            }
        }
        self.end_together(together);
    }

    /// CR 702.12b: an indestructible permanent can't be destroyed, so
    /// there is no destruction for a regeneration shield or another
    /// replacement to replace (the shield stays unused).
    pub(super) fn can_be_destroyed(&self, id: ObjId) -> bool {
        self.characteristics(id)
            .is_some_and(|c| !c.has(Keyword::Indestructible))
    }

    /// Destroy a permanent by a state-based action (CR 704.5g, 704.5h):
    /// not "as the result of an effect", so shield counters don't apply
    /// (CR 122.1c). The caller has judged that it can be destroyed.
    pub(super) fn destroy_by_rule(&mut self, id: ObjId) {
        self.destroy_judged(id, true, true);
    }

    /// Destroy a permanent that `can_be_destroyed`, judged before any
    /// destroyed with it left (it may be indestructible only since).
    fn destroy_judged(&mut self, id: ObjId, regenerate: bool, by_rule: bool) {
        // "That creature can't be regenerated this turn".
        let regenerate = regenerate && (self.no_regen.is_empty() || !self.no_regen.contains(&id));
        self.propose(Proposed::Destroy {
            obj: id,
            regenerate,
            by_rule,
        });
    }

    /// CR 702.26b: `id` phases out, and what's attached to it with it
    /// (`indirect`, CR 702.26g). It stays the same object, out of the
    /// battlefield list, so nothing sees it; it leaves combat. No zone
    /// change happens and nothing triggers (CR 702.26d).
    pub(super) fn phase_out(&mut self, id: ObjId, indirect: bool) {
        let Some(o) = self.objects.get(id) else {
            return;
        };
        if o.zone != Zone::Battlefield {
            return;
        }
        // "Until your next upkeep, target permanent can't phase out."
        // (Spatial Binding).
        if self.no_phase_out.iter().any(|(x, _)| *x == id) {
            return;
        }
        let controller = o.controller;
        let attached: SmallVec<[ObjId; 2]> = self
            .battlefield
            .iter()
            .copied()
            .filter(|a| self.objects[*a].attached_to == Some(id))
            .collect();
        // What is attached phases out with it, at the same time (CR
        // 702.26g): each is noted as it last existed before any of them
        // leaves, the Aura still on its creature.
        if !indirect {
            let mut all: SmallVec<[ObjId; 4]> = smallvec::smallvec![id];
            let mut i = 0;
            while i < all.len() {
                let host = all[i];
                for a in &self.battlefield {
                    if self.objects[*a].attached_to == Some(host) && !all.contains(a) {
                        all.push(*a);
                    }
                }
                i += 1;
            }
            all.retain(|x| !self.no_phase_out.iter().any(|(y, _)| y == x));
            // "Whenever this creature phases out" looks back in time (CR
            // 603.10): it triggers while the source is still there.
            for x in &all {
                let controller = self.objects[*x].controller;
                self.note_act(controller, Some(*x), crate::card::KeywordAction::PhaseOut);
            }
            for x in all {
                self.note_phasing_out(x);
            }
        }
        self.note_combat_left(id);
        self.remove_from_combat(id);
        self.stop_being_attacked(id);
        // The board counts are of the battlefield list, which it leaves.
        let (flags, legend) = {
            let o = &self.objects[id];
            (self.flags_of(o), self.legend_of(o))
        };
        self.legends_shift |= legend;
        self.count_sources(flags, legend, false);
        self.battlefield.retain(|x| *x != id);
        self.objects[id].zone = Zone::PhasedOut;
        // CR 702.26f: "for as long as you control it", "for as long as it
        // remains on the battlefield" end as it phases out.
        if let Some(e) = &mut self.exile_casts {
            e.playable.retain(|pe| {
                pe.source != id
                    || !matches!(
                        pe.until,
                        crate::card::PlayUntil::WhileYouControlSource
                            | crate::card::PlayUntil::WhileSourceRemains
                    )
            });
        }
        self.phased_out.push(crate::state::PhasedOut {
            id,
            controller,
            indirect,
            lock: crate::state::PhaseLock::None,
        });
        // Before what is attached follows: its static abilities have
        // stopped applying.
        self.cbump();
        for a in attached {
            self.phase_out(a, true);
        }
    }

    /// A permanent about to phase out, as it last existed: its abilities
    /// on the stack use that (CR 608.2h).
    fn note_phasing_out(&mut self, id: ObjId) {
        if let Some(characteristics) = self.characteristics(id) {
            let (attacking, blocking) = self.combat.as_ref().map_or((false, false), |c| {
                (c.attackers.iter().any(|a| a.id == id), c.is_blocking(id))
            });
            let object = self.objects[id].clone();
            let mutations = u8::try_from(self.times_mutated(id)).unwrap_or(u8::MAX);
            let attached = self.attached_as_it_leaves(id);
            self.lki.insert(
                id,
                LastKnown {
                    object,
                    characteristics,
                    moved_to: None,
                    attacking,
                    blocking,
                    attached,
                    host_left: false,
                    mutations,
                    x: 0,
                    spliced: None,
                    division: None,
                },
            );
        }
    }

    /// Whether a "can't phase in" lock still holds (`PhasedOut::lock`).
    fn phase_locked(&self, lock: crate::state::PhaseLock) -> bool {
        match lock {
            crate::state::PhaseLock::None => false,
            crate::state::PhaseLock::UntilTurnEnds(p, n) => {
                let begun = self.player(p).turns_begun;
                begun < n || (begun == n && self.active_player == p)
            }
            crate::state::PhaseLock::WhileControlled(id, p) => self
                .objects
                .get(id)
                .is_some_and(|o| o.zone == Zone::Battlefield && o.controller == p),
            crate::state::PhaseLock::UntilLeaves(..) => true,
        }
    }

    /// Whether `x` "can't phase in" now, by any means (CR 610.4). What
    /// phased out until something leaves only isn't brought back by an
    /// untap step (CR 610.4a).
    pub(in crate::engine) fn cant_phase_in(&self, x: &crate::state::PhasedOut) -> bool {
        !matches!(x.lock, crate::state::PhaseLock::UntilLeaves(..)) && self.phase_locked(x.lock)
    }

    /// CR 611.2b: "can't phase in for as long as you control this" ends
    /// for good once its controller has lost control of it.
    #[cold]
    #[inline(never)]
    pub(super) fn expire_phase_locks(&mut self) {
        for i in 0..self.phased_out.len() {
            let lock = self.phased_out[i].lock;
            if matches!(lock, crate::state::PhaseLock::WhileControlled(..))
                && !self.phase_locked(lock)
            {
                self.phased_out[i].lock = crate::state::PhaseLock::None;
            }
        }
    }

    /// CR 610.3: the permanents that phased out "until this leaves the
    /// battlefield" phase in right after `left` leave, tapped if the
    /// effect says so (becoming tapped isn't an event then). While
    /// "permanents can't phase in" they wait for an untap step after it.
    #[cold]
    #[inline(never)]
    fn phase_in_until(&mut self, left: &[ObjId]) {
        use crate::state::PhaseLock;
        let stuck = self.rule_in_force(crate::card::RuleKind::NoPhaseIn);
        let mut back: SmallVec<[ObjId; 2]> = SmallVec::new();
        for x in &mut self.phased_out {
            if let PhaseLock::UntilLeaves(by, tapped) = x.lock
                && left.contains(&by)
            {
                x.lock = PhaseLock::None;
                if tapped && let Some(o) = self.objects.get_mut(x.id) {
                    o.tapped = true;
                }
                back.push(x.id);
            }
        }
        if !stuck && !back.is_empty() {
            self.phase_in(back);
        }
    }

    /// CR 702.26a: the permanents that phased out under `p`'s control, to
    /// phase in in their untap step.
    pub(super) fn phasing_in(&self, p: PlayerId) -> SmallVec<[ObjId; 2]> {
        self.phased_out
            .iter()
            .filter(|x| x.controller == p && !x.indirect && !self.phase_locked(x.lock))
            .map(|x| x.id)
            .collect()
    }

    /// Phased-out permanents phase in together, with those that phased out
    /// with them (CR 702.26g); returns them all.
    pub(super) fn phase_in(&mut self, mut back: SmallVec<[ObjId; 2]>) -> SmallVec<[ObjId; 2]> {
        let mut i = 0;
        while i < back.len() {
            let id = back[i];
            for x in &self.phased_out {
                if x.indirect && self.objects.get(x.id).and_then(|o| o.attached_to) == Some(id) {
                    back.push(x.id);
                }
            }
            i += 1;
        }
        self.phased_out.retain(|x| !back.contains(&x.id));
        for id in &back {
            self.lki.remove(id);
            if let Some(o) = self.objects.get_mut(*id) {
                o.zone = Zone::Battlefield;
                self.battlefield.push(*id);
                let (flags, legend) = {
                    let o = &self.objects[*id];
                    (self.flags_of(o), self.legend_of(o))
                };
                self.count_sources(flags, legend, true);
            }
        }
        if !back.is_empty() {
            self.cbump();
            // An effect that gave it to another player may have ended while
            // it was phased out: it phases in under its owner's control
            // (March of Swirling Mist's ruling).
            self.control_dirty = true;
            self.sync_control();
            // "Whenever ... phases in" (King of the Oathbreakers).
            for id in &back {
                // One that phases in prepared gets a new copy, of the
                // prepare spell it has now (CR 722.3c).
                if self
                    .objects
                    .get(*id)
                    .is_some_and(crate::state::GameObject::prepared)
                {
                    self.note_prepared(*id);
                }
                self.emit(crate::event::Event::PhasedIn { obj: *id });
            }
        }
        back
    }

    fn destroy_now(&mut self, id: ObjId, by_rule: bool) {
        let Some(c) = self.characteristics(id) else {
            return;
        };
        let def = c.def;
        // "If a noncreature permanent under your control was destroyed
        // this turn by a spell or ability an opponent controlled" (Cobra
        // Trap): destroyed by the resolving spell or ability.
        if !by_rule
            && self.this_way.is_some()
            && !c.is_creature()
            && let Some(ctl) = self.objects.get(id).map(|o| o.controller)
            && self
                .stack
                .last()
                .and_then(|s| self.objects.get(*s))
                .is_some_and(|s| s.controller != ctl)
        {
            self.log_event(TurnEvent::NoncreatureDestroyedByOpponent, ctl, 1);
        }
        self.emit(Event::Destroyed { obj: id, def });
        self.move_object(id, Zone::Graveyard, true);
        self.note_moved_how(id, false);
    }
}

/// Whether `e` takes away every ability of what it affects.
fn removes_abilities(e: &crate::state::ContinuousEffect) -> bool {
    e.parts
        .iter()
        .any(|m| matches!(m, crate::card::Modification::RemoveAllAbilities))
}
