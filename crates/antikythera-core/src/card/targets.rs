//! Target specifications (CR 115): what a spell or ability's "target"
//! must be (`TargetSpec`, with `ManyTargets` for a variable number of
//! them), the checks a set of chosen targets must pass (`types_distinct`,
//! `colors_distinct`, `spec_for`), and what a filter or a cost change says
//! about targets (`TargetChooser`, `SpellTargets`, `CostTarget`).
//! `ObjFilter`, which several of these hold, stays in `card.rs`: costs,
//! conditions and counts use it too. Everything here is re-exported from
//! `card`, which is the path the rest of the workspace uses.

use serde::{Deserialize, Serialize};

use super::{CardType, Num, ObjFilter, Subtype, TypeSet, Who};

/// Who chooses a target of a filter with `ObjFilter::chooser`.
#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug, Serialize, Deserialize)]
pub enum TargetChooser {
    /// "of an opponent's choice": an opponent of the controller (in a
    /// multiplayer game, the next in turn order); with "they control"
    /// (`Who::Opponents`), one of that opponent's permanents.
    Opponent,
    /// "that player controls of their choice": the triggering player.
    ThatPlayer,
    /// "its controller chooses target permanent another player controls"
    /// (Confusion in the Ranks): the triggering object's controller, as
    /// it is or last existed.
    TriggeringController,
    /// "its controller chooses target creature one of their opponents
    /// controls" (Necrotic Plague): the same player, among what their
    /// opponents control.
    TriggeringControllersFoe,
    /// "target creature of your choice, then ... of an opponent's choice"
    /// (Diaochan, Artful Beauty): the controller, said.
    You,
    /// "target creature of defending player's choice" (Erithizon): the
    /// player the source is attacking (CR 506.2).
    DefendingPlayer,
}

/// What a spell must target ("that targets a creature", "that targets you
/// or a permanent you control").
#[derive(Clone, Eq, PartialEq, Hash, Debug, Serialize, Deserialize)]
#[allow(clippy::struct_excessive_bools)] // each is one printed qualifier
pub struct SpellTargets {
    /// "you" (the player judging).
    pub you: bool,
    /// "a player".
    pub player: bool,
    /// "a creature", "a permanent you control".
    pub filter: Option<ObjFilter>,
    /// "an opponent" (of the player judging).
    #[serde(default)]
    pub opponent: bool,
    /// "with a single target" (nothing else set): exactly one target was
    /// chosen, the same object chosen twice being two (CR 115.9a). "that
    /// targets only a single creature you control": every one of its
    /// targets is the same object or player, and that matches.
    #[serde(default)]
    pub single: bool,
}

/// What a spell's target must be. One entry per "target" word in the text.
#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug, Serialize, Deserialize)]
pub enum TargetSpec {
    /// "any target": a creature, player, planeswalker, or battle (CR 115.4).
    Any,
    Creature,
    /// "target player or planeswalker".
    PlayerOrPlaneswalker,
    /// "target creature or planeswalker".
    CreatureOrPlaneswalker,
    /// "target land".
    Land,
    Player,
    /// "target tapped creature".
    TappedCreature,
    /// "target creature you control" (equip, CR 702.6a).
    CreatureYouControl,
    /// "target artifact, creature, or land".
    ArtifactCreatureOrLand,
    /// "target artifact or enchantment".
    ArtifactOrEnchantment,
    /// "target artifact".
    Artifact,
    /// "target enchantment".
    Enchantment,
    /// "target permanent".
    Permanent,
    /// "another target creature": a creature other than the ability's
    /// source.
    OtherCreature,
    /// "another target permanent".
    OtherPermanent,
    /// "target nonlegendary creature you control" (Kiki-Jiki).
    NonlegendaryCreatureYouControl,
    /// "target creature card in your graveyard" (Gravedigger).
    CreatureCardInYourGraveyard,
    /// "target Assembly-Worker creature" (Mishra's Factory): a creature with
    /// this subtype.
    CreatureWithSubtype(Subtype),
    /// "target spell": a spell on the stack (CR 115.1).
    Spell,
    /// "target creature spell".
    CreatureSpell,
    /// "target noncreature spell".
    NoncreatureSpell,
    /// An object on the stack (CR 115.1): "target spell or ability",
    /// "target activated or triggered ability", "target activated ability
    /// from an artifact source" (`source`: the ability's source has that
    /// card type, as it last existed if it has left). Mana abilities never
    /// use the stack, so are never targeted (CR 605.3b). `yours`: "...
    /// you control".
    OnStack {
        spells: bool,
        activated: bool,
        triggered: bool,
        source: Option<CardType>,
        #[serde(default)]
        yours: bool,
        /// "... with a single target" (CR 115.9a): one target was chosen
        /// for it as it was put on the stack.
        #[serde(default)]
        single: bool,
        /// "target instant spell, sorcery spell, activated ability, or
        /// triggered ability": a spell only if it is an instant or sorcery.
        #[serde(default)]
        instant_sorcery: bool,
        /// "target activated ability, triggered ability, or noncreature
        /// spell": a spell only if it isn't a creature spell.
        #[serde(default)]
        noncreature: bool,
        /// Printed as a list: "target spell, activated ability, or
        /// triggered ability" (the same objects as "spell or ability").
        #[serde(default)]
        listed: bool,
        /// More qualities, `STACK_*` bits: "you don't control", a
        /// colorless or legendary spell.
        #[serde(default)]
        quals: u8,
        /// "target spell or ability that targets a permanent you control"
        /// (Not of This World): the pool's `n`th filter, whose
        /// `ObjFilter::targeting` the object's targets must satisfy.
        #[serde(default)]
        targeting: Option<u16>,
    },
    /// "target opponent".
    Opponent,
    /// "target opponent or planeswalker".
    OpponentOrPlaneswalker,
    /// "target opponent, creature an opponent controls, or planeswalker an
    /// opponent controls" (Nicol Bolas, God-Pharaoh).
    OpponentOrTheirs,
    /// "target artifact or creature".
    ArtifactOrCreature,
    /// "target player or battle".
    PlayerOrBattle,
    /// "target creature or player" (older Oracle wording, Firesong and
    /// Sunspeaker): no planeswalker or battle.
    CreatureOrPlayer,
    /// "target opponent or battle" (Ayara, Widow of the Realm).
    OpponentOrBattle,
    /// "another target battle or opponent" (Invasion of Regatha): a
    /// battle other than the source, or an opponent.
    OtherBattleOrOpponent,
    /// "target permanent or player" (Powerful Broker).
    PermanentOrPlayer,
    /// "target attacking or blocking creature".
    AttackingOrBlockingCreature,
    /// "target attacking creature".
    AttackingCreature,
    /// "target blocking creature".
    BlockingCreature,
    /// A battlefield object matching the pool's `n`th interned filter
    /// ("target nonblack creature", "target creature an opponent controls").
    Filtered(u16),
    /// A spell matching the filter ("target instant spell", "target
    /// artifact or enchantment spell"); judged on its characteristics.
    SpellFiltered(u16),
    /// One target that is a spell or a battlefield object matching the
    /// pool's `n`th filter ("target spell or creature", "target spell or
    /// permanent", CR 115.1).
    SpellOr(u16),
    /// A card in a graveyard matching the filter ("target card from a
    /// graveyard", "target instant card from your graveyard"); `who` is
    /// whose graveyard, judged from the caster. Several such targets of
    /// one ability with `who` `Any` come from a single graveyard ("up to
    /// two target cards from a single graveyard") unless `graveyards`
    /// ("up to two target cards from graveyards").
    GraveyardCard {
        filter: u16,
        who: Who,
        graveyards: bool,
    },
    /// A face-up card in exile matching the filter ("target exiled card
    /// with warp", "target card you own in exile that has an Adventure");
    /// `who` is its owner, judged from the caster. `linked`: only one of
    /// the cards the source's abilities exiled ("target creature card
    /// exiled with The Darkness Crystal", CR 607.2a).
    ExileCard {
        filter: u16,
        who: Who,
        linked: bool,
    },
    /// "up to two target creatures" (CR 601.2c, 115.1d): the pool's `n`th
    /// optional spec (`CardPool::up_to`). The caster may stop choosing at
    /// an optional target; the optional targets come last.
    UpTo(u16),
    /// "any target chosen at random", "target creature an opponent
    /// controls chosen at random" (Goblin Test Pilot, Scab-Clan Giant):
    /// the pool's `n`th spec (`CardPool::up_to`, shared with optional
    /// specs), the target picked at random among the legal ones as the
    /// ability is put on the stack (CR 601.2c, 603.3d), not by a player.
    Random(u16),
    /// "X target creatures", "one or two target creatures", "any number of
    /// target cards" (CR 601.2c): the pool's `n`th variable group
    /// (`CardPool::many`). One spec for the whole group, which is an
    /// ability's last; its targets fill the rest of the target list.
    Many(u16),
    /// "any other target": as `Any`, but not the source ("he deals damage
    /// ... to any other target") nor an object or player another of the
    /// ability's "target" words chose (Boulder Dash's "2 damage to any
    /// target and 1 damage to any other target").
    AnyOther,
    /// "any other target" after a first "any target" ("4 damage to any
    /// target and 3 damage to each of up to two other targets", Drakuseth,
    /// Maw of Flames): as `AnyOther`, but the source may be chosen.
    AnyOtherTarget,
    /// "any other target" of an Aura's ability in which the enchanted
    /// creature deals the damage ("When this Aura enters, enchanted
    /// creature deals damage equal to its power to any other target",
    /// Pain for All): as `AnyOther`, and not what the source is attached
    /// to either.
    AnyOtherHost,
    /// "any target that was dealt damage this turn" (Needle Drop): as
    /// `Any`, but only a player or permanent dealt damage this turn.
    AnyDamaged,
    /// "any target other than that permanent" (Toralf, God of Fury): as
    /// `Any`, but not the triggering object (`GameState::trigger_rel_ok`).
    AnyNotTriggering,
    /// "target player who lost life this turn" (Rix Maadi Guildmage; CR
    /// 119.3: `TurnEvent::LifeLost`).
    PlayerLostLife,
    /// "any target of an opponent's choice" (Karplusan Minotaur): as
    /// `Any`, chosen by the next opponent in turn order (CR 601.2c).
    AnyOpponentChooses,
    /// "any target of their choice" (Pandemonium): as `Any`, chosen by the
    /// controller of the object that triggered the ability (CR 603.3d).
    AnyTheirChoice,
    /// "target artifact, creature, planeswalker, or opponent" (Price of
    /// Betrayal).
    ArtifactCreaturePlaneswalkerOrOpponent,
    /// "another target player" (Biomantic Mastery): a player no other
    /// "target" word of the spell or ability chose (CR 115.3).
    OtherPlayer,
    /// "target player other than that player" in an enchanted player's
    /// trigger (Curse of Surveillance): any player but the one the source
    /// Aura enchants (as it last existed, CR 608.2h).
    PlayerNotEnchanted,
    /// "target player dealt damage by this creature this turn" (Wicked
    /// Akuba): the ability's source dealt damage to that player this turn
    /// (`GameState::damaged_players_this_turn`).
    PlayerDamagedBySource,
    /// "target player who was dealt combat damage by Hope of Ghirapur
    /// this turn": the ability's source dealt combat damage to that player
    /// this turn (`GameState::combat_damaged_players_this_turn`).
    PlayerCombatDamagedBySource,
    /// "target permanent or suspended card", "target nonland permanent or
    /// suspended card" (CR 702.62b): a permanent matching the pool's
    /// filter, or a card in exile that has suspend and a time counter on
    /// it (any owner's).
    PermanentOrSuspended(u16),
    /// "target creature on the battlefield or creature card in a
    /// graveyard" (Taskmaster, Mercenary Mimic): a permanent matching the
    /// pool's filter, or a card in any graveyard matching it.
    PermanentOrGraveyard(u16),
    /// "target instant or sorcery card from your graveyard or exiled card
    /// with flashback you own" (Sorceress's Schemes): a card in the
    /// caster's graveyard matching the pool's `grave` filter, or a face-up
    /// card the caster owns in exile matching `exile`.
    GraveyardOrExile {
        grave: u16,
        exile: u16,
    },
    /// "target nonland permanent controlled by a player who was dealt combat
    /// damage by three or more Pirates this turn" (Admiral Beckett Brass;
    /// `GameState::pirate_hits_this_turn`).
    NonlandOfPirated,
    /// "target player, planeswalker, or Sliver creature" (Cautery Sliver).
    PlayerPlaneswalkerOrSliver,
    /// "another target permanent or opponent" (Etched Slith): a permanent
    /// other than the source, or an opponent.
    OtherPermanentOrOpponent,
    /// "target spell, nonland permanent, or card in a graveyard" (Endless
    /// Detour).
    SpellNonlandOrGraveyard,
}

/// `TargetSpec::OnStack::quals`: "target activated or triggered ability
/// you don't control" (one an opponent controls).
pub const STACK_OTHERS: u8 = 1;

/// `TargetSpec::OnStack::quals`: "target triggered ability or colorless
/// spell": a spell only if it is colorless (CR 105.2c).
pub const STACK_COLORLESS: u8 = 1 << 1;

/// `TargetSpec::OnStack::quals`: "target activated ability, triggered
/// ability, or legendary spell": a spell only if it is legendary.
pub const STACK_LEGENDARY: u8 = 1 << 2;

/// `TargetSpec::OnStack::quals`: "target loyalty ability of a
/// planeswalker" (Verdant Command): an activated ability with a loyalty
/// cost (CR 606.3).
pub const STACK_LOYALTY: u8 = 1 << 3;

/// `TargetSpec::OnStack::quals`: "from a colorless source".
pub const STACK_FROM_COLORLESS: u8 = 1 << 4;

/// `TargetSpec::OnStack::quals`: "from a noncreature source".
pub const STACK_FROM_NONCREATURE: u8 = 1 << 5;

/// `TargetSpec::OnStack::quals`: "from an artifact, creature, enchantment,
/// or land" (Interdict).
pub const STACK_FROM_PERMANENT: u8 = 1 << 6;

/// `TargetSpec::OnStack::quals`: "that targets only a single permanent or
/// player" (Radiate): however many times it targets that one (its
/// rulings).
pub const STACK_ONE_TARGET: u8 = 1 << 7;

/// A variable number of targets of one kind (CR 601.2c): at least `min`,
/// at most `max` (any number if `None`); X is the spell's X.
#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug, Serialize, Deserialize)]
pub struct ManyTargets {
    pub spec: TargetSpec,
    pub min: Num,
    pub max: Option<Num>,
    /// "with total mana value 3 or less": the chosen objects' printed
    /// mana values add up to at most this (CR 601.2c).
    #[serde(default)]
    pub total_mv: Option<Num>,
    /// "with total power 10 or less" (Nethroi, Apex of Death): the powers
    /// of the chosen cards where they are add up to at most this, judged
    /// again as the ability resolves (`targets_legal`).
    #[serde(default)]
    pub total_power: Option<Num>,
    /// "with different names" (CR 201.2): no two chosen objects share a
    /// name.
    #[serde(default)]
    pub different_names: bool,
    /// "up to one target nonland card of each card type from your
    /// graveyard" (Uldaros Theorix): one object for each card type, so
    /// the chosen objects must each stand for a different card type they
    /// have (`types_distinct`); `max` is unbounded.
    #[serde(default)]
    pub each_card_type: bool,
    /// "For each color, return up to one target card of that color from
    /// your graveyard" (All Suns' Dawn): one object for each color, so
    /// the chosen objects must each stand for a different color they have
    /// (`colors_distinct`); a colorless object fits none.
    #[serde(default)]
    pub each_color: bool,
}

/// Whether each type set can be given a different card type of its own
/// (a matching, CR 601.2c: "up to one target ... of each card type"; an
/// artifact creature card fills the artifact or the creature place).
pub fn types_distinct(sets: &[TypeSet]) -> bool {
    fn assign(sets: &[TypeSet], used: u16) -> bool {
        let Some((first, rest)) = sets.split_first() else {
            return true;
        };
        first
            .iter()
            .map(|t| 1u16 << (t as u16))
            .any(|bit| used & bit == 0 && assign(rest, used | bit))
    }
    sets.len() <= 9 && assign(sets, 0)
}

/// Whether each color set can be given a different color of its own (a
/// matching: "For each color, ... up to one target card of that color").
pub fn colors_distinct(sets: &[crate::mana::ColorSet]) -> bool {
    fn assign(sets: &[crate::mana::ColorSet], used: u8) -> bool {
        let Some((first, rest)) = sets.split_first() else {
            return true;
        };
        first
            .iter()
            .map(|c| 1u8 << (c as u8))
            .any(|bit| used & bit == 0 && assign(rest, used | bit))
    }
    sets.len() <= 5 && assign(sets, 0)
}

/// The spec the `i`th chosen target answers: a variable group's spec
/// (`TargetSpec::Many`, always last) repeats to the end of the list.
pub fn spec_for(specs: &[TargetSpec], i: usize) -> Option<TargetSpec> {
    specs.get(i).copied().or_else(|| {
        specs
            .last()
            .copied()
            .filter(|s| matches!(s, TargetSpec::Many(_)))
    })
}

impl TargetSpec {
    /// Targets on the stack.
    pub const fn is_spell(self) -> bool {
        matches!(
            self,
            TargetSpec::Spell
                | TargetSpec::CreatureSpell
                | TargetSpec::NoncreatureSpell
                | TargetSpec::SpellFiltered(_)
                | TargetSpec::OnStack { .. }
        )
    }

    /// Targets in graveyards.
    pub const fn is_graveyard(self) -> bool {
        matches!(
            self,
            TargetSpec::CreatureCardInYourGraveyard | TargetSpec::GraveyardCard { .. }
        )
    }

    /// Targets in exile.
    pub const fn is_exile(self) -> bool {
        matches!(self, TargetSpec::ExileCard { .. })
    }
}

/// The targets a `CostChange` looks for (`CostChange::target`). With none
/// of `this`, `you` and `filter`, any target counts ("for each target").
#[derive(Clone, Eq, PartialEq, Hash, Debug, Default, Serialize, Deserialize)]
pub struct CostTarget {
    /// The source itself ("that target this creature").
    pub this: bool,
    /// The source's controller ("that target you or a permanent you
    /// control").
    pub you: bool,
    /// A permanent matching this, judged for the source's controller
    /// ("that target a creature or planeswalker you control").
    pub filter: Option<ObjFilter>,
    /// "for each target", "for each creature it targets": the change once
    /// for each such target (each object or player once); otherwise once
    /// however many there are.
    pub each: bool,
}
