//! Choices a player makes as an effect resolves (CR 608.2d), and votes.

use crate::card::{AbilityDef, ChoiceKind, ObjFilter, Recipient};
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
            }
            // Its statics read the choice (CR 607.2a).
            self.cbump();
        }
    }
}

/// What only this family calls.
impl GameState {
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
