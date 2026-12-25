//! The answers to the questions of `card/seats.rs`: who attacked whom, how
//! many opponents, and commanders, of which there are none (CR 903.3).

use smallvec::SmallVec;

use crate::card::{SeatCond, SeatCount, SeatTrigger, TurnEvent};
use crate::ids::{ObjId, PlayerId};
use crate::state::{GameState, Target};

/// How many different players.
fn distinct(players: impl Iterator<Item = PlayerId>) -> usize {
    let mut seen: SmallVec<[PlayerId; 4]> = SmallVec::new();
    for p in players {
        if !seen.contains(&p) {
            seen.push(p);
        }
    }
    seen.len()
}

impl GameState {
    fn opponents_in_game(&self, you: PlayerId) -> impl Iterator<Item = PlayerId> + '_ {
        self.players_in_game().filter(move |p| *p != you)
    }

    /// The players `you` attacked, from a declaration on: a planeswalker or
    /// battle attacked is not its controller attacked (CR 508.1b), and only
    /// the active player declares attackers (CR 508.1).
    fn attacked_players(&self, you: PlayerId, from: usize) -> usize {
        if self.active_player != you {
            return 0;
        }
        let since = self.player_attackers_this_turn.get(from..);
        distinct(since.unwrap_or_default().iter().map(|(_, p)| *p))
    }

    pub fn seat_count(&self, c: SeatCount, you: PlayerId) -> usize {
        match c {
            SeatCount::AttackedThisTurn | SeatCount::Attacked => self.attacked_players(you, 0),
            SeatCount::AttackedThisCombat => {
                if self.combat.is_none() {
                    return 0;
                }
                self.attacked_players(you, self.combat_attacks_from)
            }
            SeatCount::BeingAttacked => self.combat.as_ref().map_or(0, |c| {
                distinct(c.attackers.iter().filter_map(|a| match a.attacking {
                    Target::Player(p) => Some(p),
                    Target::Object(_) => None,
                }))
            }),
            SeatCount::MoreCreatures => {
                let mine = self.creatures_of(you).count();
                self.opponents_in_game(you)
                    .filter(|p| self.creatures_of(*p).count() > mine)
                    .count()
            }
            SeatCount::HandFour => self
                .opponents_in_game(you)
                .filter(|p| self.player(*p).hand.len() >= 4)
                .count(),
            SeatCount::OpponentsSpells => self
                .opponents_in_game(you)
                .map(|p| self.tallied(TurnEvent::Cast, p) as usize)
                .sum(),
            SeatCount::CommanderCasts
            | SeatCount::ACommanderCasts
            | SeatCount::CommanderManaValue
            | SeatCount::CommandersManaValue => 0,
        }
    }

    /// `attacker`: the creature whose attack triggered the ability, for the
    /// questions about "that player", the one it was declared to attack.
    pub fn seat_cond(
        &self,
        c: SeatCond,
        you: PlayerId,
        source: ObjId,
        attacker: Option<ObjId>,
    ) -> bool {
        let that = || {
            let id = attacker?;
            self.player_attackers_this_turn
                .iter()
                .rev()
                .find(|(a, _)| *a == id)
                .map(|(_, p)| *p)
        };
        match c {
            SeatCond::TwoOpponents => self.opponents_in_game(you).count() >= 2,
            SeatCond::AttackingTwo => {
                self.active_player == you && self.seat_count(SeatCount::BeingAttacked, you) >= 2
            }
            SeatCond::YourCommander => false,
            // CR 302.6: under its controller's control since their turn
            // began.
            SeatCond::IdleHere => {
                self.objects
                    .get(source)
                    .is_some_and(|o| o.controlled_since_turn_start)
                    && !self.attackers_this_turn.contains(&source)
            }
            SeatCond::NoneRicher => that().is_some_and(|d| {
                let life = self.player(d).life;
                self.opponents_in_game(you)
                    .all(|p| self.player(p).life <= life)
            }),
            SeatCond::NoOtherAttackers => that().is_some_and(|d| {
                self.combat.as_ref().is_none_or(|c| {
                    c.attackers
                        .iter()
                        .all(|a| Some(a.id) == attacker || a.attacking != Target::Player(d))
                })
            }),
        }
    }

    /// Whether `attacker` attacking `target` is where the event of a
    /// `source` controlled by `you` triggers (CR 508.1m: the attack events
    /// follow the whole declaration, so the first attacker that counts
    /// stands for it), and "that player" for the ability.
    pub(super) fn seat_trigger(
        &self,
        t: SeatTrigger,
        source: ObjId,
        you: PlayerId,
        attacker: ObjId,
        target: Target,
    ) -> Option<PlayerId> {
        use SeatTrigger as T;
        let by = self.objects.get(attacker)?.controller;
        let attackers = &self.combat.as_ref()?.attackers;
        // The first attacker at a target `counts` holds for.
        let first = |counts: &dyn Fn(Target) -> bool| {
            attackers
                .iter()
                .find(|a| counts(a.attacking))
                .is_some_and(|a| a.id == attacker)
        };
        let at = |p: PlayerId| first(&|q| q == Target::Player(p));
        let any_attacked = |f: &dyn Fn(PlayerId) -> bool| {
            attackers
                .iter()
                .any(|a| matches!(a.attacking, Target::Player(p) if f(p)))
        };
        let player = match target {
            Target::Player(p) => Some(p),
            Target::Object(_) => None,
        };
        match t {
            T::YouAttackPlayer => player.filter(|p| by == you && at(*p)),
            T::YouAttackEnchanted => player
                .filter(|p| by == you && self.attached_player_of(source) == Some(*p) && at(*p)),
            // With two players, whoever attacks you is an opponent.
            T::AttacksYou | T::OpponentAttacksYou => (by != you && at(you)).then_some(by),
            T::OpponentAttacksYouOrWalkers => {
                let yours = |q: Target| match q {
                    Target::Player(p) => p == you,
                    Target::Object(pw) => {
                        self.objects.get(pw).is_some_and(|o| o.controller == you)
                            && self
                                .characteristics(pw)
                                .is_some_and(|c| c.is_planeswalker())
                    }
                };
                (by != you && first(&yours)).then_some(by)
            }
            T::AttacksEnchanted => {
                let p = self.attached_player_of(source)?;
                at(p).then_some(by)
            }
            T::EnchantedAttacked => {
                let p = self.attached_player_of(source)?;
                at(p).then_some(p)
            }
            T::AttacksYourOpponent => player.filter(|p| *p != you && at(*p)),
            T::AttacksNotYou => (first(&|_| true) && !any_attacked(&|p| p == you)).then_some(by),
            T::AttacksPoisoned => {
                (first(&|_| true) && any_attacked(&|p| self.player(p).poison > 0)).then_some(by)
            }
            T::AttacksYouNotAnother => (by != you
                && at(you)
                && self
                    .opponents_in_game(by)
                    .any(|p| p != you && !any_attacked(&|q| q == p)))
            .then_some(by),
            T::WithCommander => None,
        }
    }
}
