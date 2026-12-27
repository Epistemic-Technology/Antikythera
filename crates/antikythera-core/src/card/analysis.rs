//! What is worked out about cards before a game, so the game can skip
//! work: the facts about one effect, about one ability, about one
//! definition, and about the whole pool. `docs/architecture/
//! static-analysis.md` lists every such analysis, here and elsewhere.
//!
//! Each level is made from the one below it:
//!
//! - [`Effect::facts`] says what one effect is, by itself. It names every
//!   variant and has no catch-all, so a new effect doesn't compile until
//!   it is put in a group.
//! - [`AbilityDef::facts`] is the union over the effects that happen as
//!   the ability resolves ([`AbilityDef::all_effects`], the walk in
//!   `nested.rs`). `CardPool::ability_facts` adds what depends on other
//!   definitions (a token made, a reflexive ability).
//! - `DefFlags::of` and `CardPool::def_facts` are what `CardPool::add`
//!   stores on a definition.
//! - `CardPool::caps_of` is what one definition turns on for the whole
//!   pool ([`PoolCaps`]); the pool's flags are the union over its
//!   definitions.
//!
//! [`CardPool::audit`] works all of them out again from the finished pool
//! and compares them with what was stored.

use super::{
    AbilityDef, CardDef, CardDest, CardPool, CardSet, CastFreeFrom, ChooseAct, Condition,
    CountExpr, CounterKind, CounteredTo, DefFlags, Effect, EffectCond, GrantedWay, Keyword,
    KeywordSet, Layer, LibraryPlace, MOVE_ANY_NUMBER, Modification, PlayerStaticKind, PlayerTest,
    Recipient, Relation, Replacement, ReplacementAbility, Replaces, SacCost, SpellFrom, SpendAs,
    SpentKind, SpentUse, StaticCondition, Supertype, TargetSpec, TriggerSpec, TriggeredAbility,
};

/// What one effect is, by itself: not what the effects inside it are.
#[derive(Copy, Clone, Eq, PartialEq, Default)]
pub struct EffectFacts(u8);

impl EffectFacts {
    pub const NONE: EffectFacts = EffectFacts(0);
    /// Applying it may ask a player a question in the middle of
    /// resolution ([`Effect::asks`]). Missed, the question comes with no
    /// snapshot to answer it from: a debug build stops ("mid-event
    /// decision without a snapshot"), a release build may answer wrongly.
    pub const ASKS: EffectFacts = EffectFacts(1);
    /// It adds mana (CR 106.4), so an activated ability with it may be a
    /// mana ability (CR 605.1a; [`Effect::adds_mana`]). Missed, the
    /// ability uses the stack.
    pub const ADDS_MANA: EffectFacts = EffectFacts(2);
    /// It acts on or through the Aura or Equipment that grants its
    /// ability (`Recipient::Granter`; [`Effect::names_granter`]). Missed,
    /// two grants of the ability are one ability, and the granter isn't
    /// found.
    pub const NAMES_GRANTER: EffectFacts = EffectFacts(4);
    /// It names the objects of its batched trigger's batch
    /// (`Recipient::BatchKept`; [`Effect::names_batch`]). Missed, the
    /// trigger doesn't keep them.
    pub const NAMES_BATCH: EffectFacts = EffectFacts(8);
    /// It may put onto the battlefield a permanent whose definition isn't
    /// known until it resolves, so it could choose something as it enters
    /// (CR 614.12), its own entering replacement could meet another and
    /// need an order (CR 616.1), or it could meet its namesake under the
    /// legend rule (CR 704.5j; `CardPool::ability_enters`). A token's definition is known:
    /// `CardPool::ability_facts` looks at it. Missed, as for `ASKS`.
    pub const ENTERS_UNKNOWN: EffectFacts = EffectFacts(16);

    /// Each fact with its name, for a test's report.
    pub const NAMED: [(&'static str, EffectFacts); 5] = [
        ("asks", EffectFacts::ASKS),
        ("adds_mana", EffectFacts::ADDS_MANA),
        ("names_granter", EffectFacts::NAMES_GRANTER),
        ("names_batch", EffectFacts::NAMES_BATCH),
        ("enters_unknown", EffectFacts::ENTERS_UNKNOWN),
    ];

    #[must_use]
    pub const fn has(self, fact: EffectFacts) -> bool {
        self.0 & fact.0 != 0
    }

    #[must_use]
    pub const fn union(self, other: EffectFacts) -> EffectFacts {
        EffectFacts(self.0 | other.0)
    }

    /// This fact if `on`, else none.
    const fn when(self, on: bool) -> EffectFacts {
        if on { self } else { EffectFacts::NONE }
    }
}

impl std::ops::BitOr for EffectFacts {
    type Output = EffectFacts;
    fn bitor(self, other: EffectFacts) -> EffectFacts {
        self.union(other)
    }
}

impl std::fmt::Debug for EffectFacts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_set()
            .entries(
                EffectFacts::NAMED
                    .iter()
                    .filter(|(_, fact)| self.has(*fact))
                    .map(|(name, _)| name),
            )
            .finish()
    }
}

impl Effect {
    /// What this effect is, by itself ([`EffectFacts`]). An effect that
    /// holds others says nothing here about them: ask
    /// [`AbilityDef::facts`], or fold over [`Effect::with_nested`].
    ///
    /// Every variant is named and there is no catch-all: a new effect
    /// must be put in a group, and "nothing here" is a decision like the
    /// others. Don't add `_ =>`; `tests/tables.rs` fails if one appears.
    #[allow(clippy::too_many_lines)] // every effect, once
    #[allow(clippy::match_same_arms)] // an arm is a reason, not a result
    pub fn facts(&self) -> EffectFacts {
        use EffectFacts as F;
        let g = Recipient::Granter;
        let b = Recipient::BatchKept;
        match self {
            // Mana whose kind or amount its controller chooses.
            Effect::AddMana(..)
            | Effect::AddManaOneOf(..)
            | Effect::AddManaExiledColors
            | Effect::AddManaColorAmong { .. }
            | Effect::AddManaSourceColor
            | Effect::AddManaTimes { .. }
            | Effect::AddManaTwoColors(..)
            | Effect::AddManaCombination { .. }
            | Effect::AddManaOneOfTimes { .. }
            | Effect::AddManaLandCould { .. } => F::ADDS_MANA.union(F::ASKS),
            // Mana with nothing to choose.
            Effect::AddManaProduced
            | Effect::AddManaProducedNamesakes
            | Effect::AddManaEachExiledColor
            | Effect::AddManaColorsAmong(..)
            | Effect::DoublePool
            | Effect::AddManaCommander { .. } => F::ADDS_MANA,
            // A chosen card enters, whatever it is; a card discarded or
            // exiled may have a replacement of its own.
            Effect::MovePicked { .. } | Effect::Whole { .. } => F::ASKS | F::ENTERS_UNKNOWN,
            // By what they act on.
            Effect::DamageFrom { source, to, .. } => {
                F::NAMES_GRANTER.when(*source == g || *to == g)
            }
            Effect::DealDamage { to, .. }
            | Effect::Destroy { to }
            | Effect::AddCounters { to, .. } => F::NAMES_GRANTER.when(*to == g),
            // "Remove X counters from target permanent": each kind chosen
            // (Thornmantle Striker). "Remove two time counters from target
            // permanent or suspended card": the last one off lets its
            // owner cast it (CR 702.62a).
            Effect::RemoveCounters { kind, to, .. } => {
                F::NAMES_GRANTER.when(*to == g)
                    | F::ASKS.when(matches!(kind, CounterKind::Any | CounterKind::Time))
            }
            Effect::ReturnToHand { what } | Effect::Sacrifice { what } => {
                F::NAMES_GRANTER.when(*what == g) | F::NAMES_BATCH.when(*what == b)
            }
            Effect::SacrificeBy { who, what } => {
                F::NAMES_GRANTER.when(*what == g && matches!(who, Recipient::GranterController))
            }
            Effect::DrawCards { who, .. } => {
                F::NAMES_GRANTER.when(*who == Recipient::GranterController)
            }
            Effect::ChooseAct { act, filter, .. } => {
                F::ASKS
                    | F::NAMES_GRANTER.when(filter.not_granter)
                    | F::NAMES_BATCH.when(matches!(act, ChooseAct::FromBatch))
            }
            // What returns from exile or is copied is not known ahead:
            // what a permanent becomes a copy of may be legendary too
            // (Mirage Mirror copying a legend its controller has).
            // "Whenever you discard one or more cards, exile them from
            // your graveyard." (Toluz, Clever Conductor).
            Effect::ReturnToBattlefield { what, .. } => {
                F::ENTERS_UNKNOWN | F::NAMES_BATCH.when(*what == b)
            }
            Effect::Exile { what } => F::NAMES_BATCH.when(*what == b),
            // "until this leaves the battlefield": it may leave in the
            // state-based actions right after (the exiled creature's
            // toughness bonus kept it alive), and the card is back at once.
            Effect::ExileLinked { what, until } => {
                F::NAMES_BATCH.when(*what == b) | F::ENTERS_UNKNOWN.when(*until)
            }
            Effect::ExileUntilHost { .. } => F::ENTERS_UNKNOWN,
            // The source card itself, but the effect doesn't say which that
            // is: ninjutsu's from the hand (Sakashima's Student enters as a
            // copy, a second Higure meets the legend rule), craft's back
            // face, a melded pair.
            Effect::EnterAttacking | Effect::ReturnTransformed | Effect::Meld { .. } => {
                F::ENTERS_UNKNOWN
            }
            // "one of them" of a batch (Twilight Diviner).
            Effect::Suspect { what, .. } => {
                (F::NAMES_BATCH | F::ASKS).when(matches!(what, Recipient::BatchOne { .. }))
            }
            Effect::CreateTokenCopy { of, .. } => {
                F::ENTERS_UNKNOWN
                    | (F::NAMES_BATCH | F::ASKS).when(matches!(of, Recipient::BatchOne { .. }))
            }
            Effect::BecomeCopy { .. } => F::ENTERS_UNKNOWN,
            // The player chooses what it enchants.
            Effect::ReturnAsAura { .. } => F::ASKS | F::ENTERS_UNKNOWN,
            // Most ask, and many put cards onto the battlefield.
            // "exile one of them": a batch's. The one that
            // adds mana is a loyalty ability's, never a mana ability (CR
            // 605.1a).
            // The backup mark is only a mark.
            Effect::Procedure { what, who } => {
                if matches!(what, crate::card::Procedure::BackupMark) {
                    return F::NONE;
                }
                F::ENTERS_UNKNOWN
                    | F::NAMES_GRANTER.when(*who == g)
                    | F::ASKS
                    | F::NAMES_BATCH.when(matches!(
                        what,
                        crate::card::Procedure::ExileOneDiscardedCast
                            | crate::card::Procedure::MayReturnOneOfThem
                            | crate::card::Procedure::MayReturnOneOfThoseDragons
                            | crate::card::Procedure::CounterEachOfBatchDraw
                    ))
            }
            // A question in some forms only. "look at the top nine cards
            // ..., exile two of them face down" (Black Cat, Cunning
            // Thief): the player chooses. "Choose one of them."
            Effect::RevealDrawOrPay { .. } => F::ASKS,
            Effect::ExilePlayable { dig, choose, .. } => F::ASKS.when(*dig > 0 || *choose),
            // A card put onto the battlefield is not known until it
            // resolves: it can meet its namesake or a replacement.
            // Several cards put on the bottom of a library "in any order".
            Effect::PutCard { what, to, random } => F::ASKS.when(
                matches!(to, CardDest::Battlefield { .. })
                    || matches!(to, CardDest::LibraryBottom)
                        && !random
                        && !matches!(what, CardSet::It | CardSet::ItUnlessCast),
            ),
            // "If two or more players are tied for lowest life total, you
            // choose one of them" (Loxodon Peacekeeper).
            Effect::GiveControl { to, .. } => F::ASKS.when(matches!(
                to,
                Recipient::PlayersWhere {
                    test: PlayerTest::LowestLife,
                    ..
                }
            )),
            // "Move any number of +1/+1 counters": how many is asked as
            // it resolves (Bioshift; it panicked outside a "you may").
            // "Move a counter from target creature onto a second target
            // creature": which kind is asked (Leech Bonder).
            Effect::MoveCounters { kind, count, .. } => F::ASKS.when(
                matches!(count, Some(MOVE_ANY_NUMBER)) || (kind.is_none() && count.is_some()),
            ),
            // Cards with a name in a hidden zone: which the searcher finds
            // (CR 701.23b). A revealed hand isn't searched.
            Effect::ExileSameName {
                any,
                hand,
                hand_graveyard,
                ..
            } => F::ASKS.when(*any || !(*hand || *hand_graveyard)),
            Effect::ExileChosenName { .. } => F::ASKS,
            Effect::Counter { dest, .. } => {
                F::ASKS.when(matches!(dest, CounteredTo::LibraryTopOrBottom))
            }
            Effect::PutInLibrary { what, place, .. } => F::ASKS.when(
                matches!(
                    place,
                    LibraryPlace::TopOrBottom
                        | LibraryPlace::FromTopOrBottom(_)
                        | LibraryPlace::ChosenTopOrBottom
                ) || place.keeps_order() && what.may_be_several(),
            ),
            // A question whenever it is applied.
            Effect::YouMay(..)
            | Effect::ChooseSkipThisTurn { .. }
            | Effect::RevealFaceDown { .. }
            | Effect::PlayerMay { .. }
            | Effect::PlayerDoes { .. }
            | Effect::AnyPlayerMay { .. }
            | Effect::ForEachCouldnt(..)
            | Effect::Repeat { .. }
            | Effect::RepeatProcessWhile(..)
            | Effect::RevealEachUnlessLife { .. }
            | Effect::ReattachSameController { .. }
            | Effect::RepeatEach { .. }
            | Effect::EachPutsFromGraveyard { .. }
            | Effect::IfKicked(..)
            | Effect::IfYouDo(..)
            | Effect::IfYouDoOr(..)
            | Effect::Otherwise(..)
            | Effect::IfCondition(..)
            | Effect::IfTarget { .. }
            | Effect::IfAny { .. }
            | Effect::IfCard { .. }
            | Effect::GraveyardKeep { .. }
            | Effect::ThosePlayersPutExiled { .. }
            | Effect::SearchForEachMoved { .. }
            | Effect::Instead { .. }
            | Effect::UnlessPays { .. }
            | Effect::WithX { .. }
            | Effect::UnlessPaysCost { .. }
            | Effect::UnlessSacrifices { .. }
            | Effect::MayOr { .. }
            | Effect::UnlessYou { .. }
            | Effect::Scry { .. }
            | Effect::Fateseal { .. }
            | Effect::RedistributeLife
            | Effect::Surveil { .. }
            | Effect::RemoveCounterChosen { .. }
            | Effect::RemoveCountersAmong { .. }
            | Effect::AddCounterChosen { .. }
            | Effect::AddOrRemoveEachKind { .. }
            | Effect::CopySpell
            | Effect::CopySpells { .. }
            | Effect::CopyForEachTarget { .. }
            | Effect::ChangeTarget { .. }
            | Effect::ChangeTargetToThis { .. }
            | Effect::ChangeTargetTo { .. }
            | Effect::NewTargets { .. }
            | Effect::Discard { .. }
            | Effect::DiscardAllButOne(..)
            | Effect::HandToLibrary { .. }
            | Effect::ShuffleIntoLibrary { .. }
            | Effect::CounterUnlessPays { .. }
            | Effect::Search { .. }
            | Effect::KeepMana(..)
            | Effect::SpendOnly { .. }
            | Effect::SpendRider { .. }
            | Effect::SacrificeChosen { .. }
            | Effect::SacrificeParts { .. }
            | Effect::SacrificeInOrder { .. }
            | Effect::ReturnChosen { .. }
            | Effect::ExileChosen { .. }
            | Effect::PlayerChooses { .. }
            | Effect::ChooseFor(..)
            | Effect::ChangeText { .. }
            | Effect::Balance(..)
            | Effect::PermanentPilesSacrifice { .. }
            | Effect::SacrificeAllBut { .. }
            | Effect::OpponentChoosesGraveyardRepeat { .. }
            | Effect::ThreePilesRandomSacrifice
            | Effect::LookPayLifeEach { .. }
            | Effect::RollAgain
            | Effect::ReshufflePermanents
            | Effect::PickTarget { .. }
            | Effect::AddCountersOneOf { .. }
            | Effect::CountersEachColor { .. }
            | Effect::AddCountersCapped { .. }
            | Effect::ExileFromHand { .. }
            | Effect::ExileFromGraveyardOrHand { .. }
            | Effect::DrawDiscardDrawn { .. }
            | Effect::DiscardRandom { .. }
            | Effect::DiscardChosen { .. }
            | Effect::BounceEachUnlessPays { .. }
            | Effect::Explore { .. }
            | Effect::Endure { .. }
            | Effect::PutFromHand { .. }
            | Effect::RevealHandOrTopPut { .. }
            | Effect::Dig { .. }
            | Effect::DigSplit { .. }
            | Effect::Piles { .. }
            | Effect::ManifestDread
            | Effect::DreadCardToHand
            | Effect::ManifestDreadTimes { .. }
            | Effect::ManifestDreadBy { .. }
            | Effect::Door { .. }
            | Effect::Champion(..)
            | Effect::Blight(..)
            | Effect::BlightBy { .. }
            | Effect::Connive { .. }
            | Effect::ConniveN { .. }
            | Effect::CastExiled(..)
            | Effect::CastCipherCopy
            | Effect::CastCopy { .. }
            | Effect::SuspendTick
            | Effect::Cascade
            | Effect::Ripple
            | Effect::Trickery(..)
            | Effect::Discover(..)
            | Effect::Exploit
            | Effect::CumulativeUpkeep(..)
            | Effect::CumulativeUpkeepCost(..)
            | Effect::CumulativeUpkeepDo(..)
            | Effect::Soulbond { .. }
            | Effect::TapOrUntap { .. }
            | Effect::OfChoice { .. }
            | Effect::ProtectionOfControllersChoice { .. }
            | Effect::ProtectionFromTypeOfChoice { .. }
            | Effect::Choose(..)
            | Effect::ChooseBy { .. }
            | Effect::ChooseKept(..)
            | Effect::FromOutside { .. }
            | Effect::WishCard { .. }
            | Effect::IfThisWay { .. }
            | Effect::IfExcessDamage(..)
            | Effect::FixAmount { .. }
            | Effect::ChooseExiledPlay { .. }
            | Effect::ChooseExiledCard { .. }
            | Effect::ChooseExiledThisWay { .. }
            | Effect::PickCards(..)
            | Effect::Forage
            | Effect::OneOf(..)
            | Effect::DiscardUnless { .. }
            | Effect::Vote { .. }
            | Effect::VoteReturn { .. }
            | Effect::PunishEach { .. }
            | Effect::DrawCastOne { .. }
            | Effect::CastAmong { .. }
            | Effect::CastFree { .. }
            | Effect::Hideaway { .. }
            | Effect::RevealPutCreature { .. }
            | Effect::ExilePile { .. }
            | Effect::ManifestOneOfTopTwo
            | Effect::ReturnFaceDownTurnUp { .. }
            | Effect::ReturnFaceDown { .. }
            | Effect::FlickerWith { .. }
            | Effect::CastParadigmCopy
            | Effect::EpicCopy => F::ASKS,
            // "If that creature would die this turn, exile it instead"
            // (Obliterating Bolt) may meet another replacement effect
            // as soon as it exists (CR 616.1; Rest in Peace).
            // Some also ask for a source or a permanent of the
            // controller's choice (CR 609.7a).
            Effect::CreateReplacement(..) => F::ASKS,
            // Orcish Librarian orders the rest; Deadbridge Chant's
            // card may enter the battlefield; Fiery Gambit asks
            // whether to flip again.
            Effect::LookExileRandom { .. }
            | Effect::FlipUntilLoseOrStop { .. }
            | Effect::ReorderGraveyard
            | Effect::SearchRandomOfDifferent { .. }
            | Effect::RevealRandomLandOrCast { .. }
            | Effect::RandomGraveyardCard => F::ASKS,
            // Which cards are exiled (CR 701.59a).
            Effect::CollectEvidence(..) => F::ASKS,
            // Which permanents and players get counters (CR 701.34a).
            Effect::Proliferate { .. } => F::ASKS,
            // A creature planeswalker's kind (Elspeth Conquers Death).
            Effect::AddCounterByType { .. } => F::ASKS,
            // What a creature entering attacking attacks (CR 508.4).
            Effect::CreatedAttack | Effect::EnteredAttack => F::ASKS,
            // "put your choice of a reach counter, ..." (Invoke the
            // Ancients).
            Effect::ChosenCounterKind { .. } => F::ASKS,
            // "You may exile a nonland card from their hand or the
            // chosen creature" (Cloak and Dagger, Entwined).
            Effect::ExileHandOrTarget { .. } => F::ASKS,
            // What is beheld or revealed (CR 701.69a).
            Effect::Behold(..) => F::ASKS,
            // Which Army, with several (CR 701.47a).
            Effect::Amass { .. } => F::ASKS,
            // Which Jace token, with several (CR 701.71a).
            Effect::EmpowerJace { .. } => F::ASKS,
            // The order the cards go back in.
            Effect::LookAtTop { reorder, .. } => F::ASKS.when(*reorder),
            // Which of the cards exiled with it (Muse Vessel).
            Effect::ChooseLinked(..) => F::ASKS,
            // Each clashing player puts their card on the top or
            // bottom (CR 701.23a).
            Effect::Clash { .. } => F::ASKS,
            // A Ring-bearer, a dungeon, or a room to choose.
            Effect::RingTempts | Effect::Venture { .. } => F::ASKS,
            // Which creature (tied for least toughness, or token) and
            // whether to take the counters.
            Effect::Bolster(..) | Effect::Populate | Effect::Fabricate { .. } => F::ASKS,
            // The card to discard (CR 701.70a).
            Effect::Recruit { .. } => F::ASKS,
            // What enters is not known until it resolves.
            Effect::GraveyardToBattlefield { .. }
            | Effect::CloakTop { .. }
            | Effect::Cloak { .. } => F::ASKS,
            // Nothing here. One that changes what a permanent already on the
            // battlefield is (`Transform`, `Flip`, `TurnFaceUp`,
            // `BecomeDayNight`) can make two legends of one name:
            // `GameState::legends_may_meet` looks at every face, so it needs
            // no fact.
            Effect::Pump { .. }
            | Effect::PumpVar { .. }
            | Effect::GainLife { .. }
            | Effect::LoseLife { .. }
            | Effect::LoseHalfLife { .. }
            | Effect::LoseGame { .. }
            | Effect::DealDamageDivided { .. }
            | Effect::DealDamageEvenly { .. }
            | Effect::DistributeCounters { .. }
            | Effect::DistributeOne(..)
            | Effect::DistributeFlush
            | Effect::RemoveAllCounters { .. }
            | Effect::KeywordCountersFrom { .. }
            | Effect::RandomCounterKind { .. }
            | Effect::TriggerAgainWhileTapped { .. }
            | Effect::Regenerate { .. }
            | Effect::DestroyNoRegen { .. }
            | Effect::Together(..)
            | Effect::Mill { .. }
            | Effect::ExileTop { .. }
            | Effect::CreateEmblem { .. }
            | Effect::BecomeDayNight { .. }
            | Effect::ExchangeHandGraveyard
            | Effect::ExchangeHandLibrary
            | Effect::PutInGraveyard { .. }
            | Effect::ExileLibrary { .. }
            | Effect::Strip { .. }
            | Effect::RevealHand { .. }
            | Effect::RevealRandom { .. }
            | Effect::ExileRandomFromHand { .. }
            | Effect::RollDie { .. }
            | Effect::FlipCoin { .. }
            | Effect::FlipCoins { .. }
            | Effect::FlipUntilLose
            | Effect::DestroyOnTails { .. }
            | Effect::ScrambleControl { .. }
            | Effect::IfRolledAtLeast(..)
            | Effect::SacrificeRandomUntilLand { .. }
            | Effect::FlipDamageUntilHeads { .. }
            | Effect::RevealRandomDiscardNonland { .. }
            | Effect::Transform { .. }
            | Effect::Flip { .. }
            | Effect::GraveyardToBottom { .. }
            | Effect::Fight { .. }
            | Effect::ToughnessEachOther { .. }
            | Effect::Bite { .. }
            | Effect::DamageFromEachToOwn { .. }
            | Effect::ExileAllGraveyards
            | Effect::BattlefieldAndGraveyards { .. }
            | Effect::SuspendSpell(..)
            | Effect::SuspendSelf(..)
            | Effect::SuspendCard { .. }
            | Effect::ExileGraveyard { .. }
            | Effect::CreateReplacementNext(..)
            | Effect::Rule(..)
            | Effect::ForEachMovedController { .. }
            | Effect::ForEachTargetController(..)
            | Effect::PlayerRule { .. }
            | Effect::CastBan { .. }
            | Effect::OneMoreSpell
            | Effect::Tap { .. }
            | Effect::NextSpellLess(..)
            | Effect::NextSpellFree(..)
            | Effect::SpellsFreeThisTurn(..)
            | Effect::OutsidePlayThisTurn
            | Effect::SpellsMoreThisTurn { .. }
            | Effect::NextSpellUncounterable
            | Effect::SpellGains { .. }
            | Effect::SpellBloodthirst { .. }
            | Effect::SpellEntersWith { .. }
            | Effect::SpellGainsForever(..)
            | Effect::SpellUncounterable
            | Effect::TargetUncounterable(..)
            | Effect::SpellsThisTurn { .. }
            | Effect::ExtraLandPlays(..)
            | Effect::FaceDownSpellsLess(..)
            | Effect::TurnFaceUp { .. }
            | Effect::TurnFaceDown { .. }
            | Effect::LookAtFaceDown { .. }
            | Effect::LookAtPlayer { .. }
            | Effect::BanChosenName { .. }
            | Effect::BanOwnerName { .. }
            | Effect::Untap { .. }
            | Effect::RemoveFromCombat { .. }
            | Effect::BecomeBlocked { .. }
            | Effect::Grant { .. }
            | Effect::GrantShared { .. }
            | Effect::GainControl { .. }
            | Effect::CreateToken { .. }
            | Effect::AtOnce(..)
            | Effect::OneByOne { .. }
            | Effect::Attach { .. }
            | Effect::Unattach { .. }
            | Effect::Animate { .. }
            | Effect::Assimilated { .. }
            | Effect::TypeChange { .. }
            | Effect::BecomeColor { .. }
            | Effect::BecomeLandType { .. }
            | Effect::BecomeChosen { .. }
            | Effect::ProtectionFromChosen { .. }
            | Effect::HexproofFromChosen { .. }
            | Effect::OpponentsCastFromHandOnly
            | Effect::CantAttackYouUntilYourNextTurn
            | Effect::AttackTaxUntilYourNextTurn(..)
            | Effect::ChooseBlocks { .. }
            | Effect::ChooseAttackers
            | Effect::ControlPlayer { .. }
            | Effect::RestartGame
            | Effect::CantAttackYouThisTurn { .. }
            | Effect::CantAttackThisTurn { .. }
            | Effect::CrossReveal { .. }
            | Effect::Pay { .. }
            | Effect::Reflexive(..)
            | Effect::ReflexiveTokens { .. }
            | Effect::OnExiledReturn(..)
            | Effect::SetBasePt { .. }
            | Effect::SetBasePtVar { .. }
            | Effect::SetBasePower { .. }
            | Effect::SetBaseToughness { .. }
            | Effect::LoseSubtype { .. }
            | Effect::Delayed { .. }
            | Effect::ExileHaunting
            | Effect::AddPoison { .. }
            | Effect::AddEnergy { .. }
            | Effect::PayEnergy(..)
            | Effect::PayEnergyCount(..)
            | Effect::PayAnyLife
            | Effect::BecomeStage { .. }
            | Effect::BecomeMonarch { .. }
            | Effect::TakeInitiative { .. }
            | Effect::IncreaseSpeed
            | Effect::Ascend
            | Effect::UntilYourNextTurn { .. }
            | Effect::Lasting { .. }
            | Effect::RepeatProcessAgain { .. }
            | Effect::Goad { .. }
            | Effect::AttackDemand { .. }
            | Effect::ExileOnLeave { .. }
            | Effect::ExileUntilTotal { .. }
            | Effect::PhaseOut { .. }
            | Effect::NoPhaseIn
            | Effect::ClearEcho
            | Effect::MayCastThisFromExile
            | Effect::WarpExile
            | Effect::TopToBottom { .. }
            | Effect::RevealTop { .. }
            | Effect::ExileUntilCard { .. }
            | Effect::MayPlayCard { .. }
            | Effect::RevealUntil { .. }
            | Effect::ShuffleLibrary { .. }
            | Effect::RevealCard
            | Effect::DrawReveal
            | Effect::Adapt(..)
            | Effect::DoublePt { .. }
            | Effect::DoubleCounters { .. }
            | Effect::DoubleLife { .. }
            | Effect::LifeBecomesHalfStarting { .. }
            | Effect::LifeBecomes { .. }
            | Effect::WinGame { .. }
            | Effect::NoMaxHandSize { .. }
            | Effect::NoMaxHandSizeWhileControlled
            | Effect::ReduceMaxHandSize { .. }
            | Effect::Firebend(..)
            | Effect::KeepRedManaThisTurn
            | Effect::Waterbend(..)
            | Effect::Earthbend { .. }
            | Effect::GraveyardToHand { .. }
            | Effect::Airbend { .. }
            | Effect::TokenPtX(..)
            | Effect::TokenPt { .. }
            | Effect::ExchangeControl { .. }
            | Effect::ExchangeLife { .. }
            | Effect::ExchangeLifePt { .. }
            | Effect::ExchangeLifeBetween { .. }
            | Effect::Harness
            | Effect::EndTurn
            | Effect::Incubate { .. }
            | Effect::BecomeRenowned
            | Effect::EntersWith { .. }
            | Effect::Exert
            | Effect::BecomeSaddledTarget { .. }
            | Effect::BecomePrepared { .. }
            | Effect::BecomePlotted { .. }
            | Effect::PlotOnResolve { .. }
            | Effect::ExileOnResolve { .. }
            | Effect::ExileWithCounter { .. }
            | Effect::Monstrosity(..)
            | Effect::MoveSourceCounters { .. }
            | Effect::Manifest
            | Effect::ManifestTop(..)
            | Effect::PlayOneExiledWith
            | Effect::BecomeAura
            | Effect::BecomeLicid { .. }
            | Effect::ReduceSpeed { .. }
            | Effect::GaveGift
            | Effect::GrantAbility { .. }
            | Effect::Modes(..)
            | Effect::SwitchPt { .. }
            | Effect::CantBeTargeted { .. }
            | Effect::GrantFlashback { .. }
            | Effect::GrantGraveyardCast(..)
            | Effect::GrantGraveyardPlay(..)
            | Effect::GrantFlashbackAll(..)
            | Effect::GraveCastTurn { .. }
            | Effect::TopPermission(..)
            | Effect::LoyaltyAnyTime(..)
            | Effect::LoyaltyTwice(..)
            | Effect::LoyaltyAgain
            | Effect::CreatureTypes { .. }
            | Effect::LoseLandTypes { .. }
            | Effect::SkipNext { .. }
            | Effect::SkipNextUntap { .. }
            | Effect::ExtraTurns { .. }
            | Effect::AdditionalPhases { .. }
            | Effect::ExtraSteps { .. }
            | Effect::AddedCombatAttackers(..)
            | Effect::CantBeRegenerated { .. }
            | Effect::DamageUnpreventable
            | Effect::ExcessToController
            | Effect::AssignsNoCombatDamage { .. }
            | Effect::BlocksIfAble { .. }
            | Effect::CantBlockThis { .. }
            | Effect::DiscardAll { .. }
            | Effect::CreatedBlock { .. }
            | Effect::EnteredBlock { .. }
            | Effect::CreatedAttackOpponent
            | Effect::EnteredAttackOpponent
            | Effect::BecomeSaddled => F::NONE,
        }
    }

    /// Whether applying this effect may ask its controller (or another
    /// player) a question in the middle of resolution.
    pub fn asks(&self) -> bool {
        self.facts().has(EffectFacts::ASKS)
    }

    /// Whether this effect adds mana (CR 106.4), in either branch of an
    /// "instead" ("Add {C}. If you control an Urza's Mine and an Urza's
    /// Power-Plant, add {C}{C} instead.").
    ///
    /// It looks inside four holders only, not all of them
    /// ([`Effect::with_nested`]): an ability is a mana ability by this
    /// (CR 605.1a), and then resolves without the stack and may be
    /// activated by payment, which read its mana from the same four
    /// (`effect_kinds` and `mana_made_into` in `engine/ability_mana.rs`).
    /// Mana under "you may" or a condition makes the ability an ordinary
    /// one, as it always has; widening this changes which abilities use
    /// the stack. `antikythera-dsl`'s `tests/static_analysis.rs` lists
    /// the abilities in the corpus this leaves out.
    pub fn adds_mana(&self) -> bool {
        match self {
            Effect::Instead { base, alt, .. } => base.iter().chain(alt).any(Effect::adds_mana),
            Effect::SpendOnly { effects, .. } | Effect::SpendRider { effects, .. } => {
                effects.iter().any(Effect::adds_mana)
            }
            // "Choose a player. That player adds {G}{G}{G}." (Valleymaker):
            // mana for another player is still a mana ability (CR 605.1a).
            Effect::PlayerDoes { effects, .. } => effects.iter().any(Effect::adds_mana),
            // Not a default: `facts` names every effect.
            _ => self.facts().has(EffectFacts::ADDS_MANA),
        }
    }

    /// Whether this effect, or one that happens with it, moves a card to
    /// or from a library: an activated ability that does isn't a mana
    /// ability (CR 605.1a). Asked only of abilities that add mana, so it
    /// names the plain ways only; `antikythera-dsl`'s
    /// `tests/static_analysis.rs` lists the abilities in the corpus this
    /// leaves off the mana abilities.
    pub fn moves_library_card(&self) -> bool {
        match self {
            Effect::DrawCards { .. }
            | Effect::DrawDiscardDrawn { .. }
            | Effect::DrawReveal
            | Effect::Mill { .. }
            | Effect::ExileTop { .. }
            | Effect::Surveil { .. }
            | Effect::Search { .. }
            | Effect::SearchForEachMoved { .. }
            | Effect::PutInLibrary { .. }
            | Effect::ShuffleIntoLibrary { .. }
            | Effect::Explore { .. }
            | Effect::Dig { .. }
            | Effect::ExilePlayable { .. }
            | Effect::RevealUntil { .. }
            | Effect::Connive { .. }
            | Effect::Discover(..)
            | Effect::Manifest
            | Effect::ManifestTop(..)
            | Effect::ManifestDread => true,
            // What the mana's spending does comes later, from a triggered
            // ability of its own (Gilanra, Caller of Wirewood).
            Effect::SpendRider { .. } => false,
            _ => {
                let mut moves = false;
                self.held(&mut |held, list| {
                    moves |=
                        held == super::Held::With && list.iter().any(Effect::moves_library_card);
                });
                moves
            }
        }
    }

    /// Whether this effect acts on or through `Recipient::Granter` (or
    /// its controller).
    pub fn names_granter(&self) -> bool {
        self.facts().has(EffectFacts::NAMES_GRANTER)
    }

    /// Whether this effect names the objects of its batched trigger's
    /// batch (`Recipient::BatchKept`): the trigger then keeps them.
    pub fn names_batch(&self) -> bool {
        self.facts().has(EffectFacts::NAMES_BATCH)
    }
}

impl AbilityDef {
    /// The facts of every effect that happens as this ability resolves
    /// ([`AbilityDef::all_effects`]), together.
    pub fn facts(&self) -> EffectFacts {
        self.all_effects()
            .iter()
            .fold(EffectFacts::NONE, |all, e| all | e.facts())
    }

    /// Whether this ability names the Aura or Equipment that grants it
    /// (`Recipient::Granter`, `SacCost::Granter`): each grant of it is
    /// then its own ability, carrying its granter.
    pub fn names_granter(&self) -> bool {
        self.sacrifices_granter() || self.facts().has(EffectFacts::NAMES_GRANTER)
    }

    /// "Sacrifice [the granting Equipment]:" as its cost.
    fn sacrifices_granter(&self) -> bool {
        matches!(self, AbilityDef::Activated(a) if a.cost.sacrifice == Some(SacCost::Granter)
                || matches!(a.cost.part, Some((crate::card::CostPart::AimCounters, _))))
    }
}

/// What `CardPool` keeps for each registered ability, beside the ability.
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
#[allow(clippy::struct_excessive_bools)] // one per stored fact
pub(super) struct AbilityFacts {
    /// `CardPool::ability_asks`.
    pub asks: bool,
    /// `CardPool::static_layers`.
    pub static_layers: u16,
    /// `CardPool::ability_enters`.
    pub enters: bool,
    /// `CardPool::ability_names_granter`.
    pub names_granter: bool,
    /// `CardPool::ability_keeps_batch`.
    pub keeps_batch: bool,
}

impl CardPool {
    /// What is kept for ability `a` (`AbilityFacts`): its effects' facts,
    /// and what the definitions and abilities already in the pool add.
    pub(super) fn ability_facts(&self, a: &AbilityDef) -> AbilityFacts {
        let effects = a.all_effects();
        let facts = effects
            .iter()
            .fold(EffectFacts::NONE, |all, e| all | e.facts());
        AbilityFacts {
            // A token that chooses as it enters ("create a 1/1 red and
            // green Dragon creature token with flying and devour 2",
            // Dragon Broodmother, CR 702.82a) asks as the ability
            // resolves.
            asks: facts.has(EffectFacts::ASKS)
                || effects.iter().any(|e| {
                    matches!(e, Effect::CreateToken { token, .. } if self
                        .defs
                        .get(token.0 as usize)
                        .is_some_and(|d| d.flags().has_enters_choice()))
                }),
            static_layers: match a {
                // Graveyard cards only: nothing on the battlefield.
                AbilityDef::Static(sa)
                    if sa
                        .parts
                        .iter()
                        .any(|p| matches!(p, Modification::GraveyardOnly)) =>
                {
                    0
                }
                AbilityDef::Static(sa) => sa.parts.iter().fold(0, |m, p| m | p.layer().bit()),
                AbilityDef::ManaForLife(_) => crate::card::Layer::FOR_LIFE,
                _ => 0,
            },
            // What a token is is known; what returns from exile or is
            // copied is not (`EffectFacts::ENTERS_UNKNOWN`). A legendary
            // token can meet its namesake (CR 704.5j).
            enters: facts.has(EffectFacts::ENTERS_UNKNOWN)
                || effects.iter().any(|e| {
                    matches!(e, Effect::CreateToken { token, .. } if self
                        .defs
                        .get(token.0 as usize)
                        .is_none_or(|d| d.modifies_entering() || d.is_legendary()))
                }),
            // "When you do, Hankyu deals ...": a reflexive ability naming
            // the granter makes the ability that creates it name it too,
            // so each grant carries its granter to it.
            names_granter: a.sacrifices_granter()
                || facts.has(EffectFacts::NAMES_GRANTER)
                || effects.iter().any(|e| {
                    matches!(e, Effect::Reflexive(r) | Effect::ReflexiveTokens { ability: r, .. }
                        if self.names_granter.get(r.0 as usize).copied().unwrap_or(false))
                }),
            keeps_batch: facts.has(EffectFacts::NAMES_BATCH),
        }
    }

    /// Whether a static ability among `abilities` grants something that
    /// could be a triggered ability (`DefFlags::TRIGGER_GRANTS`): any
    /// granted ability but an activated or plain mana ability (a granted
    /// static could grant one in turn), or a keyword that triggers, as
    /// `DefFlags::GRANTS` counts them.
    fn grants_triggers(&self, abilities: &[AbilityDef]) -> bool {
        abilities.iter().any(|a| {
            matches!(a, AbilityDef::Static(s) if s.parts.iter().any(|m| match m {
                // Not registered yet: counted, to be safe.
                Modification::AddAbility(id) => !matches!(
                    self.abilities.get(id.0 as usize),
                    Some(
                        AbilityDef::Activated(_)
                            | AbilityDef::TapForMana(_)
                            | AbilityDef::SacForMana(_)
                    )
                ),
                Modification::AddActivatedOf(f) => matches!(**f, CountExpr::LastChosen),
                Modification::AddKeywords(ks) => [
                    Keyword::Prowess,
                    Keyword::Exalted,
                    Keyword::Persist,
                    Keyword::Undying,
                    Keyword::Flanking,
                    Keyword::Exploit,
                    Keyword::Decayed,
                ]
                .into_iter()
                .any(|k| ks.contains(k))
                    || ks.intersects(KeywordSet::TRIGGERED),
                _ => false,
            }))
        })
    }

    /// Whether these abilities ask about the mana spent to cast the spell
    /// that triggered them.
    fn watches_spent(&self, abilities: &[AbilityDef]) -> bool {
        let that = |i: u16| {
            matches!(
                self.condition(i),
                StaticCondition::ManaSpent { that: true, .. }
                    | StaticCondition::ThatNoneSpent { .. }
            )
        };
        abilities.iter().any(|a| {
            // "Counter target spell if no mana was spent to cast it."
            // (Nix): the target spell's.
            if let AbilityDef::Spell { effects, .. } = a {
                return effects
                    .iter()
                    .any(|e| matches!(e, Effect::IfCondition(i, _) if that(*i)));
            }
            // "Nontoken creatures you control enter as a copy of enchanted
            // creature." (Infinite Reflection), which may ask about the
            // mana spent to cast the entering one (Verazol).
            if let AbilityDef::Replacement(r) = a {
                return r.replacement == Replacement::EnterAsCopy { attached: true };
            }
            let AbilityDef::Triggered(t) = a else {
                return false;
            };
            matches!(t.condition, Some(Condition::Static(i)) if that(i))
                || t.condition == Some(Condition::Increments)
                || t.condition == Some(Condition::SpentOverPower)
                // "if none of them were cast or no mana was spent to cast
                // them" (Satoru, the Infiltrator): the other creatures'.
                || (matches!(t.trigger, TriggerSpec::EntersBatch(_))
                    && matches!(t.condition, Some(Condition::Static(i))
                        if *self.condition(i) == StaticCondition::NoManaSpent))
                || a.all_effects().iter().any(|e| {
                    matches!(
                        e,
                        Effect::IfCondition(i, _)
                            | Effect::Instead {
                                cond: EffectCond::Static(i),
                                ..
                            } if that(*i)
                    )
                })
        })
    }

    /// What `def`'s text asks about the mana spent to cast it (see
    /// `SpentUse`): its intervening "if"s, its "If {B} was spent ..."
    /// sentences, and its converge and Treasure counts.
    #[allow(clippy::too_many_lines)] // one arm per kind of spent mana read
    fn spent_use(&self, def: &CardDef) -> SpentUse {
        fn want(out: &mut SpentUse, c: &StaticCondition) {
            // "If {U}{B} was spent to cast this spell" (the Mythos cycle).
            if let StaticCondition::And(a, b) = c {
                want(out, a);
                want(out, b);
            }
            // "unless two or more colors of mana were spent" (Steel
            // Exemplar): read, but not wanted (the player prefers the
            // counters).
            if let StaticCondition::Not(a) = c
                && matches!(**a, StaticCondition::ManaSpent { that: false, .. })
            {
                out.record = true;
            }
            if *c == StaticCondition::NoManaSpent {
                out.record = true;
            }
            if let StaticCondition::ManaSpent {
                kind,
                at_least,
                that: false,
            } = *c
            {
                out.record = true;
                match kind {
                    SpentKind::Color(col) => {
                        let w = &mut out.colors[col as usize];
                        *w = (*w).max(at_least);
                    }
                    SpentKind::Treasure => out.treasure = out.treasure.max(1),
                    SpentKind::Snow => out.snow = true,
                    // As many colors as the payment can include.
                    SpentKind::Colors => out.converge = true,
                    SpentKind::Total
                    | SpentKind::Colorless
                    | SpentKind::SameColor
                    | SpentKind::Creature
                    | SpentKind::SnowOfItsColors => {}
                }
            }
        }
        let mut out = SpentUse::default();
        let mut converge = false;
        for a in &def.abilities {
            // A Clone may enter as a copy of a permanent that asks ("enters
            // with a +1/+1 counter on it for each mana spent to cast it",
            // Verazol): the mana spent on the Clone counts (its ruling).
            if let AbilityDef::EntersAsCopy(..) = a {
                out.record = true;
            }
            if let AbilityDef::Triggered(t) = a
                && let Some(Condition::Static(i)) = t.condition
            {
                want(&mut out, self.condition(i));
            }
            // Adamant: "If at least three white mana was spent to cast this
            // spell, this creature enters with a +1/+1 counter on it."
            if let AbilityDef::Replacement(ReplacementAbility {
                replacement: Replacement::EnterWithCountersIf { cond, .. },
                ..
            }) = a
            {
                want(&mut out, self.condition(*cond));
            }
            for e in a.all_effects() {
                match e {
                    Effect::IfCondition(i, _)
                    | Effect::Instead {
                        cond: EffectCond::Static(i),
                        ..
                    } => want(&mut out, self.condition(*i)),
                    // Converge in a target check: "if its mana value is
                    // less than or equal to the number of colors ...".
                    Effect::IfTarget { filter, .. } if filter.status.spent_colors => {
                        converge = true;
                    }
                    _ => {}
                }
            }
            // Converge in a target: "target nonland permanent ... with mana
            // value less than or equal to the number of colors ...".
            if a.targets().iter().any(|t| {
                matches!(self.base_spec(*t), TargetSpec::Filtered(f)
                    if self.filter(f).status.spent_colors)
            }) {
                converge = true;
            }
        }
        if converge {
            out.record = true;
            out.converge = true;
        }
        for c in &def.counts {
            // "two +1/+1 counters on it for each color of mana spent".
            let c = match c {
                CountExpr::Times(_, inner) => &**inner,
                c => c,
            };
            match c {
                CountExpr::SpentColors => {
                    out.record = true;
                    out.converge = true;
                }
                CountExpr::SpentTreasure => {
                    out.record = true;
                    out.treasure = u8::MAX;
                }
                CountExpr::SpentCave => {
                    out.record = true;
                    out.cave = true;
                }
                CountExpr::SpentSnow => {
                    out.record = true;
                    out.snow = true;
                }
                CountExpr::SpentTotal => out.record = true,
                // "for each {U}{U} spent": as much of that color as the
                // payment can include.
                CountExpr::SpentPairs(col) => {
                    out.record = true;
                    out.colors[*col as usize] = u8::MAX;
                }
                _ => {}
            }
        }
        out
    }
}

impl DefFlags {
    /// Flags describing a list of abilities (and trigger keywords).
    #[allow(clippy::too_many_lines)] // one flag per hot-path fact
    fn of(abilities: &[AbilityDef], keywords: KeywordSet) -> DefFlags {
        let mut flags = DefFlags::default();
        flags.set(
            DefFlags::TRIGGERS,
            keywords.intersects(KeywordSet::TRIGGERED)
                || abilities
                    .iter()
                    .any(|a| matches!(a, AbilityDef::Triggered(t) if t.works_on_battlefield())),
        );
        flags.set(
            DefFlags::GRAVEYARD_TRIGGER,
            abilities
                .iter()
                .any(|a| matches!(a, AbilityDef::Triggered(t) if t.from_graveyard)),
        );
        flags.set(
            DefFlags::REPLACEMENTS,
            abilities.iter().any(
                |a| matches!(a, AbilityDef::Replacement(r) if !matches!(r.replaces, Replaces::Enters)),
            ),
        );
        flags.set(
            DefFlags::MODIFIES_ENTERING,
            abilities.iter().any(|a| {
                matches!(a, AbilityDef::Replacement(r)
                    if matches!(r.replaces, Replaces::Enters) || r.replaces.counters_on_this())
            }),
        );
        flags.set(
            DefFlags::ACTIVATED,
            abilities
                .iter()
                .any(|a| matches!(a, AbilityDef::Activated(_)) || a.self_grant().is_some()),
        );
        flags.set(
            DefFlags::CONTROL_STATIC,
            abilities.iter().any(
                |a| matches!(a, AbilityDef::Static(s) if s.parts.contains(&Modification::Control)),
            ),
        );
        flags.set(
            DefFlags::CDA,
            abilities.iter().any(
                |a| matches!(a, AbilityDef::Static(s) if s.parts.iter().any(Modification::is_cda)),
            ),
        );
        flags.set(
            DefFlags::LIFE_CDA,
            abilities.iter().any(|a| {
                matches!(a, AbilityDef::Static(s) if s.parts.iter().any(|p| matches!(
                    p,
                    Modification::CdaPt { count, .. }
                        | Modification::ModifyPtPer { count, .. } if count.reads_life()
                )) || s.parts.contains(&Modification::LastExiledPt)
                    || s.condition.as_ref().is_some_and(StaticCondition::reads_life))
            }),
        );
        flags.set(
            DefFlags::GRANTS,
            // A keyword with a triggered ability ("Equipped creature has
            // prowess") grants that ability too.
            abilities.iter().any(|a| {
                matches!(a, AbilityDef::ManaForLife(_))
                    || matches!(a, AbilityDef::Static(s) if s.parts.iter().any(|m| match m {
                        Modification::AddAbility(_)
                        | Modification::AddActivatedOf(_)
                        | Modification::AddActivatedKindOf(..) => true,
                        Modification::AddKeywords(ks) => [
                            Keyword::Prowess,
                            Keyword::Exalted,
                            Keyword::Persist,
                            Keyword::Undying,
                            Keyword::Flanking,
                            Keyword::Exploit,
                            Keyword::Decayed,
                        ]
                        .into_iter()
                        .any(|k| ks.contains(k))
                            || ks.intersects(KeywordSet::TRIGGERED),
                        _ => false,
                    }))
            }),
        );
        flags.set(
            DefFlags::TOKEN_COPIES,
            abilities.iter().any(|a| {
                matches!(
                    a,
                    AbilityDef::Replacement(ReplacementAbility {
                        replacement: Replacement::CopiesOfAttached { .. },
                        ..
                    })
                )
            }),
        );
        flags.set(
            DefFlags::MELDS,
            abilities.iter().any(|a| {
                a.all_effects()
                    .iter()
                    .any(|e| matches!(e, Effect::Meld { .. }))
            }),
        );
        flags.set(
            DefFlags::ZONE_TYPES,
            abilities.iter().any(|a| {
                matches!(a, AbilityDef::Static(s)
                    if s.parts.iter().any(|m| matches!(m, Modification::OffBattlefieldToo | Modification::GraveyardOnly | Modification::EveryZoneToo)))
            }),
        );
        flags.set(
            DefFlags::TYPE_STATICS,
            abilities.iter().any(|a| {
                matches!(a, AbilityDef::Static(s)
                    if s.parts.iter().any(|m| matches!(m.layer(), Layer::L4Type | Layer::L5Color)))
            }),
        );
        flags.set(
            DefFlags::RENAMES,
            abilities.iter().any(|a| {
                matches!(a, AbilityDef::Static(s) if s.parts.iter().any(|m| matches!(m,
                    Modification::SetName(_)
                        | Modification::AddSupertype(Supertype::Legendary)
                        // "Aeve isn't legendary if it's a token."
                        | Modification::RemoveSupertype(Supertype::Legendary))))
            }),
        );
        flags.set(
            DefFlags::STATE_TRIGGER,
            abilities.iter().any(
                |a| matches!(a, AbilityDef::Triggered(t) if matches!(t.trigger, TriggerSpec::State(_))),
            ),
        );
        flags.set(
            DefFlags::ATTACK_RULE,
            abilities.iter().any(|a| {
                matches!(
                    a,
                    AbilityDef::AttackUnless { .. }
                        | AbilityDef::CombatTax(_)
                        | AbilityDef::AttackCost(_)
                        | AbilityDef::AttackRequirement(_)
                )
            }),
        );
        flags.set(
            DefFlags::TAP_STATIC,
            abilities.iter().any(|a| {
                matches!(a, AbilityDef::Static(s) if matches!(&s.condition,
                Some(StaticCondition::YouControlNone(f)
                    | StaticCondition::SourceIs(f)
                    | StaticCondition::AttachedIs(f)
                    | StaticCondition::DefenderControls { filter: f, .. }) if f.tapped.is_some())
                // "Other tapped creatures you control have
                // deathtouch" (Saryth, the Viper's Fang): whom the
                // static affects changes as permanents tap.
                || s.affected.tapped.is_some()
                // "+1/+1 for each untapped permanent your opponents
                // control" (Copperhoof Vorrac).
                || s.parts.iter().any(|p| matches!(
                    p,
                    Modification::CdaPt { count, .. }
                        | Modification::ModifyPtPer { count, .. } if count.reads_tapped()
                )))
            }),
        );
        flags.set(
            DefFlags::COST_CHANGE,
            abilities
                .iter()
                .any(|a| matches!(a, AbilityDef::CostChange(_))),
        );
        flags.set(
            DefFlags::FOREIGN_ACTIVATED,
            abilities
                .iter()
                .any(|a| matches!(a, AbilityDef::Activated(ab) if ab.activators.is_some())),
        );
        flags.set(
            DefFlags::TOP_PLAY,
            abilities.iter().any(|a| {
                matches!(
                    a,
                    AbilityDef::PlayFromTop { .. }
                        | AbilityDef::TopRevealed { .. }
                        | AbilityDef::MayLook { top: true, .. }
                )
            }),
        );
        flags.set(
            DefFlags::COUNTER_PLAY,
            abilities.iter().any(
                |a| matches!(a, AbilityDef::PlayExiled { more, .. } if more.counter.is_some()),
            ),
        );
        flags.set(
            DefFlags::EXILE_STATIC,
            abilities.iter().any(|a| {
                matches!(a, AbilityDef::Static(sa)
                    if sa.condition.as_ref().is_some_and(StaticCondition::reads_exile)
                        || sa.parts.iter().any(|m| matches!(m,
                            Modification::CdaPt { count, .. }
                                | Modification::ModifyPtPer { count, .. } if count.reads_exile())
                            || matches!(m, Modification::AddActivatedOf(c) if c.reads_exile())
                            || matches!(m, Modification::ExiledKeywords(_)
                                | Modification::ExiledCreatureKeywords(_)
                                | Modification::LastExiledTypes(_)
                                | Modification::LastExiledPt
                                | Modification::ProtectionFromExiledTypes(_))))
            }),
        );
        flags.set(
            DefFlags::LIBRARY_STATIC,
            abilities.iter().any(|a| {
                matches!(a, AbilityDef::Static(sa)
                    if sa.condition.as_ref().is_some_and(StaticCondition::reads_library))
            }),
        );
        flags.set(
            DefFlags::TOP_STATIC,
            abilities.iter().any(|a| {
                matches!(a, AbilityDef::Static(sa)
                    if matches!(sa.condition, Some(StaticCondition::TopCard(_) | StaticCondition::UnspentMana(_)))
                        || sa.parts.iter().any(|m| matches!(m,
                            Modification::AddActivatedOf(f) if matches!(**f, CountExpr::LibraryTop)))
                        // "for each unspent green mana you have".
                        || sa.parts.iter().any(|m| matches!(m,
                            Modification::CdaPt { count, .. }
                                | Modification::ModifyPtPer { count, .. }
                                if matches!(count, CountExpr::UnspentMana(_)))))
            }),
        );
        // Two "enters" replacements of its own whose order matters: its
        // controller chooses the order as it enters (CR 616.1), with no
        // other replacement in play (`replace::commute` skips the rest).
        let enters: Vec<&Replacement> = abilities
            .iter()
            .filter_map(|a| match a {
                AbilityDef::Replacement(r) if matches!(r.replaces, Replaces::Enters) => {
                    Some(&r.replacement)
                }
                _ => None,
            })
            .collect();
        let orders_own_enters = enters.len() >= 2
            && enters.iter().any(|r| {
                !matches!(
                    r,
                    Replacement::EnterTapped
                        | Replacement::EnterTappedUnless(_)
                        | Replacement::EnterPrepared
                        | Replacement::EnterWithCounters { .. }
                        | Replacement::EnterWithCountersAndType { .. }
                        | Replacement::EnterWithCountersIf { .. }
                        | Replacement::EnterWithCountersMay { .. }
                )
            });
        // Cipher asks whether to encode as the spell resolves (CR 702.99a).
        flags.set(
            DefFlags::MID_CHOICE,
            orders_own_enters
                || keywords.contains(Keyword::Cipher)
                || abilities.iter().any(|a| {
                    matches!(
                        a,
                        AbilityDef::EntersAsCopy(..) | AbilityDef::AsEntersChoose(_)
                    ) || a.enters_may()
                        || a.facts().has(EffectFacts::ASKS)
                }),
        );
        flags.set(
            DefFlags::MANA_ABILITY,
            abilities
                .iter()
                .any(|a| matches!(a, AbilityDef::Activated(ab) if ab.is_mana_ability())),
        );
        // A "whenever you tap this creature for mana" trigger counts too:
        // tapping for mana is reported (`Event::TappedForMana`) only while
        // a permanent with either is on the battlefield. So does "whenever
        // you activate an ability of a creature" (`PaidByManaAbility`).
        flags.set(
            DefFlags::MANA_TRIGGER,
            abilities.iter().any(|a| {
                matches!(a, AbilityDef::ManaTrigger { .. })
                    || matches!(a, AbilityDef::Triggered(t) if t.trigger.sees_mana_abilities())
                    || matches!(
                        a,
                        AbilityDef::Replacement(r)
                            if matches!(r.replaces, Replaces::TappedForMana { .. })
                    )
            }),
        );
        flags.set(
            DefFlags::RESTRICTED_MANA,
            abilities.iter().any(|a| match a {
                AbilityDef::RestrictedMana { .. } => true,
                AbilityDef::Activated(ab) => ab.plain_tap_restricted().is_some(),
                _ => false,
            }),
        );
        flags.set(
            DefFlags::ENTERS_CHOICE,
            abilities.iter().any(|a| {
                matches!(
                    a,
                    AbilityDef::AsEntersChoose(_) | AbilityDef::EntersAsCopy(..)
                ) || a.enters_may()
            }),
        );
        flags.set(
            DefFlags::VALIANT,
            abilities
                .iter()
                .any(|a| matches!(a, AbilityDef::Triggered(t) if t.trigger.is_valiant())),
        );
        flags.set(
            DefFlags::NO_COUNTERS,
            keywords.contains(Keyword::CantHaveCounters)
                || abilities.iter().any(|a| {
                    matches!(a, AbilityDef::Static(s) if s.parts.iter().any(|m| matches!(
                        m,
                        Modification::AddKeywords(ks) if ks.contains(Keyword::CantHaveCounters)
                    )))
                }),
        );
        flags.set(
            DefFlags::PLAYER_TARGETED,
            abilities.iter().any(|a| {
                matches!(a, AbilityDef::Triggered(t) if matches!(
                    t.trigger,
                    TriggerSpec::TargetedByYourAbility
                        | TriggerSpec::YouOrYoursTargeted { .. }
                        | TriggerSpec::YouTargeted { .. }
                ))
            }),
        );
        flags.set(
            DefFlags::OBJECT_FIRSTS,
            abilities.iter().any(|a| {
                matches!(
                    a,
                    AbilityDef::Triggered(TriggeredAbility {
                        condition: Some(Condition::FirstTime { .. }),
                        ..
                    })
                )
            }),
        );
        flags
    }
}

/// What `CardPool::add` works out about a definition from its own text
/// and stores on it.
#[derive(Clone, Eq, PartialEq, Debug)]
#[allow(clippy::struct_excessive_bools)] // one per stored fact
pub(super) struct DefFacts {
    pub flags: DefFlags,
    pub except_flags: DefFlags,
    pub watch_mask: u32,
    pub except_watch_mask: u32,
    pub combat_static: bool,
    pub hand_static: bool,
    pub any_static: bool,
    pub step_static: bool,
    pub history_static: bool,
    pub spent: SpentUse,
    pub final_chapter: u8,
    pub grants_player_static: bool,
    pub exile_works: bool,
    pub graveyard_statics: bool,
    pub other_casts: bool,
    pub pick_cost: bool,
    pub grave_order: Option<u32>,
    pub may_reveal_draw: bool,
    pub targeted_life: bool,
}

impl DefFacts {
    /// The facts `def` has stored.
    fn stored(def: &CardDef) -> DefFacts {
        DefFacts {
            flags: def.flags,
            except_flags: def.except_flags,
            watch_mask: def.watch_mask,
            except_watch_mask: def.except_watch_mask,
            combat_static: def.combat_static,
            hand_static: def.hand_static,
            any_static: def.any_static,
            step_static: def.step_static,
            history_static: def.history_static,
            spent: def.spent,
            final_chapter: def.final_chapter,
            grants_player_static: def.grants_player_static,
            exile_works: def.exile_works,
            graveyard_statics: def.graveyard_statics,
            other_casts: def.other_casts,
            pick_cost: def.pick_cost,
            grave_order: def.grave_order,
            may_reveal_draw: def.may_reveal_draw,
            targeted_life: def.targeted_life,
        }
    }

    /// Stores these on `def`.
    pub(super) fn store(self, def: &mut CardDef) {
        def.flags = self.flags;
        def.except_flags = self.except_flags;
        def.watch_mask = self.watch_mask;
        def.except_watch_mask = self.except_watch_mask;
        def.combat_static = self.combat_static;
        def.hand_static = self.hand_static;
        def.any_static = self.any_static;
        def.step_static = self.step_static;
        def.history_static = self.history_static;
        def.spent = self.spent;
        def.final_chapter = self.final_chapter;
        def.grants_player_static = self.grants_player_static;
        def.exile_works = self.exile_works;
        def.graveyard_statics = self.graveyard_statics;
        def.other_casts = self.other_casts;
        def.pick_cost = self.pick_cost;
        def.grave_order = self.grave_order;
        def.may_reveal_draw = self.may_reveal_draw;
        def.targeted_life = self.targeted_life;
    }
}

impl CardPool {
    /// What `add` stores on `def` (`DefFacts`). It reads `def`'s text and
    /// faces, and the abilities and conditions `def` names, which are
    /// registered before it; nothing it returns is read here.
    #[allow(clippy::too_many_lines)] // one fact after another
    pub(super) fn def_facts(&self, def: &CardDef) -> DefFacts {
        let mut except_flags = DefFlags::default();
        if let Some(x) = def.copy_except.as_ref() {
            except_flags = DefFlags::of(&x.abilities, x.keywords);
            let triggers = except_flags.grants_abilities() && self.grants_triggers(&x.abilities);
            except_flags.set(DefFlags::TRIGGER_GRANTS, triggers);
            // "except it has 'This Equipment's equip abilities cost {2}
            // less to activate.'" (Firion, Wild Rose Warrior): counted
            // among the player statics.
            let player_static = x
                .abilities
                .iter()
                .any(|a| matches!(a, AbilityDef::PlayerStatic { .. }));
            except_flags.set(DefFlags::PLAYER_STATIC, player_static);
        }
        let mask = |abilities: &[AbilityDef]| {
            abilities.iter().fold(0u32, |m, a| match a {
                AbilityDef::Triggered(t) => m | t.trigger.watch_mask(),
                _ => m,
            })
        };
        let watch_mask = mask(&def.abilities)
            | def.keywords.iter().fold(0u32, |m, k| {
                m | self
                    .keyword_trigger(k)
                    .map_or(0, |id| match self.ability(id) {
                        AbilityDef::Triggered(t) => t.trigger.watch_mask(),
                        _ => 0,
                    })
            });
        let except_watch_mask = def.copy_except.as_ref().map_or(0, |x| mask(&x.abilities));
        let combat_static = def.abilities.iter().any(|a| {
            matches!(a, AbilityDef::Static(sa) if sa.affected.attacking
            || sa.affected.status.attacking_opponent
            || sa.affected.status.attacking_you_player
            || sa.affected.status.attacking_enchanted_player
            || sa.affected.blocking
            || sa.affected.combat_with.is_some()
            // "for each point of bushido it has", bushido X among it
            // (Fumiko the Lowblood: the number of attacking creatures).
            || sa.parts.iter().any(|m| matches!(m, Modification::ModifyPtPer {
                count: CountExpr::ItsBushido,
                ..
            }))
            // "+1/+0 for each time it has attacked this turn" (Moraug).
            || sa.parts.iter().any(|m| matches!(
                m,
                Modification::ModifyPtPer { count: crate::card::CountExpr::ItsAttacks, .. }
            ))
            || matches!(sa.condition, Some(
                StaticCondition::SourceAttacking
                    | StaticCondition::SourceNotInCombat
                    | StaticCondition::SourceAttackedBattle
                    | StaticCondition::SourceAttackingAlone
                    | StaticCondition::SourceAttackedOrBlocked
                    | StaticCondition::SourceBlocked
                    | StaticCondition::SourceBeingBlocked
                    | StaticCondition::DefenderControls { .. }
                    | StaticCondition::DefenderRad
                    | StaticCondition::AttachedInCombatWith(_)
            ))
            // "As long as enchanted creature is attacking alone" (Security
            // Bypass).
            || matches!(&sa.condition, Some(StaticCondition::AttachedIs(f)) if f.status.attacking_alone)
            // "As long as two or more creatures are blocking it" (Rampaging
            // Cyclops).
            || matches!(&sa.condition, Some(StaticCondition::OnBattlefield { filter, .. })
                if filter.combat_with.is_some()))
        });
        let hand_reader = |a: &AbilityDef| {
            matches!(a, AbilityDef::Static(sa) if sa.parts.contains(&Modification::LastExiledPt)
                // (What defines a * on the exiled card may count the hand.)
                || sa.parts.iter().any(|m| matches!(
                m,
                // Through a multiple ("twice the number of cards in your
                // hand", Masumaro, First to Live).
                Modification::ModifyPtPer { count, .. } | Modification::CdaPt { count, .. }
                    if count.reads_hand()
            )) || matches!(sa.condition, Some(
                StaticCondition::CardsInHand { .. }
                    | StaticCondition::HandExactly(_)
                    | StaticCondition::MoreCardsInHand
                    | StaticCondition::PlayerHand { .. }
                    | StaticCondition::PlayerMoreHand(_)
            )) || matches!(&sa.condition, Some(StaticCondition::Happened { count, .. })
                if count.kind.with_hand()))
        };
        // Its own statics, and those an ability of its grants ("until end
        // of turn, Ms. Marvel has base power equal to the number of cards
        // in your hand").
        let hand_static = def.abilities.iter().any(|a| {
            hand_reader(a)
                || a.all_effects().iter().any(|e| {
                    matches!(e, Effect::GrantAbility { ability, .. }
                        if hand_reader(self.ability(*ability)))
                })
        });
        let any_static = def
            .abilities
            .iter()
            .any(|a| matches!(a, AbilityDef::Static(_)));
        let step_static = def.abilities.iter().any(|a| {
            matches!(a, AbilityDef::Static(sa) if matches!(sa.condition, Some(StaticCondition::During(_))))
        });
        let spent = self.spent_use(def);

        let mut flags = DefFlags::of(&def.abilities, def.keywords);
        flags.set(
            DefFlags::TRIGGER_GRANTS,
            flags.grants_abilities() && self.grants_triggers(&def.abilities),
        );
        // "can't be sacrificed", or a static granting it.
        flags.set(
            DefFlags::CANT_SAC,
            def.abilities.iter().any(|a| match a {
                AbilityDef::CantBeSacrificed => true,
                AbilityDef::Static(s) => s.parts.iter().any(|m| {
                    matches!(m, Modification::AddAbility(id)
                        if matches!(self.abilities.get(id.0 as usize), Some(AbilityDef::CantBeSacrificed)))
                }),
                _ => false,
            }),
        );
        flags.set(
            DefFlags::EQUIPMENT,
            def.subtypes.iter().any(|s| s == "Equipment"),
        );
        // CR 702.140c: a mutating creature spell's controller chooses, as
        // it resolves, whether it goes over or under.
        if def.mutating {
            flags.set(DefFlags::MID_CHOICE, true);
        }
        // "Enchant tapped creature" (Glimmerdust Nap): whether the Aura
        // is still legally attached changes as its permanent taps or
        // untaps (CR 704.5m), so a tap must mark the state-based check.
        flags.set(
            DefFlags::TAP_STATIC,
            match def.enchant().map(|t| self.base_spec(t)) {
                Some(TargetSpec::TappedCreature) => true,
                Some(TargetSpec::Filtered(f)) => self.filter(f).tapped.is_some(),
                _ => false,
            },
        );
        // A granted static that reads tapped state ("has hexproof as long
        // as it's untapped" given by Giant's Amulet) changes as its bearer
        // taps, like one of the card's own.
        flags.set(
            DefFlags::TAP_STATIC,
            def.abilities.iter().any(|a| {
                matches!(a, AbilityDef::Static(sa) if sa.parts.iter().any(|m| matches!(m,
                    Modification::AddAbility(id) if DefFlags::of(
                        std::slice::from_ref(self.ability(*id)),
                        KeywordSet::default(),
                    )
                    .has_tap_static())))
            }),
        );
        // A granted "spells ... that target this creature cost {2} more"
        // (Jubilant Skybonder): the granter counts as a cost changer, so
        // `GameState::cost_change_sources` turns the check on.
        if def.abilities.iter().any(|a| {
            matches!(a, AbilityDef::Static(sa) if sa.parts.iter().any(|m| matches!(m,
                Modification::AddAbility(id) if matches!(self.ability(*id),
                    AbilityDef::CostChange(cc) if cc.target.is_some()))))
        }) {
            flags.set(DefFlags::COST_CHANGE, true);
        }
        let history_static = def.abilities.iter().any(|a| {
            matches!(a, AbilityDef::Static(sa)
                if sa.condition.as_ref().is_some_and(StaticCondition::refreshes_with_turn_log)
                || sa.parts.iter().any(|m| matches!(
                m,
                Modification::ModifyPtPer { count, .. } | Modification::CdaPt { count, .. }
                    if count.reads_history()
            )))
        });
        flags.set(
            DefFlags::TURN_STATIC,
            hand_static || step_static || history_static,
        );
        // "the amount of mana spent to cast that spell".
        let reads_that = def.counts.iter().any(|c| {
            let c = match c {
                CountExpr::Times(_, inner) => &**inner,
                c => c,
            };
            matches!(
                c,
                CountExpr::ThatSpellSpent | CountExpr::ThatSpellSpentColors
            )
        });
        let mana_from = def.abilities.iter().any(|a| {
            matches!(a, AbilityDef::Triggered(t) if matches!(t.trigger, TriggerSpec::CastsFiltered {
                from: SpellFrom::ManaFromThis,
                ..
            }))
        });
        flags.set(DefFlags::MANA_FROM_WATCH, mana_from);
        // "Other creatures you control enter with an additional +1/+1
        // counter on them for each mana from a Treasure spent to cast them."
        // (Kalain, Reclusive Painter): other spells' Treasure mana.
        let others_treasure = def
            .counts
            .iter()
            .any(|c| matches!(c, CountExpr::SpentTreasure))
            && def
                .abilities
                .iter()
                .any(|a| matches!(a, AbilityDef::Replacement(..)));
        flags.set(
            DefFlags::SPENT_WATCH,
            reads_that || mana_from || others_treasure || self.watches_spent(&def.abilities),
        );
        // "Creatures you control have '{T}: Add one mana of any color.
        // Spend this mana only to cast a creature spell.'" (Inga and
        // Esika): a granted restricted mana ability counts its granter in
        // `GameState::restricted_mana_sources`, and payment then looks at
        // every permanent's abilities while an ability granter is in play.
        if def.abilities.iter().any(|a| {
            matches!(a, AbilityDef::Static(s) if s.parts.iter().any(|m| matches!(m,
            Modification::AddAbility(id) if match self.ability(*id) {
                AbilityDef::RestrictedMana { .. } => true,
                AbilityDef::Activated(ab) => ab.plain_tap_restricted().is_some(),
                _ => false,
            })))
        }) {
            flags.set(DefFlags::RESTRICTED_MANA, true);
        }
        // "Enchanted creature ... can only attack alone" (Errantry): a
        // granted attack restriction counts its source in
        // `GameState::attack_rule_sources` too.
        if def.abilities.iter().any(|a| {
            matches!(a, AbilityDef::Static(s) if s.parts.iter().any(|m| matches!(m,
                Modification::AddAbility(id) if matches!(self.ability(*id), AbilityDef::AttackUnless { .. }))))
        }) {
            flags.set(DefFlags::ATTACK_RULE, true);
        }
        // "Each creature you control has \"Whenever a mana ability of this
        // creature resolves, ...\"" (Tyvar the Bellicose): what those make
        // is reported only while a mana trigger is counted.
        if def.abilities.iter().any(|a| {
            matches!(a, AbilityDef::Static(s) if s.parts.iter().any(|m| matches!(m,
                Modification::AddAbility(id) if matches!(self.ability(*id),
                    AbilityDef::Triggered(t) if matches!(t.trigger,
                        TriggerSpec::OneOff(super::OneOffTrigger::ManaAbilityResolves))))))
        }) {
            flags.set(DefFlags::MANA_TRIGGER, true);
        }
        // "All Sliver creatures have absorb 1": a granted replacement or
        // prevention ability counts its granter in
        // `GameState::replacement_sources`, so replacements are looked for.
        if def.abilities.iter().any(|a| {
            matches!(a, AbilityDef::Static(s) if s.parts.iter().any(|m| matches!(m,
                Modification::AddAbility(id) if matches!(self.ability(*id), AbilityDef::Replacement(r) if !matches!(r.replaces, Replaces::Enters)))))
        }) {
            flags.set(DefFlags::REPLACEMENTS, true);
        }
        flags.set(DefFlags::MARKS, !def.marks.is_empty());
        flags.set(DefFlags::GRANTED_ONCE, def.granted_once);
        // The abilities of the cards exiled with it (Locus of
        // Enlightenment) may include a restricted mana ability, which
        // payment looks for only among permanents with this flag.
        if def.granted_once {
            flags.set(DefFlags::RESTRICTED_MANA, true);
        }
        flags.set(DefFlags::BANDING, def.keywords.contains(Keyword::Banding));
        // CR 714.2d: the final chapter number is the greatest among its
        // chapter abilities.
        let final_chapter = def
            .abilities
            .iter()
            .filter_map(|a| match a {
                AbilityDef::Triggered(TriggeredAbility {
                    trigger: TriggerSpec::Chapter(mask),
                    ..
                }) if *mask != 0 => u8::try_from(15 - mask.leading_zeros()).ok(),
                _ => None,
            })
            .max()
            .unwrap_or(0);
        flags.set(DefFlags::SAGA, final_chapter > 0);
        // "Equipped creature has ... \"You can't lose the game and your
        // opponents can't win the game.\"" (Cloudsteel Kirin): a static
        // ability granting a player-level one.
        let grants_player_static = def.abilities.iter().any(|a| {
            matches!(a, AbilityDef::Static(sa) if sa.parts.iter().any(|m| {
                matches!(m, Modification::AddAbility(x)
                    if matches!(
                        self.ability(*x),
                        AbilityDef::PlayerStatic { .. } | AbilityDef::CantAttackOwner
                    ))
            }))
        });
        flags.set(
            DefFlags::PLAYER_STATIC,
            grants_player_static
                || def.abilities.iter().any(|a| {
                    matches!(
                        a,
                        AbilityDef::PlayerStatic { .. }
                            | AbilityDef::TriggerAgain { .. }
                            | AbilityDef::CastFree { .. }
                            | AbilityDef::CardGrant(_)
                            // The attack bans are looked for with these.
                            | AbilityDef::CantAttackOwner
                    )
                }),
        );
        let exile_works = def.abilities.iter().any(|a| match a {
            AbilityDef::Triggered(t) => t.from_exile,
            AbilityDef::Activated(ab) => ab.from_exile,
            _ => false,
        });
        // "As long as this creature is in your graveyard, each Human
        // creature you control enters with an additional +1/+1 counter on
        // it." (Dearly Departed): a replacement working there too.
        let graveyard_statics = def.abilities.iter().any(|a| match a {
            AbilityDef::Static(sa) => sa
                .condition
                .as_ref()
                .is_some_and(StaticCondition::asks_graveyard),
            AbilityDef::Replacement(r) => r
                .condition
                .is_some_and(|k| self.conditions[usize::from(k)].asks_graveyard()),
            _ => false,
        });
        let may_reveal_draw = def.abilities.iter().any(|a| {
            matches!(a, AbilityDef::Triggered(t)
                if matches!(t.trigger, TriggerSpec::RevealsFirstDraw { may: true, .. }))
        });
        let grave_order = def.abilities.iter().find_map(|a| match a {
            AbilityDef::Triggered(t) => match t.condition {
                Some(Condition::Static(i)) => match self.condition(i) {
                    StaticCondition::CreatureCardsAbove(n) => Some(*n),
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        });
        let other_casts = def.evoke.is_some()
            || def.alt_cost.is_some()
            || def.offering.is_some()
            || def.dash.is_some()
            || def.warp.is_some()
            || def.sneak.is_some()
            || def.web_slinging.is_some()
            || def.impending.is_some()
            || def.bestow_face.is_some()
            || def.mutate_face.is_some()
            || def.overload_face.is_some()
            || def.awaken_face.is_some()
            || def.morph.is_some()
            || def.suspend.is_some()
            || def.foretell.is_some()
            || def.plot.is_some();
        // "Spells you cast have delve" (Teval, Arbiter of Virtue): the
        // cards delve exiles are asked as a spell is paid for, so the
        // granter counts too (`GameState::pick_cost_cards`).
        let pick_cost = def.picks_many_cost()
            // Retrace's or jump-start's discard beside another cost.
            || ((def.retrace || def.jump_start) && other_casts)
            || def.abilities.iter().any(AbilityDef::lends_picked_cost);
        let targeted_life = def
            .abilities
            .iter()
            .any(|a| matches!(a, AbilityDef::TargetedLife(_)));

        // A triggered ability of any kind: what trigger detection looks at
        // (`GameState::watching_permanents`).
        flags.set(DefFlags::WATCHES, watch_mask != 0);
        except_flags.set(DefFlags::WATCHES, except_watch_mask != 0);
        DefFacts {
            flags,
            except_flags,
            watch_mask,
            except_watch_mask,
            combat_static,
            hand_static,
            any_static,
            step_static,
            history_static,
            spent,
            final_chapter,
            grants_player_static,
            exile_works,
            graveyard_statics,
            other_casts,
            pick_cost,
            grave_order,
            may_reveal_draw,
            targeted_life,
        }
    }
}

/// Declares [`PoolCaps`] and the three things that must list the same
/// flags: the struct, raising them on the pool, and reading them back.
macro_rules! pool_caps {
    ($($(#[$doc:meta])* $name:ident,)*) => {
        /// The pool-wide flags: each is whether some card in the pool
        /// does a thing, so that nothing looks for it until one is added.
        /// They are documented on `CardPool`'s fields of the same names.
        #[derive(Copy, Clone, Eq, PartialEq, Default, Debug)]
        #[allow(clippy::struct_excessive_bools)] // independent pool-wide flags
        pub struct PoolCaps {
            $($(#[$doc])* pub $name: bool,)*
        }

        impl PoolCaps {
            /// Each flag with its name.
            pub fn named(self) -> Vec<(&'static str, bool)> {
                vec![$((stringify!($name), self.$name),)*]
            }

            #[must_use]
            pub fn union(self, other: PoolCaps) -> PoolCaps {
                PoolCaps { $($name: self.$name || other.$name,)* }
            }
        }

        impl CardPool {
            /// The pool-wide flags as they stand.
            pub fn caps(&self) -> PoolCaps {
                PoolCaps { $($name: self.$name,)* }
            }

            /// Turns on the flags in `caps`.
            pub(super) fn raise(&mut self, caps: PoolCaps) {
                $(self.$name |= caps.$name;)*
            }
        }
    };
}

pool_caps! {
    equip_discounts,
    activation_target_costs,
    mana_ability_taxes,
    card_grants,
    object_firsts,
    search_bans,
    exact_losses,
    stops_delayed,
    investigating,
    player_counters,
    draw_effects,
    attack_costs,
    attack_options,
    hand_mana,
    may_replacements,
    enters_attacking,
    static_player_grants,
    coin_ignorers,
    transforms_ask,
    one_off_statics,
    timestamps_matter,
    worlds,
    loss_replacers,
    player_counter_mods,
    outside_play,
    each_type_grants,
    spend_grants,
    cost_floors,
    alt_grants,
    plot_discounts,
    dash_discounts,
    targeted_life,
    target_cost_changes,
    granted_target_costs,
    life_for_mana,
    stack_grants,
    first_targets,
    powerup_again,
    exhaust_again,
    mana_for_life,
    foreign_activated,
    stack_activated,
}

impl CardPool {
    /// The pool-wide flags `def` turns on, given its `facts`. The pool's
    /// flags are the union of these over its definitions; `add` raises
    /// them as each definition arrives.
    #[allow(clippy::too_many_lines)] // one flag after another
    pub(super) fn caps_of(&self, def: &CardDef, facts: &DefFacts) -> PoolCaps {
        let equip_discounts = def.equip_discount > 0;
        let activation_target_costs = def.abilities.iter().any(|a| {
            matches!(
                a,
                AbilityDef::PlayerStatic {
                    kind: PlayerStaticKind::ActivationCost {
                        target: Some(_),
                        ..
                    },
                    ..
                }
            )
        });
        let card_grants = def
            .abilities
            .iter()
            .any(|a| matches!(a, AbilityDef::CardGrant(_)));
        let one_off = |t: crate::card::OneOffTrigger| {
            def.abilities.iter().any(|a| {
                matches!(a, AbilityDef::Triggered(x)
                    if x.trigger == crate::card::TriggerSpec::OneOff(t))
            })
        };
        let exact_losses = one_off(crate::card::OneOffTrigger::OpponentLosesOne);
        let investigating = one_off(crate::card::OneOffTrigger::InvestigatesFirst);
        let player_counters = one_off(crate::card::OneOffTrigger::PutsCountersAnywhere);
        let stops_delayed = def.oracle_text.contains(" before that step");
        let search_bans = def.abilities.iter().any(|a| {
            matches!(
                a,
                AbilityDef::PlayerStatic {
                    kind: PlayerStaticKind::NoSearch { .. },
                    ..
                }
            )
        });
        let may_replacements = def.abilities.iter().any(|a| match a {
            // Wheel of Sun and Moon asks for the order of several cards.
            AbilityDef::Replacement(r) => {
                r.may
                    || matches!(
                        r.replaces,
                        Replaces::ToGraveyard {
                            enchanted: true,
                            ..
                        }
                    )
            }
            // "Each Sliver has 'If this permanent would be put into a
            // graveyard, you may put it on top of its owner's library
            // instead.'" (Pulmonic Sliver): a granted one asks too.
            AbilityDef::Static(sa) => sa.parts.iter().any(|m| {
                matches!(m, Modification::AddAbility(id) if matches!(
                    self.abilities.get(id.0 as usize),
                    Some(AbilityDef::Replacement(r)) if r.may))
            }),
            _ => false,
        });
        let attack_costs = def
            .abilities
            .iter()
            .any(|a| matches!(a, AbilityDef::AttackCost(_)));
        let attack_options = def
            .abilities
            .iter()
            .any(|a| matches!(a, AbilityDef::AttackOption(_)));
        let hand_mana = def.abilities.iter().any(|a| {
            matches!(a, AbilityDef::Activated(ab) if ab.from_hand && ab.cost.exile_hand && ab.is_mana_ability())
        });
        let draw_effects = def.abilities.iter().any(|a| {
            matches!(a, AbilityDef::Replacement(r) if matches!(r.replacement, Replacement::DrawEffects { .. }))
        });
        let enters_attacking = def.abilities.iter().any(|a| {
            matches!(a, AbilityDef::Replacement(r) if matches!(r.replacement, Replacement::EnterTappedAttacking))
        });
        let player_counter_mods = def.abilities.iter().any(|a| match a {
            AbilityDef::PlayerStatic { kind, .. } => matches!(
                kind,
                PlayerStaticKind::GetCountersPlusOne
                    | PlayerStaticKind::EnergyPlusOne
                    | PlayerStaticKind::PoisonOnce
            ),
            AbilityDef::Replacement(r) => {
                matches!(r.replaces, Replaces::AnyCounters { .. })
                    && matches!(r.replacement, Replacement::Double | Replacement::HalfDown)
            }
            _ => false,
        });
        let loss_replacers = def.abilities.iter().any(|a| {
            matches!(
                a,
                AbilityDef::PlayerStatic {
                    kind: PlayerStaticKind::ShuffleInsteadOfLosing
                        | PlayerStaticKind::ExileInsteadOfLosing,
                    ..
                }
            )
        });
        let worlds = def.supertypes.contains(Supertype::World);
        let timestamps_matter = def.abilities.iter().any(|a| {
            matches!(a, AbilityDef::Static(sa)
                if sa.affected.relation != Relation::This && sa.parts.iter().any(Modification::sets))
        });
        let one_off_statics = def.abilities.iter().any(|a| {
            matches!(
                a,
                AbilityDef::PlayerStatic {
                    kind: PlayerStaticKind::OneOff(_),
                    ..
                }
            )
        });
        let coin_ignorers = def.abilities.iter().any(|a| {
            matches!(a, AbilityDef::Replacement(r) if matches!(r.replacement, Replacement::FlipTwoIgnoreOne))
        });
        let transforms_ask = def.as_transforms.as_ref().is_some_and(|effects| {
            effects
                .iter()
                .any(|e| e.asks() || matches!(e, Effect::BecomeCopy { .. }))
        });
        let each_type_grants = def.abilities.iter().any(|a| {
            matches!(a, AbilityDef::CardGrant(g) if matches!(&g.grant, GrantedWay::Cast(r) if r.each_type))
        });
        let outside_play = def.abilities.iter().any(|a| {
            matches!(a, AbilityDef::CardGrant(g) if matches!(&g.grant, GrantedWay::Cast(r) if r.outside))
        });
        let powerup_again = def
            .abilities
            .iter()
            .any(|a| matches!(a, AbilityDef::PowerUpAgain));
        let exhaust_again = def
            .abilities
            .iter()
            .any(|a| matches!(a, AbilityDef::ExhaustAgain));
        let mana_for_life = def
            .abilities
            .iter()
            .any(|a| matches!(a, AbilityDef::ManaForLife(_)));
        let foreign =
            |a: &AbilityDef| matches!(a, AbilityDef::Activated(ab) if ab.activators.is_some());
        let foreign_activated = def.abilities.iter().any(|a| {
            foreign(a)
                || matches!(a, AbilityDef::Static(sa) if sa.parts.iter().any(|m| matches!(m,
                    Modification::AddAbility(id)
                        if self.abilities.get(id.0 as usize).is_some_and(foreign))))
        });
        let stack_activated = def.abilities.iter().any(|a| {
            matches!(a, AbilityDef::Activated(ab)
                if ab.keyword == Some(crate::card::ActivatedKeyword::OnStack))
        });
        let spend_grants = def.abilities.iter().any(|a| {
            matches!(a, AbilityDef::CostChange(cc)
                if cc.grant.as_ref().is_some_and(|g| g.spend != SpendAs::Normal))
        });
        let cost_floors = def
            .abilities
            .iter()
            .any(|a| matches!(a, AbilityDef::CostChange(cc) if cc.floor > 0));
        let targeted_life = def
            .abilities
            .iter()
            .any(|a| matches!(a, AbilityDef::TargetedLife(_)));
        let target_cost_changes = def
            .abilities
            .iter()
            .any(|a| matches!(a, AbilityDef::CostChange(cc) if cc.target.is_some()));
        let grants_target_cost = def.abilities.iter().any(|a| {
            matches!(a, AbilityDef::Static(sa) if sa.parts.iter().any(|m| matches!(m,
                Modification::AddAbility(id) if matches!(self.abilities.get(id.0 as usize),
                    Some(AbilityDef::CostChange(cc)) if cc.target.is_some()))))
        });
        let life_for_mana = def
            .abilities
            .iter()
            .any(|a| matches!(a, AbilityDef::CostChange(cc) if !cc.pay_life.is_colorless()));
        let plot_discounts = def
            .abilities
            .iter()
            .any(|a| matches!(a, AbilityDef::PlotLess(_)));
        let dash_discounts = def
            .abilities
            .iter()
            .any(|a| matches!(a, AbilityDef::DashLess(_)));
        let alt_grants = def.abilities.iter().any(|a| {
            matches!(a, AbilityDef::CostChange(cc)
                if cc.grant.as_ref().is_some_and(|g| g.alt.is_some() || g.emerge))
        });
        let stack_grants = def.abilities.iter().any(|a| {
            matches!(a, AbilityDef::CostChange(cc)
            if cc.grant.as_ref().is_some_and(|g| g.keywords.intersects(KeywordSet::of([
                Keyword::Lifelink,
                Keyword::Deathtouch,
                Keyword::Wither,
                Keyword::SplitSecond,
                Keyword::Rebound,
                Keyword::Convoke,
            ]))))
        });

        let first_time = |a: &AbilityDef| matches!(a, AbilityDef::Triggered(t) if t.trigger == TriggerSpec::TargetedFirstTime);
        let first_targets = def.abilities.iter().any(|a| {
            first_time(a)
                || matches!(a, AbilityDef::Static(sa) if sa.parts.iter().any(|m| matches!(m,
                    Modification::AddAbility(id)
                        if self.abilities.get(id.0 as usize).is_some_and(first_time))))
        });

        PoolCaps {
            equip_discounts,
            activation_target_costs,
            mana_ability_taxes: def.abilities.iter().any(AbilityDef::taxes_mana_abilities),
            card_grants,
            object_firsts: facts.flags.has_object_firsts(),
            search_bans,
            exact_losses,
            stops_delayed,
            investigating,
            player_counters,
            draw_effects,
            attack_costs,
            attack_options,
            hand_mana,
            may_replacements,
            enters_attacking,
            static_player_grants: facts.grants_player_static,
            coin_ignorers,
            transforms_ask,
            one_off_statics,
            timestamps_matter,
            worlds,
            loss_replacers,
            player_counter_mods,
            outside_play,
            each_type_grants,
            spend_grants,
            cost_floors,
            alt_grants,
            plot_discounts,
            dash_discounts,
            targeted_life,
            target_cost_changes: target_cost_changes || grants_target_cost,
            granted_target_costs: grants_target_cost,
            life_for_mana,
            stack_grants,
            first_targets,
            powerup_again,
            exhaust_again,
            mana_for_life,
            foreign_activated,
            stack_activated,
        }
    }

    /// Works out again, from the finished pool, everything this module
    /// stored as the pool was built, and says where the two differ; empty
    /// when they agree. A difference means a stored fact depended on the
    /// order cards were added in, or was set by something other than the
    /// functions here.
    pub fn audit(&self) -> Vec<String> {
        let mut out = Vec::new();
        for (i, a) in self.abilities.iter().enumerate() {
            let stored = AbilityFacts {
                asks: self.asks[i],
                static_layers: self.static_layers[i],
                enters: self.enters[i],
                names_granter: self.names_granter[i],
                keeps_batch: self.keeps_batch[i],
            };
            let now = self.ability_facts(a);
            if stored != now {
                out.push(format!(
                    "ability {i}: stored {stored:?}, now {now:?}: {a:?}"
                ));
            }
        }
        if self.granter_abilities != self.names_granter.iter().any(|g| *g) {
            out.push("granter_abilities isn't whether an ability names its granter".to_string());
        }
        let mut caps = PoolCaps::default();
        for (i, d) in self.defs.iter().enumerate() {
            let stored = DefFacts::stored(d);
            let mut now = self.def_facts(d);
            // A Room's halves and states are marked once all five
            // definitions exist (`add_room_doors`).
            let room = d.doors.as_ref().is_some_and(|x| x.root.0 as usize != i);
            now.flags.set(DefFlags::ROOM, room);
            if stored != now {
                out.push(format!("{}: stored {stored:?}, now {now:?}", d.name));
            }
            caps = caps.union(self.caps_of(d, &now));
        }
        // The card compiler raises this one itself as it lowers the
        // effect, whose ability may be registered apart from any card.
        let mut outside = false;
        for a in &self.abilities {
            a.visit(&mut |e| {
                outside |= match e {
                    Effect::OutsidePlayThisTurn => true,
                    Effect::CastFree { more, .. } => more.from == CastFreeFrom::Outside,
                    _ => false,
                };
            });
        }
        caps.outside_play |= outside;
        for ((name, stored), (_, now)) in self.caps().named().into_iter().zip(caps.named()) {
            if stored != now {
                out.push(format!("pool flag {name}: stored {stored}, now {now}"));
            }
        }
        out
    }
}

impl AbilityDef {
    /// For `CardDef::pick_cost`: whether this ability has the player pick
    /// what pays for a spell other than its own card, or as mana is paid.
    pub(crate) fn lends_picked_cost(&self) -> bool {
        // A mana ability's graveyard exile is asked as payment
        // activates it, during any action that pays.
        matches!(self, AbilityDef::Activated(ab)
                    if ab.cost.exile_cards.is_some() && ab.is_mana_ability())
                    ||
                matches!(self, AbilityDef::CostChange(cc)
                    if cc.grant.as_ref().is_some_and(|g| Keyword::helps_pay(g.keywords)
                        // "Spells you cast have an alternative cost:
                        // collect evidence 10." (Conspiracy Unraveler); and
                        // any such cost beside the discard of retrace or
                        // jump-start, asked as it is paid.
                        || g.alt.is_some()))
                    // "Each nonland card in your graveyard has escape."
                    // (Underworld Breach): escape's other cards are asked
                    // as a spell is paid for.
                    || matches!(self, AbilityDef::CardGrant(g)
                        // The cost of retrace, jump-start, or beam me up
                        // beside the card's own (CR 118.9d) is asked too.
                        if matches!(&g.grant, GrantedWay::Escape(_)
                                | GrantedWay::Retrace
                                | GrantedWay::JumpStart
                                | GrantedWay::BeamMeUp)
                            || matches!(&g.grant, GrantedWay::Cast(r) if r.forage || r.sacrifice || r.exile_others > 0))
                    // "You may cast that card by discarding a card": the
                    // discard beside its own costs, once they are chosen
                    // (The Infamous Cruelclaw).
                    || matches!(self, AbilityDef::Triggered(t)
                        if t.effects.iter().any(|e| matches!(e, Effect::CastAmong {
                            cost: crate::card::AmongCost::Discard,
                            ..
                        })))
                    // "you may cast creature spells from your graveyard by
                    // foraging" (Osteomancer Adept): the forage is asked
                    // as such a spell is paid for.
                    || matches!(self, AbilityDef::Activated(ab)
                        if ab.effects.iter().any(|e| matches!(e,
                            Effect::GraveCastTurn { rider, .. } if rider.forage)))
    }
}
