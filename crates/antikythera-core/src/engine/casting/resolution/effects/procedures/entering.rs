//! Procedures that happen as their source enters (`as this enters:
//! procedure ...`, `Replacement::EnterDoing`): it isn't on the battlefield
//! yet, and neither is what enters with it (CR 614.12).

use crate::card::{AbilityId, CardType, CounterKind, EnterPrice, Keyword, Procedure};
use crate::decision::Choice;
use crate::engine::casting::EffectCtx;
use crate::ids::{ObjId, PlayerId};
use crate::mana::Color;
use crate::state::{Characteristics, Chosen, GameState, ObjKind};

impl GameState {
    /// The procedures of this module. `ctx.did`: whether what a price asks
    /// for was given (`Procedure::instead`).
    pub(super) fn entering_procedure(&mut self, ctx: &mut EffectCtx, what: Procedure) {
        use Procedure as P;
        let me = ctx.controller;
        if let Some(price) = what.instead() {
            ctx.did = self.enter_price(me, ctx.source, price);
            return;
        }
        match what {
            // CR 119.4: no more life than the player has.
            P::PayAnyLife => {
                let most = u32::try_from(self.player(me).life).unwrap_or(0);
                self.pay_life_noted(ctx, most);
            }
            P::PayLifeForWhite => {
                let white = |c: &Characteristics| c.colors.contains(Color::White);
                let opponents: Vec<PlayerId> =
                    self.players_in_game().filter(|p| *p != me).collect();
                let mut n = 0;
                for p in opponents {
                    n += self
                        .permanents_of(p)
                        .filter(|id| {
                            self.objects[*id].kind != ObjKind::Token
                                && !self.entered_together(*id)
                                && self.characteristics(*id).as_ref().is_some_and(white)
                        })
                        .count();
                    n += self
                        .player(p)
                        .graveyard
                        .iter()
                        .filter(|c| white(&self.card_chars(**c)))
                        .count();
                }
                let life = u32::try_from(self.player(me).life).unwrap_or(0);
                self.pay_life_noted(ctx, life.min(u32::try_from(n).unwrap_or(u32::MAX)));
            }
            P::SacrificeForests => {
                let forests = self.lands_to_sacrifice(me, true, Some("Forest"));
                let n = forests.len();
                let gone = self.pick_any(me, forests, n);
                self.sacrifice_all(&gone);
                self.note_number(ctx.source, u32::try_from(gone.len()).unwrap_or(0));
            }
            P::DiscardForKeywords => {
                // The card itself may be entering from the hand.
                let cards: Vec<ObjId> = self
                    .player(me)
                    .hand
                    .iter()
                    .copied()
                    .filter(|c| !self.entering.contains(c) && self.card_chars(*c).is_creature())
                    .collect();
                let n = cards.len();
                let gone = self.pick_any(me, cards, n);
                let seen: Vec<Characteristics> = gone.iter().map(|c| self.card_chars(*c)).collect();
                for c in gone {
                    self.discard_card(me, c);
                }
                for (keyword, kind) in [
                    (Keyword::Flying, CounterKind::Flying),
                    (Keyword::FirstStrike, CounterKind::FirstStrike),
                    (Keyword::DoubleStrike, CounterKind::DoubleStrike),
                    (Keyword::Deathtouch, CounterKind::Deathtouch),
                    (Keyword::Hexproof, CounterKind::Hexproof),
                    (Keyword::Haste, CounterKind::Haste),
                    (Keyword::Indestructible, CounterKind::Indestructible),
                    (Keyword::Lifelink, CounterKind::Lifelink),
                    (Keyword::Menace, CounterKind::Menace),
                    (Keyword::Reach, CounterKind::Reach),
                    (Keyword::Trample, CounterKind::Trample),
                    (Keyword::Vigilance, CounterKind::Vigilance),
                ] {
                    if seen.iter().any(|c| c.has(keyword)) {
                        self.copy_counters.push((ctx.source, kind, 1));
                    }
                }
                // "hexproof from black" and the like are hexproof too (CR
                // 702.11d, 122.1b).
                for kind in CounterKind::HEXPROOF_FROM {
                    let given = self.pool.hexproof_from(kind).map(|a| self.pool.ability(a));
                    let has = |a: &AbilityId| Some(self.pool.ability(*a)) == given;
                    if seen.iter().any(|c| c.abilities.iter().any(has)) {
                        self.copy_counters.push((ctx.source, kind, 1));
                    }
                }
            }
            _ => unreachable!("not one of these: {what:?}"),
        }
    }

    /// `p`'s lands that may be sacrificed as something enters, of the basic
    /// land type `kind` if there is one.
    fn lands_to_sacrifice(&self, p: PlayerId, untapped: bool, kind: Option<&str>) -> Vec<ObjId> {
        // A type no card in the game names, no land has.
        let kind = match kind.map(|k| self.pool.subtype_lookup(k)) {
            Some(None) => return Vec::new(),
            k => k.flatten(),
        };
        self.permanents_of(p)
            .filter(|id| {
                (!untapped || !self.objects[*id].tapped)
                    && !self.entered_together(*id)
                    && self.can_be_sacrificed(*id)
                    && self.characteristics(*id).is_some_and(|c| {
                        c.types.contains(CardType::Land) && kind.is_none_or(|k| c.has_subtype(k))
                    })
            })
            .collect()
    }

    /// Whether `p` gave all of what `card` asks for instead of entering.
    /// An instruction, not a cost: with one untapped land, Lotus Vale takes
    /// it and isn't put onto the battlefield (CR 609.3).
    fn enter_price(&mut self, p: PlayerId, card: ObjId, price: EnterPrice) -> bool {
        match price {
            EnterPrice::Sacrifice { n, untapped, kind } => {
                let mut lands = self.lands_to_sacrifice(p, untapped, kind);
                lands.retain(|id| *id != card);
                let gone = self.pick_exactly(p, lands, n);
                self.sacrifice_all(&gone);
                gone.len() == n
            }
            EnterPrice::DiscardLand => {
                let lands: Vec<ObjId> = self
                    .player(p)
                    .hand
                    .iter()
                    .copied()
                    .filter(|c| {
                        *c != card
                            && !self.entering.contains(c)
                            && self.card_chars(*c).types.contains(CardType::Land)
                    })
                    .collect();
                match self.pick_or_stop(p, &lands, Choice::Decline) {
                    Some(c) => {
                        self.discard_card(p, c);
                        true
                    }
                    None => false,
                }
            }
        }
    }

    /// The controller pays from 0 to `most` life, noted on the source.
    fn pay_life_noted(&mut self, ctx: &EffectCtx, most: u32) {
        let me = ctx.controller;
        // CR 119.8: none but 0 can be paid.
        let most = if self.life_cant_change(me) { 0 } else { most };
        let n = self.pick_number(me, ctx, 0, most);
        self.pay_life(me, i32::try_from(n).unwrap_or(0));
        self.note_number(ctx.source, u32::try_from(n).unwrap_or(0));
    }

    /// `Chosen::NotedLife` on a permanent as it enters.
    fn note_number(&mut self, id: ObjId, n: u32) {
        let noted = Chosen::NotedLife(i16::try_from(n).unwrap_or(i16::MAX).to_le_bytes());
        self.entering_chosen = Some((id, noted));
        if let Some(o) = self.objects.get_mut(id) {
            o.chosen = noted;
        }
        self.cbump();
    }
}
