//! Choices a player makes as an effect resolves (CR 608.2d), and votes.

use crate::card::{
    AbilityDef, ChoiceKind, ObjFilter, PickCards, PickFrom, PickTo, Recipient, ThisWay,
};
use crate::decision::{Choice, DecisionKind};
use crate::engine::casting::EffectCtx;
use crate::ids::{ObjId, PlayerId};
use crate::state::{Chosen, GameState, Target, Zone};
use smallvec::SmallVec;

impl GameState {
    /// `Effect::PlayerChooses`.
    pub(in crate::engine::casting) fn player_chooses_effect(
        &mut self,
        ctx: &mut EffectCtx,
        who: Recipient,
        filter: &ObjFilter,
    ) {
        let mut chosen = Vec::new();
        let mut unchosen = Vec::new();
        for t in self.recipients(ctx, who) {
            let Target::Player(p) = t else {
                continue;
            };
            let cands: Vec<ObjId> = self
                .permanents_of(p)
                .filter(|id| {
                    self.characteristics(*id)
                        .is_some_and(|c| filter.matches(*id, p, &c, Some(ctx.source), Some(p)))
                        && self.status_ok(filter, *id)
                })
                .collect();
            if cands.is_empty() {
                ctx.created = None;
                ctx.did = false;
                continue;
            }
            let options: Vec<Choice> = cands.iter().map(|id| Choice::Sacrifice(*id)).collect();
            let k = self.choose_mid(p, DecisionKind::ChooseCard, options.clone());
            if let Choice::Sacrifice(id) = options[k] {
                ctx.created = Some(id);
                chosen.push((p, id));
                unchosen.extend(cands.into_iter().filter(|c| *c != id));
            }
        }
        // "Destroy the rest." (Divine Reckoning); "You gain control
        // of those creatures." (Riches).
        if let Some(log) = self.this_way.as_mut() {
            log.group = chosen.iter().map(|(_, id)| *id).collect();
            log.chosen = chosen;
            log.unchosen = unchosen;
        }
    }

    /// `Effect::PickCards`.
    pub(in crate::engine::casting) fn pick_cards_effect(
        &mut self,
        ctx: &mut EffectCtx,
        pick: &PickCards,
    ) {
        let you = ctx.controller;
        let chooser = match pick.who {
            None => Some(self.opponent(you)),
            Some(r) => self.recipients(ctx, r).into_iter().find_map(|t| match t {
                Target::Player(p) => Some(p),
                Target::Object(_) => None,
            }),
        };
        ctx.created = None;
        let mut chosen: Vec<(PlayerId, ObjId)> = Vec::new();
        let mut unchosen: Vec<ObjId> = Vec::new();
        // Each group is chosen from by itself.
        let groups: SmallVec<[Vec<ObjId>; 2]> = match pick.from {
            PickFrom::YourGraveyard => smallvec::smallvec![self.player(you).graveyard.clone()],
            PickFrom::TheirGraveyard => chooser
                .map(|p| self.player(p).graveyard.clone())
                .into_iter()
                .collect(),
            PickFrom::EachGraveyard => self
                .players_in_game()
                .map(|p| self.player(p).graveyard.clone())
                .collect(),
            PickFrom::YourHand => smallvec::smallvec![self.player(you).hand.clone()],
            PickFrom::Exiled => {
                smallvec::smallvec![self.this_way.as_ref().map_or_else(Vec::new, |log| {
                    log.moved
                        .iter()
                        .filter(|m| m.is(ThisWay::Exiled))
                        .map(|m| m.new)
                        .filter(|id| self.objects.get(*id).is_some_and(|o| o.zone == Zone::Exile))
                        .collect()
                })]
            }
            PickFrom::Revealed => smallvec::smallvec![
                ctx.revealed
                    .iter()
                    .copied()
                    .filter(|id| self
                        .objects
                        .get(*id)
                        .is_some_and(|o| o.zone == Zone::Library))
                    .collect()
            ],
            // CR 608.2b: an illegal target isn't affected, so isn't one of
            // "them".
            PickFrom::Targets => smallvec::smallvec![
                ctx.targets
                    .iter()
                    .zip(&ctx.legal)
                    .filter(|(_, legal)| **legal)
                    .filter_map(|(t, _)| match t {
                        Target::Object(id) => Some(*id),
                        Target::Player(_) => None,
                    })
                    .collect()
            ],
        };
        for mut pool in groups {
            for _ in 0..pick.count {
                let Some(p) = chooser else {
                    break;
                };
                let mut options: Vec<Choice> = pool
                    .iter()
                    .copied()
                    .filter(|id| {
                        let o = &self.objects[*id];
                        let c = self.zone_characteristics(*id, o);
                        pick.filter
                            .matches(*id, o.owner, &c, Some(ctx.source), Some(p))
                            && self.status_ok(&pick.filter, *id)
                    })
                    .map(|id| Choice::Discard {
                        card: id,
                        def: self.objects[id].def,
                    })
                    .collect();
                if options.is_empty() {
                    break;
                }
                if pick.up_to {
                    options.push(Choice::Done);
                }
                let k = self.choose_mid(p, DecisionKind::ChooseCard, options.clone());
                let Some(Choice::Discard { card, .. }) = options.get(k).cloned() else {
                    break;
                };
                chosen.push((p, card));
                pool.retain(|id| *id != card);
            }
            unchosen.extend(pool);
        }
        ctx.created = chosen.last().map(|(_, id)| *id);
        ctx.did = !chosen.is_empty();
        if let Some(log) = self.this_way.as_mut() {
            log.group = chosen.iter().map(|(_, id)| *id).collect();
            log.chosen = chosen;
            log.unchosen = unchosen;
        }
    }

    /// `Effect::MovePicked`.
    pub(in crate::engine::casting) fn move_picked_effect(
        &mut self,
        ctx: &mut EffectCtx,
        others: bool,
        to: PickTo,
    ) {
        let you = ctx.controller;
        let cards: Vec<(PlayerId, ObjId)> = self.this_way.as_ref().map_or_else(Vec::new, |log| {
            if others {
                log.unchosen.iter().map(|id| (you, *id)).collect()
            } else {
                log.chosen.clone()
            }
        });
        ctx.created = None;
        let mut moved: Vec<ObjId> = Vec::new();
        let mut shuffled: SmallVec<[PlayerId; 2]> = SmallVec::new();
        if matches!(to, PickTo::Battlefield { .. } | PickTo::BattlefieldChooser) {
            self.entering.extend(cards.iter().map(|(_, id)| *id));
        }
        for (chooser, id) in cards {
            // A card another effect of the resolution moved is a new
            // object (CR 400.7).
            let Some(o) = self.objects.get(id) else {
                continue;
            };
            let (owner, seen) = (o.owner, o.revealed == u8::MAX || o.zone == Zone::Graveyard);
            let new = match to {
                PickTo::Hand => {
                    let new = self.move_object(id, Zone::Hand, false);
                    // Every player saw which card it is.
                    if seen {
                        self.keep_known(new);
                    }
                    new
                }
                PickTo::Graveyard => self.move_object(id, Zone::Graveyard, false),
                PickTo::Exile => self.move_object(id, Zone::Exile, false),
                PickTo::Library => {
                    if !shuffled.contains(&owner) {
                        shuffled.push(owner);
                    }
                    self.move_object(id, Zone::Library, false)
                }
                PickTo::Discard => {
                    self.discard_card(owner, id);
                    continue;
                }
                PickTo::Battlefield { counters: 0 } => self.put_onto_battlefield(id, you),
                PickTo::Battlefield { counters } => {
                    let enter = crate::engine::replace::Enter {
                        counters: Some((
                            crate::card::CounterKind::PlusOnePlusOne,
                            u32::from(counters),
                        )),
                        ..Default::default()
                    };
                    self.put_onto_battlefield_with(id, you, enter)
                }
                PickTo::BattlefieldChooser => self.put_onto_battlefield(id, chooser),
            };
            moved.push(new);
        }
        for p in shuffled {
            self.shuffle_library(p);
        }
        ctx.created = moved.last().copied();
        if let Some(log) = self.this_way.as_mut() {
            log.group = moved;
        }
    }

    /// `Effect::Vote`.
    pub(in crate::engine::casting) fn vote_effect(
        &mut self,
        ctx: &mut EffectCtx,
        options: u8,
        words: &[String],
    ) {
        let def = self.resolving_def(ctx);
        let choices: Vec<Choice> = (0..usize::from(options)).map(Choice::Mode).collect();
        let labels: Vec<String> = words.iter().map(|w| format!("vote for {w}")).collect();
        let tally = self.vote(ctx, DecisionKind::ChooseOption { def }, &choices, &labels);
        let get = |i: usize| u8::try_from(tally.get(i).copied().unwrap_or(0)).unwrap_or(u8::MAX);
        ctx.chosen = Chosen::Votes([get(0), get(1)]);
    }

    /// `Effect::VoteReturn`.
    pub(in crate::engine::casting) fn vote_return_effect(
        &mut self,
        ctx: &mut EffectCtx,
        filter: &ObjFilter,
    ) {
        let you = ctx.controller;
        let cards: Vec<ObjId> = self
            .player(you)
            .graveyard
            .iter()
            .copied()
            .filter(|id| {
                let o = &self.objects[*id];
                let c = self.zone_characteristics(*id, o);
                filter.matches(*id, o.owner, &c, Some(ctx.source), Some(you))
                    && self.status_ok(filter, *id)
            })
            .collect();
        if cards.is_empty() {
            return;
        }
        let choices: Vec<Choice> = cards
            .iter()
            .map(|id| Choice::Discard {
                card: *id,
                def: self.objects[*id].def,
            })
            .collect();
        let tally = self.vote(ctx, DecisionKind::ChooseCard, &choices, &[]);
        let most = tally.iter().copied().max().unwrap_or(0);
        if most == 0 {
            return;
        }
        for (id, n) in cards.into_iter().zip(tally) {
            if n == most {
                ctx.created = Some(self.move_object(id, Zone::Hand, false));
            }
        }
    }

    /// `Effect::ChooseBy`.
    pub(in crate::engine::casting) fn choose_by_effect(
        &mut self,
        ctx: &mut EffectCtx,
        who: Recipient,
        kind: ChoiceKind,
    ) {
        // "Target player chooses a card name" (CR 608.2d): that player
        // makes the choice; none if they're no longer a legal target.
        let def = self.source_def(ctx);
        let chooser = self.recipients(ctx, who).into_iter().find_map(|t| match t {
            Target::Player(p) => Some(p),
            Target::Object(_) => None,
        });
        if let Some(p) = chooser {
            ctx.chosen = self.choose_kind(p, kind, def);
        }
    }

    /// `Effect::ChooseKept`.
    pub(in crate::engine::casting) fn choose_kept_effect(
        &mut self,
        ctx: &mut EffectCtx,
        kind: ChoiceKind,
    ) {
        let def = self.source_def(ctx);
        ctx.chosen = self.choose_kind(ctx.controller, kind, def);
        let secret = self.pool.get(def).secret_choice;
        if let Some(o) = self.objects.get_mut(ctx.source)
            && o.zone == Zone::Battlefield
        {
            o.chosen = ctx.chosen;
            // "Then secretly choose ...": hidden from the other
            // players.
            if secret {
                o.marks |= crate::state::OBJ_SECRET_CHOICE;
                let objects = &self.objects;
                self.secret_choosers
                    .retain(|(id, _)| *id != ctx.source && objects.contains_key(*id));
                self.secret_choosers.push((ctx.source, ctx.controller));
            }
            // Its statics read the choice (CR 607.2a).
            self.cbump();
        }
    }
}

/// What only this family calls.
impl GameState {
    /// A card every player has seen, now in a hand: they still know it.
    pub(in crate::engine::casting) fn keep_known(&mut self, id: ObjId) {
        if let Some(o) = self.objects.get_mut(id)
            && o.zone == Zone::Hand
        {
            o.revealed = u8::MAX;
        }
    }

    /// A vote (CR 701.38a): starting with the controller and in turn
    /// order, each player votes for one of `choices`, with the extra votes
    /// their permanents give them at the same time (CR 701.38d). Returns
    /// the votes for each choice.
    fn vote(
        &mut self,
        ctx: &EffectCtx,
        kind: DecisionKind,
        choices: &[Choice],
        labels: &[String],
    ) -> Vec<u32> {
        let mut tally = vec![0u32; choices.len()];
        let players: SmallVec<[PlayerId; 4]> = self.players_in_game().collect();
        let start = players
            .iter()
            .position(|p| *p == ctx.controller)
            .unwrap_or(0);
        for k in 0..players.len() {
            let p = players[(start + k) % players.len()];
            let (extra, optional) = self.extra_votes(p);
            for _ in 0..=extra {
                let i = self.choose_mid_labeled(p, kind, choices.to_vec(), labels.to_vec());
                tally[i] += 1;
            }
            // "you may vote an additional time": or not.
            for _ in 0..optional {
                let mut options = choices.to_vec();
                options.push(Choice::Decline);
                let i = self.choose_mid_labeled(p, kind, options, labels.to_vec());
                if let Some(n) = tally.get_mut(i) {
                    *n += 1;
                }
            }
        }
        tally
    }

    /// The additional votes `p`'s permanents give them (CR 701.38d): those
    /// they get, and those they may cast.
    fn extra_votes(&self, p: PlayerId) -> (u32, u32) {
        let (mut get, mut may) = (0, 0);
        for id in self.permanents_of(p) {
            let Some(c) = self.characteristics(id) else {
                continue;
            };
            for a in &c.abilities {
                if let AbilityDef::ExtraVote { optional } = self.pool.ability(*a) {
                    if *optional {
                        may += 1;
                    } else {
                        get += 1;
                    }
                }
            }
        }
        (get, may)
    }
}
