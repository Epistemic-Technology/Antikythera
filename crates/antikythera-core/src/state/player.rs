//! Player state: a player's life, zones, mana pool and counters
//! (`PlayerState`), and why a player lost (`LossReason`). `state`
//! re-exports everything here.

use serde::{Deserialize, Serialize};

use super::Zone;
use crate::ids::ObjId;
use crate::mana::ManaPool;

/// Which creatures don't untap during a player's next untap step, each
/// more than the one before.
#[derive(Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Debug, Default)]
pub enum HeldCreatures {
    #[default]
    None,
    /// "Creatures target player controls don't untap during that player's
    /// next untap step." (Misstep).
    Own,
    /// "Creatures don't untap during target player's next untap step."
    /// (Blinding Beam): whoever controls them.
    All,
}

/// A step or phase an effect skips (`StepSkip`).
#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug)]
pub enum SkipPart {
    Draw,
    Main,
    Combat,
}

impl SkipPart {
    /// The step or phase that begins with `step`.
    #[must_use]
    pub fn begun_by(step: crate::turn::Step) -> Option<Self> {
        use crate::turn::Step;
        match step {
            Step::Draw => Some(Self::Draw),
            Step::PrecombatMain | Step::PostcombatMain => Some(Self::Main),
            Step::BeginningOfCombat => Some(Self::Combat),
            _ => None,
        }
    }
}

/// Which of them it skips (`StepSkip`).
#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug)]
pub enum SkipSpan {
    /// "their next draw step": used up as it skips one (CR 614.10a).
    Next,
    /// "their next combat phase this turn".
    NextThisTurn,
    /// "each instance of the chosen step or phase this turn"
    /// (Fatespinner).
    ThisTurn,
    /// "all combat phases of their next turn" (False Peace): `ThisTurn`
    /// once that turn begins.
    NextTurn,
}

/// A step or phase of `player`'s that an effect skips (CR 500.11, 614.10),
/// `def` the card whose effect it is.
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub struct StepSkip {
    pub player: crate::ids::PlayerId,
    pub part: SkipPart,
    pub span: SkipSpan,
    pub def: crate::card::CardRef,
}

#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug, Serialize, Deserialize)]
pub enum LossReason {
    LifeZeroOrLess,
    DrewFromEmptyLibrary,
    /// Ten or more poison counters (CR 704.5c).
    Poison,
    Conceded,
    /// An effect made an opponent win the game (CR 104.2b).
    OpponentWon,
    /// An effect said the player loses the game (CR 104.3e).
    Effect,
}

/// A resolved effect on a player's maximum hand size.
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub enum HandSizeEffect {
    /// "You have no maximum hand size for the rest of the game."
    None,
    /// "You have no maximum hand size until your next turn" (Deep Space
    /// Scan): while the player's `turns_begun` is below this.
    NoneUntil(u32),
    /// "You have no maximum hand size for as long as you control this
    /// Saga." (The Great Synthesis): while the player controls this
    /// permanent.
    NoneWhile(ObjId),
    /// "Your maximum hand size is reduced by three for the rest of the
    /// game." (Inspired Idea).
    Less(u8),
}

/// How much of the unrestricted mana in a player's pool each kind of
/// source made, one pool for each: at most this much of each kind of mana,
/// never more than the pool holds. Where the player's other mana could have
/// been spent, that was spent first on what doesn't ask, and this first on
/// what does.
#[derive(Copy, Clone, Default, PartialEq, Eq, Debug)]
pub struct MadeBy([crate::mana::ManaPool; 5]);

impl MadeBy {
    /// "Mana from a Treasure" (CR 111.10a).
    pub const TREASURE: usize = 0;
    /// Mana from a snow source (CR 107.4h).
    pub const SNOW: usize = 1;
    /// "Mana from a Cave".
    pub const CAVE: usize = 2;
    /// "Mana produced by creatures".
    pub const CREATURE: usize = 3;
    /// "Mana produced by basic lands".
    pub const BASIC_LAND: usize = 4;

    /// The mana the sources `kind` made.
    pub fn of(&self, kind: usize) -> &crate::mana::ManaPool {
        &self.0[kind]
    }

    pub fn of_mut(&mut self, kind: usize) -> &mut crate::mana::ManaPool {
        &mut self.0[kind]
    }

    pub fn is_empty(&self) -> bool {
        self.0.iter().all(crate::mana::ManaPool::is_empty)
    }

    pub fn each_mut(&mut self) -> impl Iterator<Item = &mut crate::mana::ManaPool> {
        self.0.iter_mut()
    }

    /// No more than `pool` holds.
    pub fn clip(&mut self, pool: &crate::mana::ManaPool) {
        for made in &mut self.0 {
            *made = made.min_each(pool);
        }
    }
}

#[derive(Clone, Debug)]
pub struct PlayerState {
    pub life: i32,
    /// The player's cards outside the game (CR 400.11a: the sideboard),
    /// as definitions: an effect that brings one in makes it an object
    /// (`Effect::FromOutside`).
    pub sideboard: Vec<crate::card::CardRef>,
    /// With a card in the game that lets cards be played from outside the
    /// game (`CardPool::outside_play`, The Holodeck), the sideboard's
    /// cards as objects, index for index: each in `Zone::Command` and in
    /// no zone list, so the usual offers and payments can judge it. Empty
    /// otherwise.
    pub outside: Vec<ObjId>,
    /// Index 0 is the bottom; the last element is the top.
    pub library: Vec<ObjId>,
    pub hand: Vec<ObjId>,
    pub graveyard: Vec<ObjId>,
    pub exile: Vec<ObjId>,
    pub mana_pool: ManaPool,
    pub lands_played_this_turn: u32,
    /// Turns of the game the player has begun ("your first, second, or
    /// third turn of the game"): counted as each of their turns begins.
    pub turns_begun: u32,
    /// The player has begun an extra turn this game (CR 500.7; "if you
    /// haven't begun an extra turn this game", H.M.S. Bounty).
    pub began_extra_turn: bool,
    /// Additional land plays granted this turn by resolved effects ("You
    /// may play an additional land this turn", CR 305.2).
    pub extra_land_plays: u32,
    /// Cards in the graveyard with flashback, so priority options skip the
    /// graveyard scan when there are none.
    pub flashback_in_graveyard: u32,
    /// Cards this player owns that are on an adventure in exile (CR
    /// 715.3d), so priority options skip the exile scan when there are none.
    pub adventures_in_exile: u32,
    /// Cards this player owns in exile that say "You may cast this card
    /// from exile." (`CardDef::exile_cast`), so priority options skip the
    /// exile scan when there are none.
    pub exile_cast_cards: u32,
    /// What resolved effects do to the player's maximum hand size (CR
    /// 402.2), each with its timestamp, which orders them among the static
    /// abilities that change it.
    pub hand_size_effects: Vec<(crate::ids::Timestamp, HandSizeEffect)>,
    /// The first spell this player cast this game, while it is the same
    /// object ("If this spell is the first spell you've cast this game",
    /// First Contact).
    pub first_spell: Option<ObjId>,
    pub drew_from_empty_library: bool,
    /// Poison counters (CR 122.1f); ten or more lose the game (704.5c).
    pub poison: u32,
    /// Rad counters (CR 122.1i, 728).
    pub rad: u32,
    /// Energy counters (CR 122.1, 107.14).
    pub energy: u32,
    pub lost: Option<LossReason>,
    pub mulligans_taken: u8,
    /// The creatures that don't untap in this player's next untap step.
    pub creatures_held: HeldCreatures,
    /// Untap steps this player skips (CR 500.11): "Each opponent skips
    /// their next untap step."
    pub skip_untap: u8,
    /// Turns this player skips (CR 500.11): "You skip your next turn."
    pub skip_turns: u32,
    /// Red mana in the pool that lasts until end of combat (firebending,
    /// CR 702.189a): at most this much red stays as each combat step
    /// ends (the player spends their other mana first), and no more than a
    /// payment left in the pool (`kept_within_pool`).
    pub combat_mana: u32,
    /// Mana in the pool that lasts until end of turn ("Until end of turn,
    /// you don't lose this mana as steps and phases end."): at most this
    /// much of each kind stays as a step ends (the player's other mana is
    /// taken to be spent first), and no more than a payment left in the
    /// pool (`kept_within_pool`).
    pub turn_mana: crate::mana::ManaPool,
    /// What made the mana in the pool ("mana from a Treasure", {S}).
    pub made_by: MadeBy,
    /// "Until end of turn, you don't lose unspent red mana as steps and
    /// phases end." (The Last Agni Kai): red mana stays as each step ends
    /// this turn, until the cleanup step (CR 514.2); cleared as a turn
    /// begins.
    pub keep_red_turn: bool,
}

impl PlayerState {
    pub fn zone_mut(&mut self, zone: Zone) -> &mut Vec<ObjId> {
        match zone {
            Zone::Library => &mut self.library,
            Zone::Hand => &mut self.hand,
            Zone::Graveyard => &mut self.graveyard,
            Zone::Exile => &mut self.exile,
            Zone::Battlefield | Zone::Stack | Zone::Command | Zone::PhasedOut => {
                unreachable!("{zone:?} is not a per-player zone")
            }
        }
    }
}

impl PlayerState {
    /// Of the mana that lasts past the step (`combat_mana`, `turn_mana`),
    /// what was just spent is gone: mana added later doesn't last in its
    /// place.
    #[inline]
    pub(crate) fn kept_within_pool(&mut self) {
        if self.combat_mana > 0 {
            let red = self.mana_pool.colored[crate::mana::Color::Red as usize];
            self.combat_mana = self.combat_mana.min(red);
        }
        if !self.turn_mana.is_empty() {
            self.turn_mana = self.turn_mana.min_each(&self.mana_pool);
        }
    }
}
