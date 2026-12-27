//! Trigger events one or two cards have (`TriggerSpec::OneOff`): each a
//! line of the table below, with the card language's words after `when`,
//! `whenever` or `at`, and the Oracle text. When each triggers is in
//! `engine/one_off.rs`.

use super::{
    WATCH_ACT, WATCH_ATTACK, WATCH_CAST, WATCH_COUNTERS, WATCH_DAMAGE, WATCH_DRAW,
    WATCH_LIFE_CHANGE, WATCH_STEP_BEGIN, WATCH_TARGETED, WATCH_TRIGGERED,
};
use crate::mana::Color;
use serde::{Deserialize, Serialize};

const WATCH_CAST_ACT: u32 = WATCH_CAST | WATCH_ACT;

macro_rules! one_offs {
    ($($(#[$doc:meta])* $name:ident: $words:literal => $text:literal, $watch:ident;)*) => {
        /// A trigger event of its own (`TriggerSpec::OneOff`).
        #[derive(Copy, Clone, Eq, PartialEq, Hash, Debug, Serialize, Deserialize)]
        pub enum OneOffTrigger {
            $($(#[$doc])* $name,)*
        }

        impl OneOffTrigger {
            pub const ALL: &'static [OneOffTrigger] = &[$(OneOffTrigger::$name),*];

            /// The card language's words, the leading `when`, `whenever`
            /// or `at` with them.
            pub const fn words(self) -> &'static str {
                match self {
                    $(OneOffTrigger::$name => $words,)*
                }
            }

            /// The Oracle text; `{this}` is the source.
            pub const fn text(self) -> &'static str {
                match self {
                    $(OneOffTrigger::$name => $text,)*
                }
            }

            /// The events it watches (`TriggerSpec::watch_mask`).
            pub const fn watch(self) -> u32 {
                match self {
                    $(OneOffTrigger::$name => $watch,)*
                }
            }
        }
    };
}

one_offs! {
    /// Eye of the Storm: a card, not a copy of one (its ruling).
    PlayerCastsInstantCard: "whenever a player casts instant or sorcery card" => "whenever a player casts an instant or sorcery card", WATCH_CAST;
    /// Spellweaver Helix: judged again as it resolves (CR 603.4).
    CastsNamesake: "whenever a player casts a card named as an exiled card" => "whenever a player casts a card, if it has the same name as one of the cards exiled with {this}", WATCH_CAST;
    /// Erdwal Illuminator (CR 701.16).
    InvestigatesFirst: "whenever you investigate first time each turn" => "whenever you investigate for the first time each turn", WATCH_ACT;
    /// Balduvian Fallen: "that much" is the {B} and {R} spent.
    CumulativePaid: "whenever this cumulative upkeep is paid" => "whenever {this}'s cumulative upkeep is paid", WATCH_ACT;
    /// Skophos Maze-Warden: "that creature" is the target.
    LabyrinthTargets: "whenever another creature becomes targeted by your labyrinth" => "whenever another creature becomes the target of an ability of a land you control named Labyrinth of Skophos", WATCH_TARGETED;
    /// Embodiment of Flame: a spell on the stack is the source.
    YourSpellDamages: "whenever a spell you control deals damage" => "whenever a spell you control deals damage", WATCH_DAMAGE;
    /// Flame Channeler.
    YourSpellDamagesOnce: "when a spell you control deals damage" => "when a spell you control deals damage", WATCH_DAMAGE;
    /// Ob Nixilis, Captive Kingpin: judged by all the life lost at once.
    OpponentLosesOne: "whenever one or more opponents each lose exactly 1 life" => "whenever one or more opponents each lose exactly 1 life", WATCH_LIFE_CHANGE;
    /// Mindlink Mech.
    CrewedFirst: "whenever this becomes crewed first time each turn" => "whenever {this} becomes crewed for the first time each turn", WATCH_ACT;
    /// Repeated Reverberation, a delayed trigger ("this turn" follows).
    NextSpellOrLoyalty: "when next you cast instant or sorcery or activate loyalty" => "when you next cast an instant spell, cast a sorcery spell, or activate a loyalty ability", WATCH_CAST_ACT;
    /// Fires of Mount Doom, a delayed trigger about the exiled card.
    PlaysThatCard: "when you play a card this way" => "when you play a card this way", WATCH_CAST;
    /// Havengul Lich, the same for casting it ("this turn" follows).
    CastsThatCard: "when you cast that card" => "when you cast it", WATCH_CAST;
    /// Voltaic Visionary (CR 607.2a).
    PlaysExiledWith: "when you play a card exiled with this" => "when you play a card exiled with {this}", WATCH_CAST;
    /// Orvar, the All-Form. What it targets is judged again as the ability
    /// resolves, by its one effect (CR 603.4).
    TargetsYourOthers: "whenever you cast instant or sorcery targeting your others" => "whenever you cast an instant or sorcery spell, if it targets one or more other permanents you control", WATCH_CAST;
    /// Shadow of the Second Sun (CR 505.1a).
    EnchantedSecondMain: "at beginning of each of enchanted player's postcombat main phases" => "at the beginning of each of enchanted player's postcombat main phases", WATCH_STEP_BEGIN;
    /// Shah of Naar Isle (CR 702.30a).
    EchoPaid: "when this echo cost is paid" => "when {this}'s echo cost is paid", WATCH_ACT;
    /// Aegar, the Freezing Flame: what dealt it damage is kept only with
    /// this trigger in the pool (`GameState::giant_damage`).
    GiantExcess: "whenever opposing creature or planeswalker is dealt excess damage after your giant wizard or spell" => "whenever a creature or planeswalker an opponent controls is dealt excess damage, if a Giant, Wizard, or spell you controlled dealt damage to it this turn", WATCH_DAMAGE;
    /// Creepy Puppeteer: "that creature" is the other attacker.
    AttacksWithOneOther: "whenever this attacks with exactly one other" => "whenever {this} attacks, if you attacked with exactly one other creature this combat", WATCH_ATTACK;
    /// Savior of Ollenbock (CR 702.149c).
    Trains: "whenever this trains" => "whenever {this} trains", WATCH_ACT;
    /// Strict Proctor: never set off by an event itself; the triggers a
    /// permanent entering set off are followed by it
    /// (`GameState::note_entering_triggers`).
    EnteringTriggers: "whenever a permanent entering triggers an ability" => "whenever a permanent entering causes a triggered ability to trigger", WATCH_TRIGGERED;
    /// All Will Be One: once for each permanent or player counters are put
    /// on at once, however many kinds (CR 122.1, 603.2c); "that much" is
    /// their number.
    PutsCountersAnywhere: "whenever you put one or more counters on permanent or player" => "whenever you put one or more counters on a permanent or player", WATCH_COUNTERS;
    /// Mirror-Shield Hoplite: "that ability" is the triggering object. A
    /// backup ability is known by its mark (`Procedure::BackupMark`).
    BackupTargets: "whenever creature you control becomes targeted by backup" => "whenever a creature you control becomes the target of a backup ability", WATCH_TARGETED;
    /// Tyvar the Bellicose: "that much" is the mana the ability made
    /// (`Event::ManaAbilityResolved`).
    ManaAbilityResolves: "whenever mana ability of this resolves" => "whenever a mana ability of {this} resolves", WATCH_ACT;
    /// Path of Mettle.
    TwoKeenAttack: "whenever you attack with 2 or more keen creatures" => "whenever you attack with at least two creatures that have first strike, double strike, vigilance, and/or haste", WATCH_ATTACK;
    /// Booby Trap: by the player and the card name it chose.
    ChosenPlayerDrawsName: "when the chosen player draws card with chosen name" => "when the chosen player draws a card with the chosen name", WATCH_DRAW;
    /// Quicksilver Fountain: judged again as it resolves
    /// (`Procedure::DrainFloods`, CR 603.4).
    AllLandsIslands: "at beginning of each end step while all lands are Islands" => "at the beginning of each end step, if all lands on the battlefield are Islands", WATCH_STEP_BEGIN;
    /// The same with its land type word changed (CR 612.1;
    /// `OneOffTrigger::with_land`).
    AllLandsPlains: "at beginning of each end step while all lands are Plains" => "at the beginning of each end step, if all lands on the battlefield are Plains", WATCH_STEP_BEGIN;
    AllLandsSwamps: "at beginning of each end step while all lands are Swamps" => "at the beginning of each end step, if all lands on the battlefield are Swamps", WATCH_STEP_BEGIN;
    AllLandsMountains: "at beginning of each end step while all lands are Mountains" => "at the beginning of each end step, if all lands on the battlefield are Mountains", WATCH_STEP_BEGIN;
    AllLandsForests: "at beginning of each end step while all lands are Forests" => "at the beginning of each end step, if all lands on the battlefield are Forests", WATCH_STEP_BEGIN;
}

macro_rules! one_off_statics {
    ($($(#[$doc:meta])* $name:ident: $words:literal => $text:literal;)*) => {
        /// A static ability of its own that acts on what its controller
        /// or a player they chose does (`PlayerStaticKind::OneOff`).
        #[derive(Copy, Clone, Eq, PartialEq, Hash, Debug, Serialize, Deserialize)]
        pub enum OneOffStatic {
            $($(#[$doc])* $name,)*
        }

        impl OneOffStatic {
            pub const ALL: &'static [OneOffStatic] = &[$(OneOffStatic::$name),*];

            /// The card language's words.
            pub const fn words(self) -> &'static str {
                match self {
                    $(OneOffStatic::$name => $words,)*
                }
            }

            /// The Oracle text, without its capital and final period;
            /// `{this}` is the source.
            pub const fn text(self) -> &'static str {
                match self {
                    $(OneOffStatic::$name => $text,)*
                }
            }
        }
    };
}

// What each does is in `engine/one_off_statics.rs`.
one_off_statics! {
    /// Guile.
    CounteringExiles: "countering exiles to play free" => "if a spell or ability you control would counter a spell, instead exile that spell and you may play that card without paying its mana cost";
    /// Booby Trap.
    ChosenRevealsDraws: "chosen player reveals draws" => "the chosen player reveals each card they draw";
    /// Cover of Winter.
    CombatShieldPerAge: "combat shield per age counter" => "if a creature would deal combat damage to you and/or one or more creatures you control, prevent X of that damage, where X is the number of age counters on {this}";
}

impl OneOffTrigger {
    /// Whether it is a delayed trigger that triggers once (CR 603.7c).
    pub const fn next(self) -> bool {
        matches!(
            self,
            OneOffTrigger::NextSpellOrLoyalty
                | OneOffTrigger::PlaysThatCard
                | OneOffTrigger::CastsThatCard
        )
    }
}

/// Triggers that are the same but for the basic land type they name, by its
/// color's place in `Color::ALL`.
const BY_LAND: [[OneOffTrigger; 5]; 1] = [[
    OneOffTrigger::AllLandsPlains,
    OneOffTrigger::AllLandsIslands,
    OneOffTrigger::AllLandsSwamps,
    OneOffTrigger::AllLandsMountains,
    OneOffTrigger::AllLandsForests,
]];

impl OneOffTrigger {
    /// The basic land type a text-changing effect can replace in it (CR
    /// 612.1), by its color.
    #[must_use]
    pub fn land(self) -> Option<Color> {
        BY_LAND.iter().find_map(|row| land_in(row, self))
    }

    /// The same naming the land type of `to`.
    #[must_use]
    pub fn with_land(self, to: Color) -> Self {
        with_land_in(&BY_LAND, self, to)
    }
}

/// The color of the land type `x` names, its place in `row`.
pub(super) fn land_in<T: Copy + PartialEq>(row: &[T; 5], x: T) -> Option<Color> {
    let i = row.iter().position(|y| *y == x)?;
    Color::ALL.get(i).copied()
}

/// What stands for `to`'s land type in the row of `rows` that has `x`; `x`
/// itself if none does.
pub(super) fn with_land_in<T: Copy + PartialEq>(rows: &[[T; 5]], x: T, to: Color) -> T {
    let row = rows.iter().find(|r| r.contains(&x));
    let i = Color::ALL.iter().position(|c| *c == to);
    row.zip(i).map_or(x, |(r, i)| r[i])
}
