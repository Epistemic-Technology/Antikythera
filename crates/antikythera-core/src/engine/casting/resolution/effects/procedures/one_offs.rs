//! Procedures that go with the triggers of `card/one_off.rs`, and a few
//! more delayed or created by one ability of one card.

use crate::card::{
    AbilityDef, AbilityId, CounterKind, Effect, Modification, Num, PlayUntil, Procedure, Recipient,
    Subtype,
};
use crate::decision::{Choice, DecisionKind};
use crate::engine::casting::EffectCtx;
use crate::engine::casting::cost_parts::VECNAS;
use crate::ids::{ObjId, PlayerId};
use crate::mana::ManaCost;
use crate::state::{Duration, GameState, ObjKind, Target, Zone};
use smallvec::{SmallVec, smallvec};

/// The token of The Book of Vile Darkness, with the triggered abilities of
/// that card, Eye of Vecna and Hand of Vecna, and with none.
const VECNA_WHOLE: &str = "Vecna, a legendary 8/8 black Zombie God creature with indestructible and all triggered abilities of the exiled cards";
const VECNA_BARE: &str = "Vecna, a legendary 8/8 black Zombie God creature with indestructible";

/// The Equipment of Helm of Kaldra's text.
const KALDRA: [&str; 3] = ["Helm of Kaldra", "Sword of Kaldra", "Shield of Kaldra"];

/// The card names of Garth One-Eye, in its order.
const GARTH: [&str; 6] = [
    "Disenchant",
    "Braingeyser",
    "Terror",
    "Shivan Dragon",
    "Regrowth",
    "Black Lotus",
];

impl GameState {
    /// Garth One-Eye. The names chosen stay with the object, whoever
    /// controls it (its rulings), as a mode chosen once does
    /// (`modes_chosen`).
    #[cold]
    #[inline(never)]
    fn copy_garth_card(&mut self, ctx: &EffectCtx) {
        let p = ctx.controller;
        let Some(ability) = self
            .pool
            .lookup("Garth One-Eye")
            .and_then(|d| self.pool.get(d).ability_ids.iter().next().copied())
        else {
            return;
        };
        let left: Vec<(usize, crate::card::CardRef)> = GARTH
            .iter()
            .enumerate()
            .filter(|(i, _)| {
                !self
                    .modes_chosen
                    .iter()
                    .any(|e| e.0 == ctx.source && e.1 == ability && usize::from(e.2) == *i)
            })
            .filter_map(|(i, n)| Some((i, self.pool.lookup(n)?)))
            .collect();
        let Some(garth) = self
            .pool
            .lookup("Garth One-Eye")
            .filter(|_| !left.is_empty())
        else {
            return;
        };
        let k = self.choose_mid_labeled(
            p,
            DecisionKind::ChooseOption { def: garth },
            left.iter().map(|(i, _)| Choice::Mode(*i)).collect(),
            left.iter().map(|(i, _)| GARTH[*i].to_string()).collect(),
        );
        let Some((i, def)) = left.get(k).copied() else {
            return;
        };
        self.modes_chosen
            .push((ctx.source, ability, u8::try_from(i).unwrap_or(0), false));
        self.cast_created_copy(def, p);
    }

    /// The Book of Vile Darkness. The triggered abilities are part of the
    /// token's copiable values, so one that triggers as it enters does (the
    /// card's rulings): with the three cards exiled the token's definition
    /// has them. Cards that only were copies of those are looked at in exile
    /// (the same rulings), where they have their own triggered abilities:
    /// those the token gets as it is created. A token exiled is no card.
    #[cold]
    #[inline(never)]
    fn create_vecna(&mut self, ctx: &mut EffectCtx) {
        let cards: Vec<ObjId> = self
            .current_object(ctx.source)
            .into_iter()
            .chain(self.exiled_with(ctx.source))
            .filter(|c| self.is_in(*c, Zone::Exile) && self.objects[*c].kind != ObjKind::Token)
            .collect();
        let has = |n: &&str| {
            let def = self.pool.lookup(n);
            cards.iter().any(|c| Some(self.objects[*c].def) == def)
        };
        let whole = has(&"The Book of Vile Darkness") && VECNAS.iter().all(has);
        let Some(token) = self
            .pool
            .lookup(if whole { VECNA_WHOLE } else { VECNA_BARE })
        else {
            return;
        };
        let gains: Vec<AbilityId> = if whole {
            Vec::new()
        } else {
            cards
                .iter()
                .flat_map(|c| {
                    self.card_chars(*c)
                        .abilities
                        .iter()
                        .copied()
                        .collect::<Vec<_>>()
                })
                .filter(|a| matches!(self.pool.ability(*a), AbilityDef::Triggered(_)))
                .collect()
        };
        self.create_token_effect(ctx, token, Num::N(1), Recipient::You, false, None);
        if gains.is_empty() {
            return;
        }
        for t in ctx.created_tokens.clone() {
            if self.is_in(t, Zone::Battlefield) && self.objects[t].def == token {
                let parts = gains.iter().map(|a| Modification::AddAbility(*a)).collect();
                self.effect_on(ctx, t, parts, Duration::Permanent);
            }
        }
    }

    /// The procedures of this module: `it` and `them` are the object and
    /// the player `who` names.
    #[cold]
    #[allow(clippy::too_many_lines)] // one arm per procedure
    pub(super) fn one_off_procedure(
        &mut self,
        ctx: &mut EffectCtx,
        what: Procedure,
        it: Option<ObjId>,
        them: Option<PlayerId>,
    ) {
        use Procedure as P;
        let me = ctx.controller;
        match what {
            P::BoostPerBlackRed => {
                let n = i32::try_from(ctx.trigger_amount).unwrap_or(i32::MAX);
                if let Some(id) = self.source_permanent(ctx) {
                    self.effect_until_end_of_turn(
                        ctx,
                        id,
                        smallvec![Modification::ModifyPt {
                            power: n,
                            toughness: 0,
                        }],
                    );
                }
            }
            P::InvestigateAgain => {
                if let Some(clue) = self.pool.lookup("Clue") {
                    self.create_token_effect(ctx, clue, Num::N(1), Recipient::You, false, None);
                }
            }
            // CR 603.4: those it targets now, or did as it left the stack.
            P::CopyOneTargeted => {
                let Some(spell) = ctx.trigger_obj else { return };
                let cands = self.targeted_others(spell, ctx.source, me);
                if let Some(of) = self.pick_from(me, &cands) {
                    self.token_copies(ctx, of, me, None, false);
                }
            }
            // CR 611.2c: the permanents there now.
            P::OpponentsLoseShields => {
                let theirs: Vec<ObjId> = self
                    .battlefield
                    .iter()
                    .copied()
                    .filter(|c| self.objects[*c].controller != me)
                    .collect();
                for id in theirs {
                    self.effect_until_end_of_turn(ctx, id, smallvec![Modification::RemoveShields]);
                }
            }
            // "half that many": the counters it had as it died (CR 608.2h).
            P::HalfCounteredCopy => {
                let Some(of) = ctx.trigger_obj else { return };
                // The source is the creature as it was on the battlefield.
                let had = self
                    .lki
                    .get(&ctx.source)
                    .map_or(0, |l| l.object.counters(CounterKind::PlusOnePlusOne));
                self.token_counters = Some((CounterKind::PlusOnePlusOne, had / 2));
                self.token_copies(ctx, of, me, None, false);
                self.token_counters = None;
            }
            P::CreateKaldra => {
                let mut gear: Vec<ObjId> = Vec::new();
                for name in KALDRA {
                    let named: Vec<ObjId> = self
                        .permanents_of(me)
                        .filter(|c| {
                            self.name_of_or_lki(*c) == name
                                && self
                                    .characteristics(*c)
                                    .is_some_and(|x| x.has_subtype(Subtype::EQUIPMENT))
                        })
                        .collect();
                    if named.is_empty() {
                        return;
                    }
                    gear.extend(named);
                }
                let Some(token) = self
                    .pool
                    .lookup("Kaldra, a legendary 4/4 colorless Avatar creature")
                else {
                    return;
                };
                self.create_token_effect(ctx, token, Num::N(1), Recipient::You, false, None);
                if let Some(kaldra) = ctx.created {
                    for g in gear {
                        if self.is_in(kaldra, Zone::Battlefield) {
                            self.attach(g, kaldra);
                        }
                    }
                }
            }
            P::CreateVecna => self.create_vecna(ctx),
            P::PlayTheirTop => {
                let Some(q) = them else { return };
                self.cast_bans.push(crate::state::CastBanEffect {
                    player: q,
                    spells: crate::card::ObjFilter::default(),
                    duration: Duration::UntilEndOfTurn,
                    starts: None,
                });
                // The mana is a permission's rider (`permission_rider`).
                self.exile_casts.get_or_insert_with(Box::default).riders = true;
                let tops = &mut self.one_offs.get_or_insert_default().shared_tops;
                if !tops.contains(&(me, q)) {
                    tops.push((me, q));
                }
                self.bump();
            }
            P::CopyNamedCard => self.copy_garth_card(ctx),
            // The copy is created in and cast from the hand (rulings); a
            // card that has left it is copied as it was there.
            P::CopyCastForLess => {
                let Some(card) = ctx.trigger_obj else { return };
                let Some(def) = self
                    .objects
                    .get(card)
                    .or_else(|| self.lki.get(&card).map(|l| &l.object))
                    .map(|o| o.def)
                else {
                    return;
                };
                self.cast_hand_copy_for_less(card, def, me);
            }
            P::DestroyWithoutTasks => {
                if let Some(aura) = it
                    && self
                        .objects
                        .get(aura)
                        .is_some_and(|o| o.counters(CounterKind::Task) == 0)
                {
                    self.destroy(aura);
                }
            }
            P::MultipleChoiceOne if ctx.x == 1 || ctx.x >= 4 => {
                self.apply_effect(
                    ctx,
                    &Effect::Scry {
                        count: Num::N(1),
                        who: Recipient::You,
                    },
                );
                self.draw_n(me, 1);
            }
            P::MultipleChoiceTwo if ctx.x == 2 || ctx.x >= 4 => {
                let def = self.source_def(ctx);
                let players: Vec<PlayerId> = self.in_turn_order();
                let mut options: Vec<Choice> = players
                    .iter()
                    .map(|p| Choice::Target(Target::Player(*p)))
                    .collect();
                options.push(Choice::Done);
                let k = self.choose_mid(me, DecisionKind::ChooseOption { def }, options);
                let Some(p) = players.get(k).copied() else {
                    return;
                };
                let theirs: Vec<ObjId> = self
                    .creatures()
                    .into_iter()
                    .filter(|c| self.objects[*c].controller == p)
                    .collect();
                if let Some(c) = self.pick_from(p, &theirs) {
                    self.move_object(c, Zone::Hand, true);
                }
            }
            P::MultipleChoiceThree if ctx.x == 3 || ctx.x >= 4 => {
                if let Some(t) = self.pool.lookup("4/4 blue and red Elemental creature") {
                    self.create_token_effect(ctx, t, Num::N(1), Recipient::You, false, None);
                }
            }
            // The last line says when the others apply.
            P::MultipleChoiceOne
            | P::MultipleChoiceTwo
            | P::MultipleChoiceThree
            | P::MultipleChoiceAll => {}
            // CR 500.8, 501.1: its steps are untap, upkeep and draw.
            P::BeginningPhase => {
                self.extra_phases.insert(0, crate::turn::Step::Untap);
            }
            // Each card for the player who exiled it: its owner, from the
            // top of their own library.
            P::EachPlaysOwnExiled => {
                for c in self.this_way_moved(|m| m.is(crate::card::ThisWay::Exiled)) {
                    let Some(owner) = self.objects.get(c).map(|o| o.owner) else {
                        continue;
                    };
                    self.let_play_until_end_step_of(ctx, c, owner);
                }
            }
            P::GainsActivatedOfCast => {
                let (Some(spell), Some(id)) = (ctx.trigger_obj, self.source_permanent(ctx)) else {
                    return;
                };
                let Some(def) = self
                    .objects
                    .get(spell)
                    .map(|o| o.card)
                    .or_else(|| self.lki.get(&spell).map(|l| l.object.card))
                else {
                    return;
                };
                let parts: SmallVec<[Modification; 2]> = self
                    .printed(def)
                    .abilities
                    .iter()
                    .copied()
                    .filter(|a| {
                        matches!(
                            self.pool.ability(*a),
                            AbilityDef::Activated(_)
                                | AbilityDef::TapForMana(_)
                                | AbilityDef::SacForMana(_)
                                | AbilityDef::RestrictedMana { .. }
                        )
                    })
                    .map(Modification::AddAbility)
                    .collect();
                if !parts.is_empty() {
                    self.effect_until_end_of_turn(ctx, id, parts);
                }
            }
            P::IsntEquipment => {
                if let Some(id) = self.source_permanent(ctx) {
                    self.effect_on(
                        ctx,
                        id,
                        smallvec![Modification::RemoveSubtype(Subtype::EQUIPMENT)],
                        Duration::Permanent,
                    );
                }
            }
            // What the delayed trigger is about.
            P::ThreeMoreThen => {
                if let Some(t) = ctx
                    .trigger_obj
                    .map(Target::Object)
                    .or(ctx.trigger_player.map(Target::Player))
                {
                    self.deal_damage(ctx.source, t, 3, false);
                }
            }
            // As it was when the cost was paid (CR 602.2b).
            P::TakesUnlessNinja => {
                let (Some(gear), Some(Target::Object(hit))) = (it, ctx.targets.first().copied())
                else {
                    return;
                };
                let ninja = self
                    .this_way
                    .as_ref()
                    .is_some_and(|l| l.unattached_from_ninja);
                let taker = self
                    .objects
                    .get(hit)
                    .map(|o| o.controller)
                    .or_else(|| self.lki.get(&hit).map(|l| l.object.controller));
                if let Some(p) = taker
                    && !ninja
                    && self.is_in(gear, Zone::Battlefield)
                {
                    let theirs = EffectCtx::new(ctx.source, p);
                    self.effect_on(
                        &theirs,
                        gear,
                        smallvec![Modification::Control],
                        Duration::Permanent,
                    );
                    self.control_effects += 1;
                    self.sync_control();
                }
            }
            P::LosesTwoThen => {
                if let Some(p) = them {
                    self.lose_life(p, 2);
                }
            }
            _ => unreachable!("not a procedure of this module"),
        }
    }

    /// `card` may be played by `player` until the next end step of the
    /// ability's controller.
    fn let_play_until_end_step_of(&mut self, ctx: &EffectCtx, card: ObjId, player: PlayerId) {
        self.exile_casts
            .get_or_insert_with(Box::default)
            .playable
            .push(crate::state::PlayableExile {
                one_of: None,
                two: false,
                card,
                player,
                until: PlayUntil::YourNextEndStep,
                cond: None,
                own_ends: crate::state::END_STEP_OF
                    + u8::try_from(ctx.controller.index()).unwrap_or(0),
                cast_only: false,
                free: false,
                source: ctx.source,
                adventure: false,
                faces: crate::state::PlayableExile::FACES_ALL,
                rider: crate::card::CastRider::default(),
            });
    }

    /// The delayed abilities `p` may stop by paying "before that step", as
    /// a special action (Quenchable Fire's and Glass Asp's rulings): what
    /// made each, with the cost.
    pub(crate) fn stoppable_delayed(&self, p: PlayerId) -> Vec<(usize, ObjId, ManaCost)> {
        let mut out = Vec::new();
        for (i, dt) in self.delayed_triggers.iter().enumerate() {
            let AbilityDef::Triggered(t) = self.pool.ability(dt.ability.ability) else {
                continue;
            };
            let Some(cost) = t.effects.iter().find_map(|e| match e {
                Effect::Procedure { what, .. } => what.stopped_by(),
                _ => None,
            }) else {
                continue;
            };
            let payer = dt.ability.trigger_player.or_else(|| {
                let o = dt.ability.trigger_obj?;
                self.objects.get(o).map(|o| o.controller)
            });
            if payer != Some(p) {
                continue;
            }
            // The object the source is now, for its name.
            let mut src = dt.ability.source;
            while !self.objects.contains_key(src) {
                match self.lki.get(&src).and_then(|l| l.moved_to) {
                    Some(next) => src = next,
                    None => break,
                }
            }
            out.push((i, src, ManaCost::parse(cost).unwrap_or_default()));
        }
        out
    }
}
