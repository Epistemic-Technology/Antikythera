//! Procedures of single Modern-legal cards: mana equal to a mana cost, a
//! power that becomes 20, a card cycled four times.

use super::{
    Choice, CounterKind, DecisionKind, EffectCtx, ObjId, PlayerId, Procedure, Target, Zone,
};
use crate::card::{Modification, PtValue};
use crate::mana::{Color, Mana, ManaCost, ManaSymbol};
use crate::state::GameState;
use smallvec::smallvec;

/// The colors a colored mana symbol may be paid with, none for another
/// (CR 107.4: hybrid and Phyrexian symbols are colored ones).
fn symbol_colors(s: ManaSymbol) -> Vec<Color> {
    match s {
        ManaSymbol::Colored(c) | ManaSymbol::TwoHybrid(c) | ManaSymbol::Phyrexian(c) => vec![c],
        ManaSymbol::Hybrid(a, b) | ManaSymbol::HybridPhyrexian(a, b) => vec![a, b],
        _ => Vec::new(),
    }
}

impl GameState {
    /// The procedures of this module: `named` are the objects and players
    /// `who` names.
    #[cold]
    pub(super) fn singles_procedure(
        &mut self,
        ctx: &mut EffectCtx,
        what: Procedure,
        named: &[Target],
    ) {
        use Procedure as P;
        let me = ctx.controller;
        match what {
            // Each in turn order (the card's ruling).
            P::MayDrawUpToThree => {
                for p in self.in_turn_order() {
                    if named.contains(&Target::Player(p)) {
                        let n = self.pick_number(p, ctx, 0, 3);
                        self.draw_cards_by(p, n);
                    }
                }
            }
            P::OtherBecomesFourThree => {
                if let Some(id) = ctx
                    .trigger_obj
                    .filter(|o| self.is_in(*o, Zone::Battlefield))
                    && self.asks_may(me, ctx)
                {
                    self.effect_until_end_of_turn(
                        ctx,
                        id,
                        smallvec![Modification::SetPt {
                            power: PtValue::Fixed(4),
                            toughness: PtValue::Fixed(3),
                        }],
                    );
                }
            }
            P::AddEnchantedCost => {
                // As it is, or as it was when the Aura last enchanted it; a
                // face-down permanent's definition has no mana cost.
                let host = self.object_or_lki(ctx.source).and_then(|o| o.attached_to);
                let cost = host
                    .and_then(|h| self.object_or_lki(h))
                    .map(|o| self.mana_cost_of(o).clone());
                if let Some(cost) = cost {
                    self.add_mana_of_cost(me, &cost);
                }
            }
            P::FourthCycleReturns => self.fourth_cycle(ctx),
            P::BoostTowardTwenty => {
                ctx.did = false;
                let Some(id) = self.source_permanent(ctx) else {
                    return;
                };
                let before = self.characteristics(id).map(|c| c.power);
                self.effect_until_end_of_turn(
                    ctx,
                    id,
                    smallvec![Modification::ModifyPt {
                        power: 1,
                        toughness: 0,
                    }],
                );
                let after = self.characteristics(id).map(|c| c.power);
                ctx.did = after.is_some_and(|n| i32::from(n) == 20) && before != after;
            }
            P::TimeCounterEitherWay => {
                if let Some(Target::Object(id)) = named.first() {
                    self.time_counter_either_way(ctx, *id);
                }
            }
            P::TopCardForThreeMana => self.top_card_for_mana(ctx),
            _ => {}
        }
    }

    /// The mana the symbols of `cost` represent, `p` choosing for a hybrid
    /// one (CR 106.8 to 106.11).
    fn add_mana_of_cost(&mut self, p: PlayerId, cost: &ManaCost) {
        for s in cost.symbols() {
            let mut options: Vec<Choice> =
                symbol_colors(*s).into_iter().map(Choice::Color).collect();
            let generic = match s {
                ManaSymbol::TwoHybrid(_) => {
                    options.push(Choice::Colorless);
                    2
                }
                ManaSymbol::Generic(n) => *n,
                ManaSymbol::Colorless | ManaSymbol::Snow => 1,
                _ => 0,
            };
            let i = if options.len() > 1 {
                self.choose_mid(p, DecisionKind::ChooseColor, options.clone())
            } else {
                0
            };
            let pool = &mut self.player_mut(p).mana_pool;
            if let Some(Choice::Color(c)) = options.get(i) {
                pool.add(Mana::Colored(*c));
            } else {
                for _ in 0..generic {
                    pool.add(Mana::Colorless);
                }
            }
        }
        self.bump();
    }

    /// Yidaro, Wandering Monster.
    fn fourth_cycle(&mut self, ctx: &EffectCtx) {
        const NAME: &str = "Yidaro, Wandering Monster";
        let me = ctx.controller;
        let times = self
            .cycled_this_game
            .iter()
            .filter(|(p, d)| *p == me && self.pool.get(*d).name == NAME)
            .count();
        let card = ctx.trigger_obj.unwrap_or(ctx.source);
        let card = Some(card).filter(|c| self.is_in(*c, Zone::Graveyard));
        if times >= 4 {
            if let Some(c) = card {
                self.move_object(c, Zone::Battlefield, false);
            }
            return;
        }
        if let Some(c) = card {
            self.move_object(c, Zone::Library, false);
        }
        // Even without the card (the card's ruling).
        self.shuffle_library(me);
    }

    /// Jhoira's Timebug.
    fn time_counter_either_way(&mut self, ctx: &EffectCtx, id: ObjId) {
        if self
            .objects
            .get(id)
            .is_none_or(|o| o.counters(CounterKind::Time) == 0)
        {
            return;
        }
        let def = self.source_def(ctx);
        let options = vec![Choice::Mode(0), Choice::Mode(1), Choice::Done];
        let i = self.choose_mid(ctx.controller, DecisionKind::ChooseOption { def }, options);
        let here = self.is_in(id, Zone::Battlefield);
        match (i, here) {
            (0, true) => self.remove_counters(id, CounterKind::Time, 1),
            (0, false) => self.remove_exiled_counters(id, CounterKind::Time, 1),
            (1, true) => {
                self.add_counters(id, CounterKind::Time, 1);
            }
            (1, false) => {
                if let Some(o) = self.objects.get_mut(id) {
                    o.add_counters(CounterKind::Time, 1);
                }
                self.bump();
            }
            _ => {}
        }
    }

    /// Omnath, Locus of All.
    fn top_card_for_mana(&mut self, ctx: &EffectCtx) {
        let me = ctx.controller;
        let Some(top) = self.player(me).library.last().copied() else {
            return;
        };
        self.objects[top].revealed |= 1 << me.index().min(7);
        let cost = self.mana_cost_of(&self.objects[top]).clone();
        let colored: Vec<Vec<Color>> = cost
            .symbols()
            .iter()
            .map(|s| symbol_colors(*s))
            .filter(|c| !c.is_empty())
            .collect();
        if colored.len() < 3 || !self.asks_may(me, ctx) {
            self.move_object(top, Zone::Hand, false);
            return;
        }
        // Its colors as a card in the library, not only its cost's.
        let is = self.characteristics(top).map(|c| c.colors);
        let options: Vec<Choice> = Color::ALL
            .into_iter()
            .filter(|c| is.is_some_and(|is| is.contains(*c)))
            .map(Choice::Color)
            .collect();
        for _ in 0..3 {
            let i = match options.len() {
                0 => break,
                1 => 0,
                _ => self.choose_mid(me, DecisionKind::ChooseColor, options.clone()),
            };
            if let Some(Choice::Color(c)) = options.get(i) {
                self.player_mut(me).mana_pool.add(Mana::Colored(*c));
            }
        }
        self.bump();
        self.reveal_into_hand(vec![top]);
    }
}
