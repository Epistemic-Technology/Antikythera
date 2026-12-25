//! Procedures about a payment, an "unless", or what a cost moved, and a
//! few others the cards with odd costs print.

use super::Characteristics;
use crate::card::{
    CardType, Cost, CounterKind, Procedure, SacCost, Supertype, ThisWay, TypeSet, UnlessCost,
};
use crate::decision::{Choice, DecisionKind};
use crate::engine::casting::EffectCtx;
use crate::engine::replace::Enter;
use crate::ids::{ObjId, PlayerId};
use crate::mana::{Color, ColorSet, Mana, ManaSymbol};
use crate::state::{AltCast, GameState, OBJ_DRAWN, Target, Zone};

/// A cost of one player's, asked for as an effect resolves.
fn one(cost: Cost, text: &str) -> [UnlessCost; 1] {
    [UnlessCost {
        cost,
        text: text.to_string(),
        ..UnlessCost::default()
    }]
}

fn generic(n: u32) -> Cost {
    Cost::parse(&format!("{{{n}}}"))
}

impl GameState {
    /// The procedures of this file; `named` is what the text names, `them`
    /// and `it` the first player and object of it.
    #[cold]
    #[allow(clippy::too_many_lines)] // one arm for each instruction
    pub(super) fn payment_procedure(
        &mut self,
        ctx: &mut EffectCtx,
        what: Procedure,
        named: &[Target],
        them: Option<PlayerId>,
        it: Option<ObjId>,
    ) {
        use Procedure as P;
        let me = ctx.controller;
        let src = ctx.source;
        match what {
            P::CounterIfNamedAsCard => {
                // "that card": the one the cost took from exile.
                let card = self
                    .this_way_moved(|m| m.from == Zone::Exile && m.to == Zone::Graveyard)
                    .first()
                    .copied();
                if let (Some(spell), Some(card)) = (it, card)
                    && self.name_now_or_last(spell) == self.name_now_or_last(card)
                {
                    self.counter_spell(spell, crate::card::CounteredTo::Graveyard, me);
                }
            }
            P::AddManaOfMilled => {
                for c in self.this_way_moved(|m| m.is(ThisWay::Milled)) {
                    let Some(o) = self.objects.get(c) else {
                        continue;
                    };
                    let cost = self.pool.get(o.def).mana_cost.clone();
                    for s in cost.symbols() {
                        let color = match s {
                            ManaSymbol::Colored(c)
                            | ManaSymbol::TwoHybrid(c)
                            | ManaSymbol::Phyrexian(c) => *c,
                            // Either color, as its controller chooses.
                            ManaSymbol::Hybrid(a, b) | ManaSymbol::HybridPhyrexian(a, b) => {
                                let options = vec![Choice::Color(*a), Choice::Color(*b)];
                                if self.choose_mid(me, DecisionKind::ChooseColor, options) == 0 {
                                    *a
                                } else {
                                    *b
                                }
                            }
                            _ => continue,
                        };
                        self.player_mut(me).mana_pool.add(Mana::Colored(color));
                    }
                }
                self.bump();
            }
            P::ThreeTypesSacrificed => {
                let types = self
                    .this_way
                    .as_ref()
                    .map(|l| {
                        l.moved
                            .iter()
                            .filter(|m| m.is(ThisWay::Sacrificed))
                            .filter_map(|m| self.lki.get(&m.old))
                            .fold(TypeSet::EMPTY, |t, l| t.union(l.characteristics.types))
                    })
                    .unwrap_or(TypeSet::EMPTY);
                if types.len() >= 3 {
                    for p in self.in_turn_order() {
                        if p != me {
                            self.lose_life(p, 3);
                        }
                    }
                    self.gain_life(me, 3);
                    self.draw_n(me, 3);
                }
            }
            P::DamageUnlessSacrificed => {
                let Some(it) = it else {
                    return;
                };
                let p = self.objects[it].controller;
                if self.can_be_sacrificed(it) && self.asks_may(p, ctx) {
                    self.sacrifice(it);
                } else {
                    let n = self.mana_value(&self.objects[it]);
                    self.deal_damage(it, Target::Player(p), n, false);
                }
            }
            P::DestroyUnlessLife => {
                let Some(it) = it else {
                    return;
                };
                let p = self.objects[it].controller;
                let life = self
                    .characteristics(it)
                    .map_or(0, |c| u32::try_from(c.toughness()).unwrap_or(0));
                let cost = Cost {
                    life,
                    ..Cost::default()
                };
                if !self.pay_unless_cost(ctx, p, &one(cost, "life")) {
                    self.destroy_with(it, false);
                }
            }
            P::SacrificePerCreatureUnlessPaid => self.sacrifice_per_creature_unless_paid(ctx),
            P::DiscardPerDrawnUnlessSacrifice => {
                let n = self.this_way_moved(|m| m.is(ThisWay::Drawn)).len();
                let cands: Vec<ObjId> = self
                    .permanents_of(me)
                    .filter(|c| self.can_be_sacrificed(*c))
                    .collect();
                let gone = self.pick_any(me, cands, n);
                let kept = u32::try_from(n - gone.len()).unwrap_or(0);
                for c in gone {
                    self.sacrifice(c);
                }
                for c in self.discard_picks(me, kept) {
                    self.discard_card(me, c);
                }
            }
            P::SacrificePerLifeUnlessDiscard => {
                for _ in 0..ctx.trigger_amount {
                    let own: Vec<ObjId> = self
                        .permanents_of(me)
                        .filter(|c| *c != src && self.can_be_sacrificed(*c))
                        .collect();
                    if own.is_empty() && self.player(me).hand.is_empty() {
                        break;
                    }
                    let discard = Cost::default().discard(1);
                    if !self.pay_unless_cost(ctx, me, &one(discard, "discard a card"))
                        && let Some(c) = self.pick_from(me, &own)
                    {
                        self.sacrifice(c);
                    }
                }
            }
            P::LosesUnlessSacrificesThatMany => {
                let (Some(p), n) = (them, ctx.trigger_amount) else {
                    return;
                };
                let cost = Cost {
                    count: n,
                    ..Cost::default().sacrifice(SacCost::Filter(crate::card::ObjFilter::default()))
                };
                if n > 0 && !self.pay_unless_cost(ctx, p, &one(cost, "sacrifice")) {
                    self.lose_life(p, n);
                }
            }
            P::TaintedPact => {
                let mut names: Vec<String> = Vec::new();
                while let Some(top) = self.player(me).library.last().copied() {
                    let c = self.move_object(top, Zone::Exile, true);
                    let name = self.name_now_or_last(c);
                    if names.contains(&name) {
                        break;
                    }
                    if self.is_in(c, Zone::Exile) && self.asks_may(me, ctx) {
                        self.put_in_hand(c);
                        break;
                    }
                    names.push(name);
                }
            }
            P::DestroyUnlessColorsDiffer => {
                // One that has become an illegal target is still compared
                // as it is or last was (CR 608.2h), but not destroyed.
                let both: Vec<ColorSet> = ctx
                    .targets
                    .iter()
                    .filter_map(|t| match t {
                        Target::Object(id) => Some(self.characteristics_or_lki(*id)?.colors),
                        Target::Player(_) => None,
                    })
                    .collect();
                if let [a, b] = both.as_slice()
                    && a == b
                {
                    let together = self.begin_together(named.len());
                    for t in named {
                        if let Target::Object(id) = t {
                            self.destroy_with(*id, false);
                        }
                    }
                    self.end_together(together);
                }
            }
            P::SylvanLibrary => {
                if !self.asks_may(me, ctx) {
                    return;
                }
                self.draw_n(me, 2);
                let drawn: Vec<ObjId> = self
                    .player(me)
                    .hand
                    .iter()
                    .copied()
                    .filter(|c| {
                        let o = &self.objects[*c];
                        o.marks & OBJ_DRAWN != 0 && o.timestamp >= self.turn_started_at
                    })
                    .collect();
                for c in self.pick_exactly(me, drawn, 2) {
                    let def = self.source_def(ctx);
                    let pays = self.payable_cost_life(me) >= 4
                        && self.choose_mid_labeled(
                            me,
                            DecisionKind::ChooseOption { def },
                            vec![Choice::Mode(0), Choice::Mode(1)],
                            vec![
                                "put it on top of your library".to_string(),
                                "pay 4 life".to_string(),
                            ],
                        ) == 1;
                    if pays {
                        self.pay_life(me, 4);
                    } else {
                        self.stack_on_top(me, me, vec![c]);
                    }
                }
            }
            P::SanityGrinding => {
                let top = self.reveal_top_of(me, 10);
                let blue = ColorSet::default().with(Color::Blue);
                let n: u32 = top
                    .iter()
                    .map(|c| self.pool.get(self.objects[*c].def).mana_cost.devotion(blue))
                    .sum();
                if let Some(p) = them
                    && n > 0
                {
                    self.mill(p, n);
                }
                let left = self.still_in(&top, Zone::Library);
                for c in self.put_in_order(me, left) {
                    self.move_object(c, Zone::Library, false);
                }
            }
            P::VerdantMastery => self.verdant_mastery(ctx),
            P::DiscardThreeIfAnyPays => {
                for p in self.in_turn_order() {
                    if self.pay_unless_cost(ctx, p, &one(generic(2), "{2}")) {
                        for c in self.discard_picks(me, 3) {
                            self.discard_card(me, c);
                        }
                        break;
                    }
                }
            }
            P::CounterUnlessGraveyardExiled => {
                let Some(it) = it else {
                    return;
                };
                let p = self.objects[it].controller;
                if self.asks_may(p, ctx) {
                    let all = self.player(p).graveyard.clone();
                    self.move_all(all, Zone::Exile);
                } else {
                    self.counter_spell(it, crate::card::CounteredTo::Graveyard, me);
                }
            }
            P::PutCreatureSharingTapped => {
                let tapped: Vec<Characteristics> = self
                    .this_way_moved(|m| m.is(ThisWay::Tapped))
                    .into_iter()
                    .filter_map(|c| self.characteristics_or_lki(c))
                    .collect();
                let hand = self.player(me).hand.clone();
                if let Some(c) = self.pick_one(me, &hand, true, |k| {
                    k.is_creature() && tapped.iter().all(|t| t.shares_creature_type(k))
                }) {
                    self.enter_all(vec![(c, me)], false);
                }
            }
            P::SearchFiveDoctors => {
                let kicked = self.objects.get(src).is_some_and(|o| o.cast.kicked());
                let doctor = self.pool.subtype_lookup("Doctor");
                self.note_search(me, me);
                let mut cands = self.searchable(me, me);
                cands.extend(self.player(me).graveyard.iter().copied());
                cands.retain(|c| doctor.is_some_and(|d| self.card_chars(*c).has_subtype(d)));
                let found = self.pick_any(me, cands, 5);
                if kicked {
                    self.enter_all(found.into_iter().map(|c| (c, me)).collect(), false);
                } else {
                    self.reveal_into_hand(found);
                }
                self.shuffle_library(me);
            }
            P::CounterUnlessPaysPerNamesake => {
                let Some(spell) = ctx.trigger_obj.filter(|s| self.is_in(*s, Zone::Stack)) else {
                    return;
                };
                let name = self.name_now_or_last(spell);
                let n: usize = self
                    .players_in_game()
                    .map(|p| {
                        self.player(p)
                            .graveyard
                            .iter()
                            .filter(|c| self.name_now_or_last(**c) == name)
                            .count()
                    })
                    .sum();
                let n = u32::try_from(n).unwrap_or(u32::MAX);
                let p = self.objects[spell].controller;
                if !self.pay_unless_cost(ctx, p, &one(generic(n), &format!("{{{n}}}"))) {
                    self.counter_spell(spell, crate::card::CounteredTo::Graveyard, me);
                }
            }
            P::ReturnIfSharesTypeWithExiled => {
                let exiled = self
                    .this_way_moved(|m| m.from == Zone::Hand && m.to == Zone::Exile)
                    .into_iter()
                    .filter(|c| self.objects.contains_key(*c))
                    .fold(TypeSet::EMPTY, |t, c| t.union(self.card_chars(c).types));
                if let Some(c) = it
                    && self.card_chars(c).types.intersects(exiled)
                {
                    self.put_in_hand(c);
                }
            }
            P::PayThatMuchDrawThatMany => {
                let n = ctx.trigger_amount;
                let cost = Cost::default().life(n);
                if n > 0 && self.pay_unless_cost(ctx, me, &one(cost, "life")) {
                    self.draw_n(me, n);
                }
            }
            P::PutCreatureCountersIfX => {
                let hand = self.player(me).hand.clone();
                if let Some(c) = self.pick_one(me, &hand, true, Characteristics::is_creature) {
                    let lands = self
                        .permanents_of(me)
                        .filter(|id| self.characteristics(*id).is_some_and(|k| k.is_land()))
                        .count();
                    let x = self.pool.get(self.objects[c].def).mana_cost.has_x();
                    self.put_onto_battlefield_with(
                        c,
                        me,
                        Enter {
                            counters: (x && lands > 0).then(|| {
                                (
                                    CounterKind::PlusOnePlusOne,
                                    u32::try_from(lands).unwrap_or(u32::MAX),
                                )
                            }),
                            ..Enter::default()
                        },
                    );
                }
            }
            P::CounterDiscardSpliced => {
                let Some(it) = it else {
                    return;
                };
                let p = self.objects[it].controller;
                let names: Vec<String> = self
                    .splices
                    .iter()
                    .filter(|s| s.spell == it)
                    .flat_map(|s| {
                        s.cards
                            .iter()
                            .map(|(_, d)| self.pool.get(*d).name.to_string())
                    })
                    .collect();
                self.counter_spell(it, crate::card::CounteredTo::Graveyard, me);
                self.reveal_hand(p);
                for c in self.player(p).hand.clone() {
                    if names.contains(&self.name_now_or_last(c)) {
                        self.discard_card(p, c);
                    }
                }
            }
            P::ExileUnlessDiscardCreature => {
                let cost = Cost {
                    discard_filter: Some(crate::card::ObjFilter {
                        types: TypeSet::of([CardType::Creature]),
                        ..crate::card::ObjFilter::default()
                    }),
                    ..Cost::default().discard(1)
                };
                if !self.pay_unless_cost(ctx, me, &one(cost, "discard a creature card"))
                    && self.is_in(src, Zone::Battlefield)
                {
                    self.move_object(src, Zone::Exile, false);
                }
            }
            P::CountersPerExiledManaValue => {
                let n: u32 = self
                    .this_way_moved(|m| m.from == Zone::Library && m.to == Zone::Exile)
                    .into_iter()
                    .filter_map(|c| self.objects.get(c))
                    .map(|o| self.mana_value(o))
                    .sum();
                if n > 0 && self.is_in(src, Zone::Battlefield) {
                    self.add_counters(src, CounterKind::PlusOnePlusOne, n);
                }
            }
            P::ReturnExiledWithTapped => {
                let cards = self
                    .exiled_with(src)
                    .map(|c| (c, self.objects[c].owner))
                    .collect();
                self.enter_all(cards, true);
            }
            P::BanThatManaValue => {
                // The spell as it is, or last was (X counts, CR 202.3e).
                let Some(mv) = ctx.trigger_obj.and_then(|s| {
                    let o = self
                        .objects
                        .get(s)
                        .or_else(|| self.lki.get(&s).map(|l| &l.object));
                    o.map(|o| self.mana_value(o))
                }) else {
                    return;
                };
                let spells = crate::card::ObjFilter {
                    mana_value: Some((crate::card::Cmp::Exactly, mv.try_into().unwrap_or(u8::MAX))),
                    ..crate::card::ObjFilter::default()
                };
                for p in self.in_turn_order() {
                    if p != me {
                        self.cast_bans.push(crate::state::CastBanEffect {
                            player: p,
                            spells: spells.clone(),
                            duration: crate::state::Duration::UntilYourNextTurn(me),
                            starts: None,
                        });
                    }
                }
                self.bump();
            }
            _ => debug_assert!(false, "not a payment procedure"),
        }
    }

    /// What this resolution or its costs moved and `ok` accepts, as the
    /// objects it became.
    fn this_way_moved(&self, ok: impl Fn(&crate::state::Moved) -> bool) -> Vec<ObjId> {
        self.this_way
            .as_ref()
            .map(|l| l.moved.iter().filter(|m| ok(m)).map(|m| m.new).collect())
            .unwrap_or_default()
    }

    /// An object's name, as it is or last was.
    fn name_now_or_last(&self, id: ObjId) -> String {
        self.objects
            .get(id)
            .or_else(|| self.lki.get(&id).map(|l| &l.object))
            .map(|o| self.obj_name(o).to_string())
            .unwrap_or_default()
    }

    /// Fade Away: each player in turn order says for how many of the
    /// creatures they control they pay {1}; then all sacrifice for the
    /// rest, a permanent each, together.
    fn sacrifice_per_creature_unless_paid(&mut self, ctx: &EffectCtx) {
        let owed: Vec<(PlayerId, u32)> = self
            .in_turn_order()
            .into_iter()
            .map(|p| (p, u32::try_from(self.creatures_of(p).count()).unwrap_or(0)))
            .collect();
        let mut picks = Vec::new();
        for (p, n) in owed {
            let ps = self.player(p);
            let sources = self.mana_sources(p);
            let most = (0..=n)
                .rev()
                .find(|k| {
                    let req = generic(*k).mana.requirements(0);
                    self.payable(p, &sources, &ps.mana_pool, &req, ps.life, None)
                })
                .unwrap_or(0);
            let paid = if most == 0 {
                0
            } else {
                u32::try_from(self.pick_number(p, ctx, 0, most)).unwrap_or(0)
            };
            if paid > 0 {
                self.pay(p, &generic(paid).mana.requirements(0));
            }
            let cands: Vec<ObjId> = self
                .permanents_of(p)
                .filter(|c| self.can_be_sacrificed(*c))
                .collect();
            picks.extend(self.pick_exactly(p, cands, (n - paid) as usize));
        }
        let together = self.begin_together(picks.len());
        for c in picks {
            self.sacrifice(c);
        }
        self.end_together(together);
    }

    fn verdant_mastery(&mut self, ctx: &EffectCtx) {
        let me = ctx.controller;
        let paid = self
            .objects
            .get(ctx.source)
            .is_some_and(|o| o.alt == AltCast::AltCost);
        let mut found = self.search_some(me, me, 4, |c| {
            c.is_land() && c.supertypes.contains(Supertype::Basic)
        });
        for c in &found {
            self.reveal_in_library(*c);
        }
        let mut enter: Vec<(ObjId, PlayerId)> = Vec::new();
        if paid && let Some(c) = self.pick_from(me, &found) {
            let others: Vec<PlayerId> = self
                .in_turn_order()
                .into_iter()
                .filter(|p| *p != me)
                .collect();
            let k = if others.len() > 1 {
                let options = others
                    .iter()
                    .map(|p| Choice::Target(Target::Player(*p)))
                    .collect();
                self.choose_mid(me, DecisionKind::ChooseCard, options)
            } else {
                0
            };
            if let Some(p) = others.get(k) {
                enter.push((c, *p));
                found.retain(|x| *x != c);
            }
        }
        let mine = self.pick_exactly(me, found.clone(), 2);
        found.retain(|c| !mine.contains(c));
        enter.extend(mine.into_iter().map(|c| (c, me)));
        self.enter_all(enter, true);
        self.reveal_into_hand(found);
        self.shuffle_library(me);
    }
}
