//! Procedures about the cards exiled with a permanent and copies of them,
//! and those that leave an effect for the rest of the turn (`TurnRare`).

use crate::card::{
    AbilityDef, Affects, CardType, CopyAmong, ExileFace, Num, ObjFilter, PlayerStaticKind,
    Procedure, Recipient, RedirectTo, Replacement, ReplacementAbility, Replaces, Subtype,
};
use crate::decision::{Choice, DecisionKind};
use crate::engine::casting::EffectCtx;
use crate::ids::{ObjId, PlayerId};
use crate::state::{Duration, GameState, ObjKind, ReplacementEffect, Target, Zone};

impl GameState {
    /// The procedures of this module: `it` is the object `who` names.
    #[cold]
    #[allow(clippy::too_many_lines)] // one arm for each procedure
    pub(super) fn linked_procedure(
        &mut self,
        ctx: &mut EffectCtx,
        what: Procedure,
        it: Option<ObjId>,
    ) {
        use Procedure as P;
        let me = ctx.controller;
        match what {
            P::AttachItToToken => self.may_attach_to_token(ctx),
            P::CountersPerExiledCreature => {
                let n = self
                    // It has just become a copy.
                    .exiled_with_or_before(ctx.source, None)
                    .into_iter()
                    .filter(|c| self.card_chars(*c).is_creature())
                    .count();
                self.add_counters(
                    ctx.source,
                    crate::card::CounterKind::PlusOnePlusOne,
                    u32::try_from(n).unwrap_or(u32::MAX),
                );
            }
            // One it could enchant, its controller's choice; with none it
            // is attached to nothing and goes (CR 704.5m).
            P::AttachToAPlayer => {
                if self.is_in(ctx.source, Zone::Battlefield)
                    && let Ok(host) = self.aura_host_for(ctx.source, me)
                {
                    self.enchant_as_entered(ctx.source, host);
                }
            }
            // Only a rider on mana, which `fire_mana_riders` applies.
            P::SpellGainsRiot => {}
            // An Equipment that can't be attached to the token enters all
            // the same (Ratonhnhaké꞉ton's ruling); `attach` judges that.
            P::ReturnOntoToken => {
                let Some(card) = it.filter(|c| self.is_in(*c, Zone::Graveyard)) else {
                    return;
                };
                let token = ctx.created;
                let new = self.put_onto_battlefield(card, me);
                if let Some(token) = token
                    && self.is_in(new, Zone::Battlefield)
                    && self.is_in(token, Zone::Battlefield)
                {
                    self.attach(new, token);
                }
            }
            P::ChosenTakesDamage => self.redirect_to_chosen(ctx),
            P::AdaptsAnew => {
                if let Some(id) = it {
                    self.rare.get_or_insert_default().readapts.push(id);
                }
            }
            P::StormCopies => {
                let Some(spell) = ctx.trigger_obj else { return };
                if self.is_in(spell, Zone::Stack) {
                    self.exile_with_this(ctx.source, spell);
                }
                let p = ctx.trigger_player.unwrap_or(me);
                self.copy_all_exiled(ctx, p);
            }
            P::CopyAllExiled => self.copy_all_exiled(ctx, me),
            // "If the imprinted card leaves the exile zone ..., no copy will
            // be made."; "If there's only one imprinted sorcery card,
            // nothing happens." (Spellweaver Helix's rulings).
            P::CopyTheOther => {
                let named = ctx
                    .trigger_obj
                    .and_then(|s| self.exiled_namesake(ctx.source, s));
                let other = self.exiled_with(ctx.source).find(|c| Some(*c) != named);
                if let (Some(_), Some(card)) = (named, other) {
                    self.offer_copies(ctx, &[card], me, 0);
                }
            }
            P::CopyCastForOne => {
                let exiled = self.this_way_moved(|m| m.is(crate::card::ThisWay::Exiled));
                self.offer_copies(ctx, &exiled, me, 1);
            }
            P::DoubleAndCopyAttached => self.double_and_copy_attached(ctx),
            // CR 614.6: exiled from the library, never drawn.
            P::ExileTheDraw => {
                let Some(p) = ctx.trigger_player else { return };
                if let Some(top) = self.library_top_below_entering(p) {
                    let card = self.exile_with_this(ctx.source, top);
                    self.exiled_by.push((card, p));
                }
            }
            P::ExileOpponentsTop => {
                let Some(p) = ctx.trigger_player else { return };
                let others: Vec<PlayerId> = self
                    .in_turn_order()
                    .into_iter()
                    .filter(|o| *o != p)
                    .collect();
                let at = if others.len() > 1 {
                    let options = others
                        .iter()
                        .map(|o| Choice::Target(Target::Player(*o)))
                        .collect();
                    let def = self.source_def(ctx);
                    self.choose_mid(p, DecisionKind::ChooseOption { def }, options)
                } else {
                    0
                };
                if let Some(o) = others.get(at)
                    && let Some(top) = self.library_top_below_entering(*o)
                {
                    let card = self.exile_with_this(ctx.source, top);
                    self.turn_face_down_in_exile(card, ExileFace::Look, p);
                    self.exiled_by.push((card, p));
                }
            }
            P::NextSpellReturns => self.rare.get_or_insert_default().next_returns.push(me),
            P::TakeTheirTokens => self.rare.get_or_insert_default().token_takers.push(me),
            P::LearnReturn => self.learn_return(ctx),
            _ => unreachable!("not a procedure of this module"),
        }
    }

    /// "Choose a creature you control. Until your next turn, all damage that
    /// would be dealt to creatures you control is dealt to that creature
    /// instead." (Ascent of the Worthy; CR 614.9): whatever creatures its
    /// controller has as the damage would be dealt. The chosen one takes it
    /// under any player's control, while it is on the battlefield.
    fn redirect_to_chosen(&mut self, ctx: &EffectCtx) {
        let me = ctx.controller;
        let mine: Vec<ObjId> = self.creatures_of(me).collect();
        let Some(chosen) = self.pick_one(me, &mine, false, |_| true) else {
            return;
        };
        let timestamp = self.tick();
        let def = self.source_def(ctx);
        self.replacements.push(ReplacementEffect {
            next_batch: false,
            used_in: None,
            source: Some(ctx.source),
            def,
            controller: me,
            timestamp,
            duration: Duration::UntilYourNextTurn(me),
            ability: ReplacementAbility {
                replaces: Replaces::Damage {
                    from: None,
                    to: Affects::Objects(ObjFilter {
                        types: crate::card::TypeSet::of([CardType::Creature]),
                        controlled_by: Some(me),
                        ..ObjFilter::default()
                    }),
                    combat: None,
                },
                replacement: Replacement::Redirect {
                    to: RedirectTo::ChosenCreatureOrPlaneswalker,
                    next: None,
                },
                then: Vec::new(),
                condition: None,
                joined: false,
                may: false,
            },
            target: None,
            remaining: 0,
            chosen: None,
            redirect: Some(Target::Object(chosen)),
            then_targets: Vec::new(),
        });
        self.bump();
    }

    /// Ajani's Chosen: both must still be on the battlefield, and the Aura
    /// able to enchant the token (its rulings).
    fn may_attach_to_token(&mut self, ctx: &EffectCtx) {
        let (Some(aura), Some(token)) = (ctx.trigger_obj, ctx.created) else {
            return;
        };
        if !self.is_in(aura, Zone::Battlefield)
            || !self.is_in(token, Zone::Battlefield)
            || !self
                .characteristics(aura)
                .is_some_and(|c| c.has_subtype(Subtype::AURA))
            || !self.could_attach(aura, token)
        {
            return;
        }
        let def = self.source_def(ctx);
        let yes = self.choose_mid(
            ctx.controller,
            DecisionKind::YouMay { def },
            vec![Choice::Accept, Choice::Decline],
        ) == 0;
        if yes {
            self.attach(aura, token);
        }
    }

    /// `p` copies each instant or sorcery card exiled with the source, and
    /// may cast any of the copies free.
    fn copy_all_exiled(&mut self, ctx: &mut EffectCtx, p: PlayerId) {
        let cards: Vec<ObjId> = self
            .exiled_with(ctx.source)
            .filter(|c| {
                let t = self.pool.get(self.objects[*c].def).types;
                t.contains(CardType::Instant) || t.contains(CardType::Sorcery)
            })
            .collect();
        self.offer_copies(ctx, &cards, p, 0);
    }

    /// A copy of each of `cards` is made, and `p` may cast it for `more`
    /// generic mana rather than its mana cost (CR 707.12).
    fn offer_copies(&mut self, ctx: &mut EffectCtx, cards: &[ObjId], p: PlayerId, more: u8) {
        let cards: Vec<Target> = cards.iter().map(|c| Target::Object(*c)).collect();
        let you = std::mem::replace(&mut ctx.controller, p);
        self.cast_copies_of(
            ctx,
            &cards,
            Recipient::CreatedObject,
            (true, more),
            CopyAmong::Each,
            Num::N(1),
        );
        ctx.controller = you;
    }

    /// Arna Kennerüd, Skycaptain. What is attached is found once the
    /// counters are doubled.
    fn double_and_copy_attached(&mut self, ctx: &mut EffectCtx) {
        let Some(host) = ctx
            .trigger_obj
            .filter(|c| self.is_in(*c, Zone::Battlefield))
        else {
            return;
        };
        let counters: Vec<_> = self.objects[host].counters.iter().copied().collect();
        for (kind, n) in counters {
            if n > 0 {
                self.add_counters(host, kind, n);
            }
        }
        let attached: Vec<ObjId> = self
            .battlefield
            .iter()
            .copied()
            .filter(|a| {
                let o = &self.objects[*a];
                o.attached_to == Some(host) && o.kind != ObjKind::Token
            })
            .collect();
        for a in attached {
            // An Aura that can't enchant it isn't created (the ruling); an
            // Equipment enters, attached if it can be.
            self.rare.get_or_insert_default().token_host = Some(host);
            let before = ctx.created_tokens.len();
            self.token_copies(ctx, a, ctx.controller, None, false);
            if let Some(r) = self.rare.as_mut() {
                r.token_host = None;
            }
            for t in ctx.created_tokens[before..].iter().copied() {
                if self.is_in(t, Zone::Battlefield)
                    && self.objects[t].attached_to != Some(host)
                    && self.could_attach(t, host)
                {
                    self.attach(t, host);
                }
            }
        }
    }

    /// "As long as this card is in your graveyard, if you would learn, you
    /// may instead return this card to the battlefield." (Retriever
    /// Phoenix): whether one was returned, for the `Otherwise` after.
    fn learn_return(&mut self, ctx: &mut EffectCtx) {
        ctx.did = false;
        let me = ctx.controller;
        let cards: Vec<ObjId> = self
            .player(me)
            .graveyard
            .iter()
            .copied()
            .filter(|c| {
                self.pool
                    .get(self.objects[*c].def)
                    .abilities
                    .iter()
                    .any(|a| {
                        matches!(a, AbilityDef::PlayerStatic { kind, .. }
                        if *kind == PlayerStaticKind::LearnReturns)
                    })
            })
            .collect();
        for card in cards {
            let def = self.objects[card].def;
            let yes = self.choose_mid(
                me,
                DecisionKind::YouMay { def },
                vec![Choice::Accept, Choice::Decline],
            ) == 0;
            if yes {
                self.put_onto_battlefield(card, me);
                ctx.did = true;
                return;
            }
        }
    }
}

impl GameState {
    /// Who creates tokens `p` would create: "Each token that would be
    /// created under an opponent's control this turn is created under your
    /// control instead." (Crafty Cutpurse). Each such effect applies once,
    /// chosen by whoever would create them then, and before the other
    /// token replacements (its rulings; CR 616.1).
    pub(in crate::engine) fn token_taker(&mut self, p: PlayerId) -> PlayerId {
        let Some(r) = self.rare.as_ref().filter(|r| !r.token_takers.is_empty()) else {
            return p;
        };
        let mut left = r.token_takers.clone();
        let mut now = p;
        loop {
            let mut takers: Vec<PlayerId> = left.iter().copied().filter(|t| *t != now).collect();
            takers.sort_by_key(|t| t.index());
            takers.dedup();
            let next = match takers.len() {
                0 => return now,
                1 => takers[0],
                _ => {
                    let options = takers
                        .iter()
                        .map(|t| Choice::Target(Target::Player(*t)))
                        .collect();
                    takers[self.choose_mid(now, DecisionKind::ChooseCard, options)]
                }
            };
            if let Some(i) = left.iter().position(|t| *t == next) {
                left.remove(i);
            }
            now = next;
        }
    }

    /// The spell `caster` just cast is the next instant or sorcery spell
    /// they cast from their hand this turn, if it is one (Soulfire Grand
    /// Master): it uses up every such effect of theirs.
    #[cold]
    pub(in crate::engine) fn note_returning(&mut self, caster: PlayerId, spell: ObjId) {
        let o = &self.objects[spell];
        let types = self.pool.get(o.def).types;
        // "from your hand": not from an opponent's (Sen Triplets).
        let from_hand = o.cast.cast_from() == Some(Zone::Hand) && o.owner == caster;
        if !from_hand
            || o.cast.copy()
            || !(types.contains(CardType::Instant) || types.contains(CardType::Sorcery))
        {
            return;
        }
        if let Some(r) = self.rare.as_mut()
            && r.next_returns.contains(&caster)
        {
            r.next_returns.retain(|p| *p != caster);
            r.returning.push(spell);
        }
    }
}
