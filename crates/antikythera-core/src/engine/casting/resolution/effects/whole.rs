//! Whole sentences: instructions one or two cards print, each its own act
//! (`Effect::Whole`), mostly choices, guesses and bids by several players.

use crate::card::{ChoiceKind, Effect, Keyword, Recipient, WholeAct};
use crate::decision::{Choice, DecisionKind};
use crate::engine::casting::EffectCtx;
use crate::ids::{ObjId, PlayerId};
use crate::state::{Chosen, GameState, Target, Zone};
use smallvec::SmallVec;

/// The highest number offered to a player asked for any number: past any
/// life total or damage that matters.
const HIGHEST: u32 = 20;

/// `n` generic mana.
fn generic(n: u32) -> crate::mana::ManaRequirement {
    crate::mana::ManaRequirement {
        generic: n,
        ..Default::default()
    }
}

impl GameState {
    /// "`p` may pay any amount of mana": the amount paid, 0 for none.
    fn pay_any_amount(&mut self, p: PlayerId, source: ObjId) -> u32 {
        let max = (1u32..=99)
            .take_while(|&n| self.can_pay(p, &generic(n)))
            .last()
            .unwrap_or(0);
        if max == 0 {
            return 0;
        }
        let pick = self.choose_mid(
            p,
            DecisionKind::ChooseX { spell: source },
            (0..=max).map(Choice::X).collect(),
        );
        let n = u32::try_from(pick).unwrap_or(0).min(max);
        if n > 0 {
            self.pay(p, &generic(n));
        }
        n
    }

    /// `p` taps every land they control with a mana ability (Power Sink).
    fn tap_mana_lands(&mut self, p: PlayerId) {
        let filter = crate::card::ObjFilter {
            types: crate::card::TypeSet::of([crate::card::CardType::Land]),
            status: crate::card::StatusQuals {
                has_mana_ability: true,
                ..Default::default()
            },
            ..Default::default()
        };
        let lands: SmallVec<[ObjId; 16]> = self
            .permanents_of(p)
            .filter(|id| {
                !self.objects[*id].tapped
                    && self
                        .characteristics(*id)
                        .is_some_and(|c| c.is_land() && self.status_ok(&filter, *id))
            })
            .collect();
        for id in lands {
            self.tap(id);
        }
        self.player_mut(p).mana_pool = crate::mana::ManaPool::default();
        self.player_mut(p).treasure_mana = crate::mana::ManaPool::default();
        self.restricted_pool.retain(|r| r.player != p);
    }

    /// `Effect::Whole`.
    #[allow(clippy::too_many_lines)] // one arm per act
    pub(in crate::engine::casting) fn whole_effect(
        &mut self,
        ctx: &mut EffectCtx,
        act: WholeAct,
        who: Option<Recipient>,
    ) {
        let you = ctx.controller;
        let named = who.map(|r| self.recipients(ctx, r));
        // The player named, or an opponent (the next in turn order).
        let player = match &named {
            None => Some(self.opponent(you)),
            Some(ts) => ts.iter().find_map(|t| match t {
                Target::Player(p) => Some(*p),
                Target::Object(_) => None,
            }),
        };
        match act {
            WholeAct::TypesReturn { battlefield } => self.types_return(ctx, battlefield),
            WholeAct::KeepSeven => self.keep_seven(),
            WholeAct::LoseMana => {
                let players: SmallVec<[PlayerId; 4]> = self.players_in_game().collect();
                for p in players {
                    self.player_mut(p).mana_pool = crate::mana::ManaPool::default();
                    self.player_mut(p).treasure_mana = crate::mana::ManaPool::default();
                }
                self.restricted_pool.clear();
            }
            WholeAct::TurnTax { block } => {
                self.turn_combat_taxes.push((block, ctx.x));
                // Looked for from now on, as `attack_you_taxes` is.
                self.attack_rule_sources += 1;
            }
            WholeAct::TapManaLands => {
                if let Some(p) = player {
                    self.tap_mana_lands(p);
                }
            }
            WholeAct::PayToPrevent => {
                if let Some(p) = player {
                    let paid = self.pay_any_amount(p, ctx.source);
                    let n = if self.rule_in_force(crate::card::RuleKind::DamageCantBePrevented) {
                        2
                    } else {
                        2u32.saturating_sub(paid)
                    };
                    if n > 0 {
                        self.apply_effect(
                            ctx,
                            &Effect::DealDamage {
                                amount: crate::card::Num::N(n),
                                to: who.unwrap_or(Recipient::You),
                            },
                        );
                    }
                }
            }
            WholeAct::PackDamage => {
                if let Some(Target::Object(id)) = named.and_then(|ts| ts.first().copied()) {
                    self.pack_damage(ctx, Some(id));
                } else {
                    self.pack_damage(ctx, None);
                }
            }
            WholeAct::ExileThreeZones => {
                let Some(p) = player else {
                    return;
                };
                if let Some(top) = self.player(p).library.last().copied() {
                    self.move_object(top, Zone::Exile, false);
                }
                for zone in [Zone::Graveyard, Zone::Hand] {
                    let cards = if zone == Zone::Hand {
                        self.player(p).hand.clone()
                    } else {
                        self.player(p).graveyard.clone()
                    };
                    if let Some(id) = self.pick_random(&cards) {
                        self.move_object(id, Zone::Exile, false);
                    }
                }
            }
            WholeAct::SetPickedAside => {
                if let Some(log) = self.this_way.as_mut() {
                    let chosen: SmallVec<[ObjId; 4]> =
                        log.chosen.iter().map(|(_, id)| *id).collect();
                    log.moved.retain(|m| !chosen.contains(&m.new));
                }
            }
            WholeAct::HandGambit => self.hand_gambit(ctx),
            WholeAct::NumbersWheel => self.numbers_wheel(ctx),
            WholeAct::NumbersOgre => self.numbers_ogre(ctx),
            WholeAct::BidLife => self.bid_life(ctx),
            WholeAct::GuessTop => {
                ctx.did = false;
                let Some(p) = player else {
                    return;
                };
                let guess = self.guess(ctx, p, "it is the chosen kind", "it isn't the chosen kind");
                let Some(top) = self.player(you).library.last().copied() else {
                    return;
                };
                self.reveal_in_library(top);
                let land = self.zone_characteristics(top, &self.objects[top]).is_land();
                let is = match ctx.chosen {
                    Chosen::LandOrNonland(l) => l == land,
                    _ => false,
                };
                ctx.did = guess == is;
            }
            WholeAct::GuessName => {
                ctx.did = false;
                let Some(p) = player else {
                    return;
                };
                let guess = self.guess(ctx, p, "it is in that hand", "it isn't in that hand");
                let def = self.source_def(ctx);
                let reveal = self.choose_mid(
                    you,
                    DecisionKind::YouMay { def },
                    vec![Choice::Accept, Choice::Decline],
                ) == 0;
                if !reveal {
                    return;
                }
                self.reveal_hand(you);
                let hand = self.player(you).hand.clone();
                let is = ctx.chosen.card_ref().is_some_and(|r| {
                    hand.iter()
                        .any(|id| self.pool.defs_share_name(self.objects[*id].def, r))
                });
                ctx.did = guess != is;
            }
            WholeAct::GuessManaValue => {
                ctx.did = false;
                let (Some(p), Some(card)) = (player, ctx.created) else {
                    return;
                };
                let guess = self.guess(
                    ctx,
                    p,
                    "its mana value is greater than 4",
                    "its mana value isn't greater than 4",
                );
                let is = self
                    .objects
                    .get(card)
                    .is_some_and(|o| self.mana_value(o) > 4);
                ctx.did = guess != is;
            }
            WholeAct::ChooseInHand => {
                let hand = self.player(you).hand.clone();
                ctx.created = self.choose_card_of(you, &hand);
                ctx.did = ctx.created.is_some();
            }
            WholeAct::RandomCreature => {
                let all: Vec<ObjId> = self
                    .battlefield
                    .iter()
                    .copied()
                    .filter(|id| self.is_creature_on_battlefield(*id))
                    .collect();
                ctx.created = self.pick_random(&all);
                ctx.did = ctx.created.is_some();
                if let Some(log) = self.this_way.as_mut() {
                    log.group = ctx.created.into_iter().collect();
                    // "Then destroy all other creatures.": all but it.
                    log.chosen = ctx.created.map(|id| (you, id)).into_iter().collect();
                    log.unchosen = all
                        .iter()
                        .copied()
                        .filter(|id| Some(*id) != ctx.created)
                        .collect();
                }
            }
            WholeAct::DiscardAnyRandom => {
                let n = u32::try_from(self.player(you).hand.len()).unwrap_or(u32::MAX);
                let k = self.number_up_to(ctx, you, n);
                self.discard_random_effect(ctx, crate::card::Num::N(k), Recipient::You);
            }
            WholeAct::ColorSpared => self.color_spared(ctx),
            WholeAct::RevealTop { count } => {
                let top = self.top_cards(you, usize::from(count));
                for id in &top {
                    self.reveal_in_library(*id);
                }
                if let Some(log) = self.this_way.as_mut() {
                    log.revealed.extend(top.iter().copied());
                }
                ctx.revealed = top;
            }
            WholeAct::TriggeringOwnerLoses => {
                let owner = ctx.trigger_obj.and_then(|id| {
                    self.objects
                        .get(id)
                        .map(|o| o.owner)
                        .or_else(|| self.lki.get(&id).map(|l| l.object.owner))
                });
                if let Some(p) = owner {
                    self.lose_by_effect(p);
                }
            }
            WholeAct::LeastPowerDestroyed => {
                let all: Vec<(ObjId, i32)> = self
                    .battlefield
                    .iter()
                    .filter_map(|id| {
                        let c = self.characteristics(*id)?;
                        c.is_creature().then(|| (*id, c.power()))
                    })
                    .collect();
                let least = all.iter().map(|(_, p)| *p).min();
                let mut tied: Vec<ObjId> = all
                    .into_iter()
                    .filter(|(_, p)| Some(*p) == least)
                    .map(|(id, _)| id)
                    .collect();
                // Its ruling: among those tied, one without indestructible
                // must be chosen while there is one.
                let can_die = |id: &ObjId| {
                    self.characteristics(*id)
                        .is_some_and(|c| !c.has(Keyword::Indestructible))
                };
                if tied.iter().any(can_die) {
                    tied.retain(can_die);
                }
                let pick = if tied.len() > 1 {
                    let options = tied.iter().map(|id| Choice::Sacrifice(*id)).collect();
                    let k = self.choose_mid(you, DecisionKind::ChooseCard, options);
                    tied.get(k).copied()
                } else {
                    tied.first().copied()
                };
                if let Some(id) = pick {
                    self.destroy_with(id, false);
                }
            }
            WholeAct::ExileTwoOfTen => {
                let top = self.top_cards(you, 10);
                let mut creatures: Vec<ObjId> = top
                    .into_iter()
                    .filter(|id| {
                        self.zone_characteristics(*id, &self.objects[*id])
                            .is_creature()
                    })
                    .collect();
                let mut chosen: SmallVec<[ObjId; 2]> = SmallVec::new();
                while chosen.len() < 2 && !creatures.is_empty() {
                    let mut options: Vec<Choice> = creatures
                        .iter()
                        .map(|id| Choice::Discard {
                            card: *id,
                            def: self.objects[*id].def,
                        })
                        .collect();
                    options.push(Choice::Done);
                    let k = self.choose_mid(you, DecisionKind::ChooseCard, options);
                    if k >= creatures.len() {
                        break;
                    }
                    chosen.push(creatures.remove(k));
                }
                for id in chosen {
                    self.move_object(id, Zone::Exile, false);
                }
                self.shuffle_library(you);
            }
            WholeAct::AnyGraveyardCreature => {
                let players: SmallVec<[PlayerId; 4]> = self.players_in_game().collect();
                let cards: Vec<ObjId> = players
                    .into_iter()
                    .flat_map(|p| self.player(p).graveyard.clone())
                    .filter(|id| {
                        self.zone_characteristics(*id, &self.objects[*id])
                            .is_creature()
                    })
                    .collect();
                ctx.created = self
                    .choose_card_of(you, &cards)
                    .map(|id| self.put_onto_battlefield(id, you));
            }
            WholeAct::GiveRevealed => {
                let Some(p) = player else {
                    return;
                };
                let def = self.source_def(ctx);
                let give = self.choose_mid(
                    p,
                    DecisionKind::YouMay { def },
                    vec![Choice::Accept, Choice::Decline],
                ) == 0;
                let zone = if give { Zone::Hand } else { Zone::Graveyard };
                for id in ctx.revealed.clone() {
                    if self
                        .objects
                        .get(id)
                        .is_some_and(|o| o.zone == Zone::Library)
                    {
                        let new = self.move_object(id, zone, false);
                        self.keep_known(new);
                    }
                }
                if !give {
                    self.draw_n(you, 5);
                }
            }
            WholeAct::OpponentCasts => {
                let Some(p) = player else {
                    return;
                };
                ctx.controller = p;
                self.apply_effect(
                    ctx,
                    &Effect::CastFree {
                        what: Some(Recipient::CreatedObject),
                        filter: None,
                        max_mv: None,
                        exile: false,
                        play: false,
                        more: crate::card::CastFreeMore::default(),
                    },
                );
                ctx.controller = you;
            }
        }
    }

    /// The top `n` cards of `p`'s library, the top one first.
    fn top_cards(&self, p: PlayerId, n: usize) -> Vec<ObjId> {
        self.player(p)
            .library
            .iter()
            .rev()
            .take(n)
            .copied()
            .collect()
    }

    /// One of `cards` at random.
    fn pick_random(&mut self, cards: &[ObjId]) -> Option<ObjId> {
        if cards.is_empty() {
            return None;
        }
        let i = rand::Rng::random_range(&mut self.rng, 0..cards.len());
        Some(cards[i])
    }

    /// `p` chooses one of `cards`.
    fn choose_card_of(&mut self, p: PlayerId, cards: &[ObjId]) -> Option<ObjId> {
        if cards.is_empty() {
            return None;
        }
        let options: Vec<Choice> = cards
            .iter()
            .map(|id| Choice::Discard {
                card: *id,
                def: self.objects[*id].def,
            })
            .collect();
        let k = self.choose_mid(p, DecisionKind::ChooseCard, options);
        cards.get(k).copied()
    }

    /// `p` chooses a number from 0 to `max`.
    fn number_up_to(&mut self, ctx: &EffectCtx, p: PlayerId, max: u32) -> u32 {
        let def = self.source_def(ctx);
        let options: Vec<Choice> = (0..=max).map(Choice::X).collect();
        let k = self.choose_mid(p, DecisionKind::ChooseOption { def }, options);
        u32::try_from(k).unwrap_or(0).min(max)
    }

    /// `p` guesses: whether they say `yes`.
    fn guess(&mut self, ctx: &EffectCtx, p: PlayerId, yes: &str, no: &str) -> bool {
        let def = self.source_def(ctx);
        self.choose_mid_labeled(
            p,
            DecisionKind::ChooseOption { def },
            vec![Choice::Mode(0), Choice::Mode(1)],
            vec![format!("guess {yes}"), format!("guess {no}")],
        ) == 0
    }

    /// "Each player chooses a creature type. Each player returns all
    /// creature cards of a type chosen this way from their graveyard to the
    /// battlefield." (Patriarch's Bidding); without `battlefield`, "each
    /// player chooses a creature type and returns any number of cards of
    /// that type from their graveyard to their hand" (Grave Sifter): in
    /// turn order, then all at once (CR 101.4).
    fn types_return(&mut self, ctx: &mut EffectCtx, battlefield: bool) {
        let def = self.source_def(ctx);
        let players = self.in_turn_order();
        let mut types: SmallVec<[crate::card::Subtype; 4]> = SmallVec::new();
        let mut moves: Vec<(PlayerId, ObjId)> = Vec::new();
        for p in players.iter().copied() {
            let Chosen::Subtype(t) =
                self.choose_kind(p, ChoiceKind::CreatureType { except: None }, def)
            else {
                continue;
            };
            types.push(t);
            if battlefield {
                continue;
            }
            let mut cards: Vec<ObjId> = self
                .player(p)
                .graveyard
                .iter()
                .copied()
                .filter(|id| {
                    self.zone_characteristics(*id, &self.objects[*id])
                        .has_subtype(t)
                })
                .collect();
            while !cards.is_empty() {
                let mut options: Vec<Choice> = cards
                    .iter()
                    .map(|id| Choice::Discard {
                        card: *id,
                        def: self.objects[*id].def,
                    })
                    .collect();
                options.push(Choice::Done);
                let k = self.choose_mid(p, DecisionKind::ChooseCard, options);
                if k >= cards.len() {
                    break;
                }
                moves.push((p, cards.remove(k)));
            }
        }
        if battlefield {
            for p in players {
                let cards: Vec<ObjId> = self
                    .player(p)
                    .graveyard
                    .iter()
                    .copied()
                    .filter(|id| {
                        let c = self.zone_characteristics(*id, &self.objects[*id]);
                        c.is_creature() && types.iter().any(|t| c.has_subtype(*t))
                    })
                    .collect();
                moves.extend(cards.into_iter().map(|id| (p, id)));
            }
        }
        if battlefield {
            self.entering.extend(moves.iter().map(|(_, id)| *id));
        }
        for (p, id) in moves {
            if battlefield {
                self.put_onto_battlefield(id, p);
            } else {
                // Every player saw which card it is.
                let new = self.move_object(id, Zone::Hand, false);
                self.keep_known(new);
            }
        }
    }

    /// "Each player chooses up to seven cards in their hand, then shuffles
    /// the rest into their library." (Worldpurge).
    fn keep_seven(&mut self) {
        let players = self.in_turn_order();
        let mut rest: Vec<(PlayerId, Vec<ObjId>)> = Vec::new();
        for p in players {
            let mut cards = self.player(p).hand.clone();
            for _ in 0..7 {
                if cards.is_empty() {
                    break;
                }
                let mut options: Vec<Choice> = cards
                    .iter()
                    .map(|id| Choice::Discard {
                        card: *id,
                        def: self.objects[*id].def,
                    })
                    .collect();
                options.push(Choice::Done);
                let k = self.choose_mid(p, DecisionKind::ChooseCard, options);
                if k >= cards.len() {
                    break;
                }
                cards.remove(k);
            }
            rest.push((p, cards));
        }
        for (p, cards) in rest {
            for id in cards {
                self.move_object(id, Zone::Library, false);
            }
            self.shuffle_library(p);
        }
    }

    /// "Tap all untapped Wolf creatures you control. Each Wolf tapped this
    /// way deals damage equal to its power to target creature. That
    /// creature deals damage equal to its power divided as its controller
    /// chooses among any number of those Wolves." (Master of the Wild
    /// Hunt): with the target gone, the ability doesn't resolve.
    fn pack_damage(&mut self, ctx: &EffectCtx, target: Option<ObjId>) {
        let you = ctx.controller;
        let wolf = self.pool.subtype_lookup("Wolf");
        let wolves: Vec<ObjId> = self
            .permanents_of(you)
            .filter(|id| {
                !self.objects[*id].tapped
                    && self
                        .characteristics(*id)
                        .is_some_and(|c| c.is_creature() && wolf.is_some_and(|w| c.has_subtype(w)))
            })
            .collect();
        for id in &wolves {
            self.tap(*id);
        }
        let Some(target) = target else {
            return;
        };
        let power = |s: &Self, id: ObjId| {
            s.characteristics_or_lki(id)
                .map_or(0, |c| u32::try_from(c.power()).unwrap_or(0))
        };
        for id in &wolves {
            let n = power(self, *id);
            self.deal_damage(*id, Target::Object(target), n, false);
        }
        let Some(chooser) = self.objects.get(target).map(|o| o.controller) else {
            return;
        };
        let mut left = power(self, target);
        // CR 601.2d doesn't apply: divided as it resolves, among any
        // number of them, so a Wolf may be given none; the last takes what
        // is left.
        let mut deal: Vec<(ObjId, u32)> = Vec::new();
        for (i, id) in wolves.iter().enumerate() {
            let n = if i + 1 == wolves.len() {
                left
            } else if left == 0 {
                0
            } else {
                let def = self.source_def(ctx);
                let options: Vec<Choice> = (0..=left).rev().map(Choice::X).collect();
                let k = self.choose_mid(chooser, DecisionKind::ChooseOption { def }, options);
                left - u32::try_from(k).unwrap_or(0).min(left)
            };
            left -= n;
            deal.push((*id, n));
        }
        for (id, n) in deal {
            if n > 0 {
                self.deal_damage(target, Target::Object(id), n, false);
            }
        }
    }

    /// Stronghold Gambit: each player chooses a card in their hand, all are
    /// revealed, and each creature card among them with the lowest mana
    /// value among those enters under its owner's control.
    fn hand_gambit(&mut self, _ctx: &EffectCtx) {
        let players = self.in_turn_order();
        let mut chosen: Vec<(PlayerId, ObjId)> = Vec::new();
        for p in players {
            let hand = self.player(p).hand.clone();
            if let Some(id) = self.choose_card_of(p, &hand) {
                chosen.push((p, id));
            }
        }
        for (_, id) in &chosen {
            self.reveal_in_hand(*id);
        }
        chosen.retain(|(_, id)| {
            self.zone_characteristics(*id, &self.objects[*id])
                .is_creature()
        });
        let lowest = chosen
            .iter()
            .map(|(_, id)| self.mana_value(&self.objects[*id]))
            .min();
        chosen.retain(|(_, id)| Some(self.mana_value(&self.objects[*id])) == lowest);
        self.entering.extend(chosen.iter().map(|(_, id)| *id));
        for (p, id) in chosen {
            self.put_onto_battlefield(id, p);
        }
    }

    /// Each player's secretly chosen number, in turn order (CR 101.4a: a
    /// player choosing doesn't learn the others').
    fn secret_numbers(&mut self, ctx: &EffectCtx) -> Vec<(PlayerId, u32)> {
        let highest = self.highest_number();
        let players = self.in_turn_order();
        players
            .into_iter()
            .map(|p| (p, self.number_up_to(ctx, p, highest)))
            .collect()
    }

    /// The highest number offered where any may be chosen: one more than
    /// any player's life total, which tops every number a player can
    /// survive (a player may name more life than they have).
    fn highest_number(&self) -> u32 {
        self.players_in_game()
            .map(|p| u32::try_from(self.player(p).life.max(0)).unwrap_or(0))
            .fold(HIGHEST, |a, l| a.max(l.saturating_add(1)))
    }

    /// Wheel of Misfortune.
    fn numbers_wheel(&mut self, ctx: &EffectCtx) {
        let numbers = self.secret_numbers(ctx);
        let highest = numbers.iter().map(|(_, n)| *n).max().unwrap_or(0);
        let lowest = numbers.iter().map(|(_, n)| *n).min().unwrap_or(0);
        for (p, n) in &numbers {
            if *n == highest {
                self.deal_damage(ctx.source, Target::Player(*p), highest, false);
            }
        }
        let refill: Vec<PlayerId> = numbers
            .iter()
            .filter(|(_, n)| *n != lowest)
            .map(|(p, _)| *p)
            .collect();
        for p in &refill {
            for card in self.player(*p).hand.clone() {
                self.discard_card(*p, card);
            }
        }
        for p in refill {
            self.draw_n(p, 7);
        }
    }

    /// Menacing Ogre: `ctx.did` is whether the controller is one of those
    /// with the highest number.
    fn numbers_ogre(&mut self, ctx: &mut EffectCtx) {
        let numbers = self.secret_numbers(ctx);
        let highest = numbers.iter().map(|(_, n)| *n).max().unwrap_or(0);
        ctx.did = false;
        for (p, n) in numbers {
            if n == highest {
                self.lose_life(p, n);
                ctx.did |= p == ctx.controller;
            }
        }
    }

    /// Pain's Reward: the controller opens with any number, then each
    /// player in turn order may top the high bid until it stands.
    fn bid_life(&mut self, ctx: &EffectCtx) {
        let you = ctx.controller;
        let players: SmallVec<[PlayerId; 4]> = self.players_in_game().collect();
        let highest = self.highest_number();
        let mut high = self.number_up_to(ctx, you, highest);
        let mut bidder = you;
        let mut at = players.iter().position(|p| *p == you).unwrap_or(0);
        let def = self.source_def(ctx);
        loop {
            at = (at + 1) % players.len();
            let p = players[at];
            // The bid stands: every other player has let it.
            if p == bidder {
                break;
            }
            // Not topping it is the first option. A bid past one's life
            // is legal, and none above this changes the outcome.
            let top = highest.max(high.saturating_add(1));
            let mut options = vec![Choice::Decline];
            options.extend((high + 1..=top).map(Choice::X));
            let k = self.choose_mid(p, DecisionKind::ChooseOption { def }, options.clone());
            if let Some(Choice::X(n)) = options.get(k) {
                high = *n;
                bidder = p;
            }
        }
        self.lose_life(bidder, high);
        self.draw_n(bidder, 4);
    }

    /// Selective Obliteration: each player chooses a color, then each
    /// permanent is exiled unless it's colorless or only the color its
    /// controller chose.
    fn color_spared(&mut self, ctx: &EffectCtx) {
        let def = self.source_def(ctx);
        let players = self.in_turn_order();
        let mut spared: SmallVec<[(PlayerId, crate::mana::ColorSet); 4]> = SmallVec::new();
        for p in players {
            if let Chosen::Color(c) = self.choose_kind(p, ChoiceKind::Color { except: None }, def) {
                spared.push((p, crate::mana::ColorSet::of([c])));
            }
        }
        let gone: Vec<ObjId> = self
            .battlefield
            .iter()
            .copied()
            .filter(|id| {
                let owner = self.objects[*id].controller;
                self.characteristics(*id).is_some_and(|c| {
                    !c.colors.is_colorless()
                        && !spared.iter().any(|(p, s)| *p == owner && *s == c.colors)
                })
            })
            .collect();
        // At once, so each sees the others leave (CR 603.10a).
        let together = self.begin_together(gone.len());
        for id in gone {
            self.move_object(id, Zone::Exile, false);
        }
        self.end_together(together);
    }
}
