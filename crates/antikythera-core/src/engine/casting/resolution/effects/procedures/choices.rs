//! Procedures where other players, or chance, choose (group g10 of the
//! 2026-12-25 wave).

use super::{
    Characteristics, Choice, CounterKind, DecisionKind, Duration, EffectCtx, ObjId, PlayerId,
    Procedure, Target, Zone,
};
use crate::card::{ChoiceKind, Cost, Effect, Keyword, Recipient, UnlessCost};
use crate::engine::replace::Enter;
use crate::event::Event;
use crate::state::GameState;

/// A cost one player may pay as an effect resolves.
fn cost_of(cost: Cost, text: &str) -> [UnlessCost; 1] {
    [UnlessCost {
        cost,
        text: text.to_string(),
        ..UnlessCost::default()
    }]
}

/// A Plains: the land type of white (CR 305.6).
fn is_plains(c: &Characteristics) -> bool {
    c.subtypes
        .iter()
        .any(|s| s.basic_color() == Some(crate::mana::Color::White))
}

impl GameState {
    /// The procedures of this module: `it` and `them` are the object and
    /// the player `who` names, `named` all of them.
    #[cold]
    #[allow(clippy::too_many_lines)] // one arm per procedure
    pub(super) fn choice_procedure(
        &mut self,
        ctx: &mut EffectCtx,
        what: Procedure,
        named: &[Target],
        it: Option<ObjId>,
        them: Option<PlayerId>,
    ) {
        use Procedure as P;
        let me = ctx.controller;
        match what {
            P::EachDoomCounter => {
                // Chosen in turn order, put on all at once (its ruling).
                let all = self.permanents_that(|c| !c.is_land());
                let mut picks = Vec::new();
                for p in self.in_turn_order() {
                    picks.extend(self.pick_from(p, &all));
                }
                self.counters_on_all(&picks, CounterKind::Doom, 1);
            }
            P::DiscardsOfOthersChoice => {
                let Some(p) = them else { return };
                for (hand_of, chooser) in [(me, p), (p, me)] {
                    self.reveal_hand(hand_of);
                    let hand = self.player(hand_of).hand.clone();
                    if let Some(c) = self.pick_from(chooser, &hand) {
                        self.discard_card(hand_of, c);
                    }
                }
            }
            P::SearchThenTheyName => self.search_then_they_name(ctx, them),
            P::EachDestroysFourLands => {
                let Some(p) = them else { return };
                for q in [me, p] {
                    // Its ruling: not one with indestructible.
                    let lands: Vec<ObjId> = self
                        .permanents_that(|c| c.is_land() && !c.has(Keyword::Indestructible))
                        .into_iter()
                        .filter(|id| self.objects[*id].controller == q)
                        .collect();
                    let four = self.pick_exactly(q, lands, 4);
                    self.destroy_all(&four);
                }
            }
            P::LandsControllerMovesAura => {
                // Kudzu: the land as it last existed if it is gone.
                let Some(p) = ctx
                    .trigger_obj
                    .and_then(|id| self.controller_now_or_last(id))
                else {
                    return;
                };
                if !self.is_in(ctx.source, Zone::Battlefield) {
                    return;
                }
                let on = self.objects[ctx.source].attached_to;
                let lands: Vec<ObjId> = self
                    .could_host(ctx.source)
                    .into_iter()
                    .filter(|id| Some(*id) != on)
                    .collect();
                if let Some(land) = self.pick_or_stop(p, &lands, Choice::Decline) {
                    self.attach(ctx.source, land);
                }
            }
            P::ExileUnchosenCreatures => {
                let creatures = self.creatures();
                let mine: Vec<ObjId> = creatures
                    .iter()
                    .copied()
                    .filter(|id| self.objects[*id].controller == me)
                    .collect();
                let Some(first) = self.pick_from(me, &mine) else {
                    return;
                };
                let most = self.characteristics(first).map_or(0, |c| c.power());
                let mut chosen = vec![first];
                for p in self.in_turn_order() {
                    if p == me {
                        continue;
                    }
                    let theirs: Vec<ObjId> = creatures
                        .iter()
                        .copied()
                        .filter(|id| {
                            self.objects[*id].controller == p
                                && self.characteristics(*id).is_some_and(|c| c.power() <= most)
                        })
                        .collect();
                    chosen.extend(self.pick_from(p, &theirs));
                }
                let rest = creatures
                    .into_iter()
                    .filter(|id| !chosen.contains(id))
                    .collect();
                self.move_all(rest, Zone::Exile);
            }
            P::RevealRandomDiscardNamed => {
                let Some(p) = them else { return };
                let seen = self.reveal_at_random(p, ctx.x as usize);
                for c in seen {
                    if self.has_chosen_name(c, ctx.chosen) {
                        self.discard_card(p, c);
                    }
                }
            }
            P::RandomDiscardUnlessLife => {
                let Some(p) = them else { return };
                for c in self.reveal_at_random(p, 1) {
                    let life = if self.card_chars(c).is_land() {
                        1
                    } else {
                        self.mana_value(&self.objects[c])
                    };
                    let cost = Cost {
                        life,
                        ..Cost::default()
                    };
                    if !self.pay_unless_cost(ctx, p, &cost_of(cost, "life")) {
                        self.discard_card(p, c);
                    }
                }
            }
            P::PlainsForDifference => self.plains_for_difference(ctx),
            P::TapAndLoseLandUnlessPaid => {
                let cost = Cost::parse("{B}{B}{B}");
                if self.pay_unless_cost(ctx, me, &cost_of(cost, "{B}{B}{B}")) {
                    return;
                }
                if !ctx.source_left && self.is_in(ctx.source, Zone::Battlefield) {
                    self.tap(ctx.source);
                }
                let lands: Vec<ObjId> = self
                    .permanents_that(Characteristics::is_land)
                    .into_iter()
                    .filter(|id| self.objects[*id].controller == me)
                    .collect();
                let opponent = self.next_player_in_game(me);
                if let Some(land) = self.pick_from(opponent, &lands) {
                    self.sacrifice(land);
                }
            }
            P::RandomHost => {
                // The card this Aura became in the graveyard; not targeted.
                let hosts: Vec<ObjId> = match self.current_object(ctx.source) {
                    Some(card) => self.could_host(card),
                    None => Vec::new(),
                };
                if let Some(host) = self.one_at_random(&hosts) {
                    ctx.created = Some(host);
                    self.return_attached(ctx, Recipient::CreatedObject);
                }
            }
            P::ReturnAttachedToFoes => {
                // Still one of the opponents of the player who chose it
                // (CR 608.2b).
                let chooser = ctx
                    .trigger_obj
                    .and_then(|id| self.controller_now_or_last(id));
                if it.is_some_and(|id| Some(self.objects[id].controller) != chooser) {
                    self.return_attached(ctx, Recipient::Target(0));
                }
            }
            P::CurseMovesOn => {
                if ctx.source_left || !self.is_in(ctx.source, Zone::Battlefield) {
                    return;
                }
                let now = self.objects[ctx.source].attached_player();
                let others: Vec<PlayerId> = self
                    .players_in_game()
                    .filter(|p| *p != me && Some(*p) != now)
                    .filter(|p| !self.player_shielded_from_aura(*p, ctx.source, me))
                    .collect();
                if others.is_empty() {
                    return;
                }
                let k = rand::Rng::random_range(&mut self.rng, 0..others.len());
                let o = &mut self.objects[ctx.source];
                o.targets.clear();
                o.targets.push(Target::Player(others[k]));
                // CR 613.7e, as `attach` does.
                let t = self.tick();
                match self.attached_at.iter_mut().find(|(o, _)| *o == ctx.source) {
                    Some((_, at)) => *at = t,
                    None => self.attached_at.push((ctx.source, t)),
                }
                self.cbump();
            }
            P::TwoPilesOpponentChooses => {
                let cards: Vec<ObjId> = named
                    .iter()
                    .filter_map(|t| match t {
                        Target::Object(id) => Some(*id),
                        Target::Player(_) => None,
                    })
                    .collect();
                let mut exiled = Vec::new();
                let together = self.begin_together(cards.len());
                for c in cards {
                    exiled.push(self.move_object(c, Zone::Exile, false));
                }
                self.end_together(together);
                let exiled = self.still_in(&exiled, Zone::Exile);
                if exiled.is_empty() {
                    return;
                }
                let most = exiled.len();
                let first = self.pick_any(me, exiled.clone(), most);
                let second: Vec<ObjId> =
                    exiled.into_iter().filter(|c| !first.contains(c)).collect();
                let listed = |g: &Self, pile: &[ObjId]| {
                    let cards: Vec<String> = pile
                        .iter()
                        .map(|c| g.obj_name(&g.objects[*c]).to_string())
                        .collect();
                    if cards.is_empty() {
                        "the empty pile".to_string()
                    } else {
                        cards.join(", ")
                    }
                };
                let labels = vec![listed(self, &first), listed(self, &second)];
                let def = self.source_def(ctx);
                let opponent = self.next_player_in_game(me);
                let k = self.choose_mid_labeled(
                    opponent,
                    DecisionKind::ChooseOption { def },
                    vec![Choice::Mode(0), Choice::Mode(1)],
                    labels,
                );
                let (hand, graveyard) = if k == 0 {
                    (first, second)
                } else {
                    (second, first)
                };
                self.move_all(hand, Zone::Hand);
                self.move_all(graveyard, Zone::Graveyard);
            }
            P::FlipChosenNumber => {
                let n = self.pick_number(me, ctx, 1, 5);
                // One instruction: Edgar, King of Figaro wins every coin of it.
                let all = self.first_flips_won(me);
                let mut won = 0;
                for _ in 0..n {
                    let win = all || self.flip_one_coin(me);
                    self.emit(Event::FlippedCoin {
                        player: me,
                        won: win,
                    });
                    won += usize::from(win);
                }
                self.draw_cards_by(me, won);
                for _ in won..n {
                    self.deal_damage(ctx.source, Target::Player(me), 2, false);
                }
                if won == 5 {
                    // `true`: for the whole turn, not one spell.
                    self.next_spell_free
                        .push((me, crate::card::ObjFilter::default(), true));
                }
            }
            P::CopyThenReselectAtRandom => {
                let Some(spell) = it.filter(|id| self.is_in(*id, Zone::Stack)) else {
                    return;
                };
                let copy = self.copy_spell_object(spell, me, false, None);
                for s in std::iter::once(spell).chain(copy) {
                    self.reselect_at_random(s, me);
                }
            }
            P::OpponentMayTakeCreature => {
                // Gone, its effect would last no time (CR 611.2b).
                if ctx.source_left || !self.is_in(ctx.source, Zone::Battlefield) {
                    return;
                }
                self.tap(ctx.source);
                let mine: Vec<ObjId> = self
                    .creatures()
                    .into_iter()
                    .filter(|id| self.objects[*id].controller == me)
                    .collect();
                let opponent = self.next_player_in_game(me);
                if let Some(id) = self.pick_or_stop(opponent, &mine, Choice::Decline) {
                    let lasts = Duration::WhileOnBattlefield(ctx.source);
                    self.linked_durations += 1;
                    self.hand_over(ctx, id, opponent, lasts);
                    self.cbump();
                    self.sync_control();
                }
            }
            P::PlainsSparedByTapping => self.plains_spared_by_tapping(),
            P::EachMayCounterThenPeace => {
                // You first, then the others in turn order; the counters go
                // on together (its rulings).
                let mut picks = Vec::new();
                let mut order = self.in_turn_order();
                if let Some(i) = order.iter().position(|p| *p == me) {
                    order.rotate_left(i);
                }
                for p in order {
                    let own: Vec<ObjId> = self
                        .creatures()
                        .into_iter()
                        .filter(|id| self.objects[*id].controller == p)
                        .collect();
                    if let Some(id) = self.pick_or_stop(p, &own, Choice::Decline) {
                        picks.push(id);
                        let pair = (p, me);
                        if p != me && !self.attack_bans_until.contains(&pair) {
                            self.attack_bans_until.push(pair);
                        }
                    }
                }
                self.counters_on_all(&picks, CounterKind::PlusOnePlusOne, 2);
            }
            P::DrawUnlessAttacked => {
                // Attacks on a planeswalker or a battle don't count (its
                // ruling). "Otherwise, ..." follows.
                let several = self.players_in_game().count() > 2;
                let attacked = ctx.trigger_player.is_some_and(|p| {
                    self.player_attackers_this_turn.iter().any(|(id, q)| {
                        *q == me && (!several || self.controller_now_or_last(*id) == Some(p))
                    })
                });
                if !attacked {
                    self.draw_n(me, 1);
                }
                ctx.did = !attacked;
            }
            P::TakesThisCard => {
                let Some(p) = them else { return };
                if let Some(card) = self
                    .current_object_from_battlefield(ctx.source)
                    .filter(|c| self.is_in(*c, Zone::Graveyard))
                {
                    self.put_onto_battlefield_with(card, p, Enter::default());
                }
            }
            _ => unreachable!("not a procedure of this module"),
        }
    }

    /// Sphinx Ambassador. The card found is never shown: only whether it
    /// was put onto the battlefield tells (its ruling).
    fn search_then_they_name(&mut self, ctx: &EffectCtx, them: Option<PlayerId>) {
        let me = ctx.controller;
        let Some(p) = them else { return };
        self.note_search(me, p);
        let cards = self.searchable(me, p);
        let found = self.pick_from(me, &cards);
        let def = self.source_def(ctx);
        let kind = ChoiceKind::CardName {
            nonland: false,
            look: false,
        };
        let name = self.choose_kind(p, kind, def);
        if let Some(c) = found
            && self.card_chars(c).is_creature()
            && !self.has_chosen_name(c, name)
            && self.asks_may(me, ctx)
        {
            self.put_onto_battlefield_with(c, me, Enter::default());
        }
        self.shuffle_library(p);
    }

    /// Boreas Charger: with no opponent ahead on lands the library is still
    /// searched and shuffled, for nothing (its ruling).
    fn plains_for_difference(&mut self, ctx: &EffectCtx) {
        let me = ctx.controller;
        let lands = |g: &Self, p: PlayerId| {
            g.permanents_of(p)
                .filter(|id| g.characteristics(*id).is_some_and(|c| c.is_land()))
                .count()
        };
        let mine = lands(self, me);
        let ahead: Vec<PlayerId> = self
            .in_turn_order()
            .into_iter()
            .filter(|p| *p != me && lands(self, *p) > mine)
            .collect();
        let chosen = if ahead.len() > 1 {
            let options = ahead
                .iter()
                .map(|p| Choice::Target(Target::Player(*p)))
                .collect();
            let def = self.source_def(ctx);
            ahead[self.choose_mid(me, DecisionKind::ChooseOption { def }, options)]
        } else {
            ahead.first().copied().unwrap_or(me)
        };
        let n = lands(self, chosen).saturating_sub(mine);
        let found = self.search_some(me, me, n, is_plains);
        for c in &found {
            self.reveal_in_library(*c);
        }
        let first = self.pick_from(me, &found);
        if let Some(c) = first {
            self.put_onto_battlefield_with(
                c,
                me,
                Enter {
                    tapped: true,
                    ..Enter::default()
                },
            );
        }
        for c in found {
            if Some(c) != first {
                self.put_in_hand(c);
            }
        }
        self.shuffle_library(me);
    }

    /// Raiding Party.
    fn plains_spared_by_tapping(&mut self) {
        let mut tapped = Vec::new();
        for p in self.in_turn_order() {
            let white: Vec<ObjId> = self
                .creatures()
                .into_iter()
                .filter(|id| {
                    let o = &self.objects[*id];
                    o.controller == p
                        && !o.tapped
                        && self
                            .characteristics(*id)
                            .is_some_and(|c| c.colors.contains(crate::mana::Color::White))
                })
                .collect();
            let most = white.len();
            for id in self.pick_any(p, white, most) {
                tapped.push((p, id));
            }
        }
        for (_, id) in &tapped {
            self.tap(*id);
        }
        let plains = self.permanents_that(is_plains);
        let mut spared: Vec<ObjId> = Vec::new();
        for (p, id) in tapped {
            if self.objects.get(id).is_some_and(|o| o.tapped) {
                let left: Vec<ObjId> = plains
                    .iter()
                    .copied()
                    .filter(|l| !spared.contains(l))
                    .collect();
                spared.extend(self.pick_any(p, left, 2));
            }
        }
        let doomed: Vec<ObjId> = plains.into_iter().filter(|l| !spared.contains(l)).collect();
        self.destroy_all(&doomed);
    }

    /// The source's card comes back from the graveyard attached to `host`,
    /// under the ability's controller's control.
    fn return_attached(&mut self, ctx: &mut EffectCtx, host: Recipient) {
        self.apply_effect(
            ctx,
            &Effect::ReturnToBattlefield {
                what: Recipient::Source,
                counters: None,
                tapped: false,
                under_you: true,
                under_opponent: false,
                attached: Some(host),
                more: None,
                if_creature: false,
                transformed: false,
            },
        );
    }

    /// The permanents whose characteristics are `ok`.
    fn permanents_that(&self, ok: impl Fn(&Characteristics) -> bool) -> Vec<ObjId> {
        self.battlefield
            .iter()
            .copied()
            .filter(|id| self.characteristics(*id).is_some_and(|c| ok(&c)))
            .collect()
    }

    /// The permanents the Aura `aura` (on the battlefield or a card in a
    /// graveyard) could be attached to (CR 303.4).
    fn could_host(&self, aura: ObjId) -> Vec<ObjId> {
        let Some(spec) = self.pool.get(self.objects[aura].def).enchant() else {
            return Vec::new();
        };
        let controller = self.objects[aura].controller;
        self.battlefield
            .iter()
            .copied()
            .filter(|id| *id != aura && self.could_enchant(aura, spec, *id, controller))
            .collect()
    }

    fn one_at_random(&mut self, ids: &[ObjId]) -> Option<ObjId> {
        if ids.is_empty() {
            return None;
        }
        let k = rand::Rng::random_range(&mut self.rng, 0..ids.len());
        Some(ids[k])
    }

    /// `p` reveals `n` cards at random from their hand, or all of it.
    fn reveal_at_random(&mut self, p: PlayerId, n: usize) -> Vec<ObjId> {
        let mut hand = self.player(p).hand.clone();
        rand::seq::SliceRandom::shuffle(hand.as_mut_slice(), &mut self.rng);
        hand.truncate(n);
        for c in &hand {
            self.reveal_in_hand(*c);
        }
        hand
    }

    fn counters_on_all(&mut self, ids: &[ObjId], kind: CounterKind, n: u32) {
        let together = self.begin_together(ids.len());
        for id in ids {
            self.add_counters(*id, kind, n);
        }
        self.end_together(together);
    }

    fn controller_now_or_last(&self, id: ObjId) -> Option<PlayerId> {
        self.objects
            .get(id)
            .or_else(|| self.lki.get(&id).map(|l| &l.object))
            .map(|o| o.controller)
    }

    /// Chef's Kiss: each target of `spell` becomes one chosen at random
    /// among its legal targets that aren't `not` or a permanent they
    /// control; with none, it stays (its rulings).
    fn reselect_at_random(&mut self, spell: ObjId, not: PlayerId) {
        let Some(o) = self.objects.get(spell).filter(|o| o.zone == Zone::Stack) else {
            return;
        };
        let controller = o.controller;
        let specs = crate::state::targets_in(&self.pool, o).to_vec();
        let mut changed = false;
        for i in 0..self.objects[spell].targets.len() {
            let Some(spec) = crate::card::spec_for(&specs, i) else {
                break;
            };
            let now = self.objects[spell].targets[i];
            if now.is_none() {
                continue;
            }
            let options: Vec<Target> =
                self.legal_targets(controller, spec, Some(spell))
                    .into_iter()
                    .filter(|t| match t {
                        Target::Player(p) => *p != not,
                        Target::Object(id) => {
                            *id != spell
                                && self.objects.get(*id).is_some_and(|o| {
                                    o.zone != Zone::Battlefield || o.controller != not
                                })
                        }
                    })
                    .filter(|t| {
                        // Relations between targets ("another target ...").
                        let mut trial = self.objects[spell].targets.clone();
                        trial[i] = *t;
                        self.targets_legal(
                            controller,
                            &specs,
                            &trial,
                            Some(spell),
                            None,
                            None,
                            0,
                            &|i| self.target_part(spell, i),
                        )
                        .get(i)
                        .copied()
                        .unwrap_or(true)
                    })
                    .collect();
            if options.is_empty() {
                continue;
            }
            let k = rand::Rng::random_range(&mut self.rng, 0..options.len());
            if options[k] != now {
                self.objects[spell].targets[i] = options[k];
                changed = true;
            }
        }
        if changed {
            self.cbump();
            self.emit_targeted_objects(spell);
        }
    }
}
