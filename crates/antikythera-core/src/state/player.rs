//! Player state: a player's life, zones, mana pool and counters
//! (`PlayerState`), and why a player lost (`LossReason`). `state`
//! re-exports everything here.

use serde::{Deserialize, Serialize};

use super::Zone;
use crate::ids::ObjId;
use crate::mana::ManaPool;

/// `PlayerState::fate_skip`: draw steps.
pub const FATE_SKIP_DRAW: u8 = 1;
/// `PlayerState::fate_skip`: main phases.
pub const FATE_SKIP_MAIN: u8 = 2;
/// `PlayerState::fate_skip`: combat phases.
pub const FATE_SKIP_COMBAT: u8 = 4;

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
    /// Draw steps this player skips (CR 500.11): "Target player skips
    /// their next draw step."
    pub skip_draw: u8,
    /// Combat phases this player skips: "Target opponent skips their next
    /// combat phase."
    pub skip_combat: u8,
    /// Untap steps of this player's in which no creature untaps:
    /// "Creatures don't untap during target player's next untap step."
    pub skip_creature_untap: u8,
    /// Untap steps this player skips (CR 500.11): "Each opponent skips
    /// their next untap step."
    pub skip_untap: u8,
    /// Turns this player skips (CR 500.11): "You skip your next turn."
    pub skip_turns: u32,
    /// Combat phases this player skips this turn only ("... skips their
    /// next combat phase this turn"); cleared as the turn ends.
    pub skip_combat_this_turn: u8,
    /// "Target player skips all combat phases of their next turn." (False
    /// Peace): the turns of theirs to come it applies to, one each.
    pub skip_combats_turns: u8,
    /// What this player skips each instance of this turn (Fatespinner):
    /// `FATE_SKIP_DRAW`, `FATE_SKIP_MAIN`, `FATE_SKIP_COMBAT`; cleared as
    /// the turn ends.
    pub fate_skip: u8,
    /// Red mana in the pool that lasts until end of combat (firebending,
    /// CR 702.189a): at most this much red stays as each combat step
    /// ends (the player spends their other mana first).
    pub combat_mana: u32,
    /// Mana in the pool that lasts until end of turn ("Until end of turn,
    /// you don't lose this mana as steps and phases end."): at most this
    /// much of each kind stays as a step ends (the player's other mana is
    /// taken to be spent first).
    pub turn_mana: crate::mana::ManaPool,
    /// Mana in the pool that Treasures made ("mana from a Treasure"): at
    /// most this much of each kind, never more than the pool holds. Where
    /// the player's other mana could have been spent, that was spent first
    /// on what doesn't ask, and this first on what does.
    pub treasure_mana: crate::mana::ManaPool,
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
