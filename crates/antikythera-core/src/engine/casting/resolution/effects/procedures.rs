//! `Effect::Procedure`: instructions one or two cards print, that run as a
//! whole. The table with their Oracle texts is `card/procedures.rs`.

mod borrowed;
mod casts;
mod choices;
mod combat;
mod damage;
mod entering;
mod graveyards;
mod last;
mod linked;
mod one_offs;
mod payments;
mod permanents;
mod phrases;
mod piles;
mod seats;
mod singles;
mod tail;

use crate::card::{
    CardType, ChoiceKind, CounterKind, Modification, Procedure, PtValue, Recipient, Subtype,
    Supertype, ThisWay, TypeSet,
};
use crate::decision::{Choice, DecisionKind};
use crate::engine::casting::EffectCtx;
use crate::engine::objects::PlayerCounter;
use crate::engine::replace::Enter;
use crate::event::Event;
use crate::ids::{ObjId, PlayerId};
use crate::mana::{Color, ColorSet};
use crate::state::{Characteristics, Chosen, Duration, GameState, ObjKind, Target, Zone};

/// Whether a card with these types is an artifact, creature or land.
fn artifact_creature_land(t: TypeSet) -> bool {
    t.contains(CardType::Artifact) || t.contains(CardType::Creature) || t.contains(CardType::Land)
}

fn instant_or_sorcery(t: TypeSet) -> bool {
    t.contains(CardType::Instant) || t.contains(CardType::Sorcery)
}

fn artifact_or_enchantment(t: TypeSet) -> bool {
    t.contains(CardType::Artifact) || t.contains(CardType::Enchantment)
}

impl GameState {
    /// `Effect::Procedure`.
    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_lines)] // one arm per procedure
    pub(in crate::engine::casting) fn procedure_effect(
        &mut self,
        ctx: &mut EffectCtx,
        what: Procedure,
        who: Recipient,
    ) {
        use Procedure as P;
        let me = ctx.controller;
        // The subject or object the text names, if any is left.
        let named = self.recipients(ctx, who);
        let them = named.iter().find_map(|t| match t {
            Target::Player(p) => Some(*p),
            Target::Object(_) => None,
        });
        let it = named.iter().find_map(|t| match t {
            Target::Object(id) => Some(*id),
            Target::Player(_) => None,
        });
        match what {
            // As a permanent enters (`entering.rs`).
            P::EnterForTwoLands
            | P::EnterForPlains
            | P::EnterForIsland
            | P::EnterForSwamp
            | P::EnterForMountain
            | P::EnterForForest
            | P::EnterForDiscardedLand
            | P::PayAnyLife
            | P::PayLifeForWhite
            | P::SacrificeForests
            | P::DiscardForKeywords => self.entering_procedure(ctx, what),
            // `singles.rs`.
            P::MayDrawUpToThree
            | P::OtherBecomesFourThree
            | P::AddEnchantedCost
            | P::FourthCycleReturns
            | P::BoostTowardTwenty
            | P::TimeCounterEitherWay
            | P::TopCardForThreeMana => self.singles_procedure(ctx, what, &named),
            // `last.rs`.
            P::NoteTrained
            | P::ChargeSpell
            | P::BothDrawHalf
            | P::ExiledOntoBattlefield
            | P::ChosenDamageToBoth
            | P::DamageNotKeen
            | P::DestroyRandomAttacker
            | P::OpponentsExileOne
            | P::GainsActivatedOf
            | P::StudyTop
            | P::CountersPerStudied
            | P::StudyTopX => self.last_procedure(ctx, what, it),
            P::BackupMark => {}
            // `borrowed.rs`.
            P::ExileWithMemory
            | P::HoldAndWither
            | P::SetSail
            | P::Voyage
            | P::PlayThoseLands
            | P::MitesForDamage
            | P::BorrowHand
            | P::PlayedOwnerDraws
            | P::ReturnBorrowed
            | P::ShareHand => self.borrowed_procedure(ctx, what, it, them),
            // Those of `linked.rs`.
            P::AttachItToToken
            | P::AttachToAPlayer
            | P::CountersPerExiledCreature
            | P::SpellGainsRiot
            | P::ReturnOntoToken
            | P::ChosenTakesDamage
            | P::AdaptsAnew
            | P::StormCopies
            | P::CopyTheOther
            | P::CopyCastForOne
            | P::CopyAllExiled
            | P::DoubleAndCopyAttached
            | P::ExileTheDraw
            | P::ExileOpponentsTop
            | P::NextSpellReturns
            | P::TakeTheirTokens
            | P::LearnReturn => self.linked_procedure(ctx, what, it),
            // Those of `one_offs.rs`.
            P::BoostPerBlackRed
            | P::InvestigateAgain
            | P::CopyOneTargeted
            | P::OpponentsLoseShields
            | P::HalfCounteredCopy
            | P::CreateKaldra
            | P::CreateVecna
            | P::CopyCastForLess
            | P::CopyNamedCard
            | P::PlayTheirTop
            | P::DestroyWithoutTasks
            | P::MultipleChoiceOne
            | P::MultipleChoiceTwo
            | P::MultipleChoiceThree
            | P::MultipleChoiceAll
            | P::BeginningPhase
            | P::EachPlaysOwnExiled
            | P::GainsActivatedOfCast
            | P::IsntEquipment
            | P::ThreeMoreThen
            | P::TakesUnlessNinja
            | P::LosesTwoThen => self.one_off_procedure(ctx, what, it, them),
            // Damage and countered spells (`damage.rs`).
            P::DamagePerOwnArtifact
            | P::DamagePerOwnCreature
            | P::DamageForMoreLands
            | P::DamageForWhiteInHand
            | P::TwiceArtifactDamage
            | P::DiscardUnlessTopped
            | P::TopCardForced
            | P::DamagersZeroTwo
            | P::DestroyDamagersUnlessLife
            | P::OneToPlayerOrPlaneswalker
            | P::SacrificeSharedReturn
            | P::CounterThenCast
            | P::CounterAndTake => self.damage_procedure(ctx, what, it, them),
            // Seats, life totals and the command zone (`seats.rs`).
            P::ThatMuchToOthers
            | P::FourToOthers
            | P::OthersAtThatPlayer
            | P::FirstStrikeAtThatPlayer
            | P::ThrowSacrificed
            | P::CommanderToHand
            | P::CommandersToHand
            | P::CommanderCounter
            | P::ReverseTurnOrder
            | P::PermanentsPassed
            | P::OnePassedEach
            | P::DoubleItsX
            | P::RichestTakesThis
            | P::RichestWins
            | P::DrainCapped
            | P::AttackersDrawToo
            | P::TeamRummages
            | P::AttackerRummages
            | P::AttackerBoosted
            | P::CopiesAtOthers
            | P::EvadesRichest => self.seat_procedure(ctx, what, it, named.first().copied()),
            // One card each (`tail.rs`).
            P::ExposeOpponents
            | P::OpponentReturnsTwo
            | P::TwoTimeCountersOff
            | P::TwoTimeCountersOn
            | P::MayRemoveCounter
            | P::TapThoseItBlocked
            | P::UntapThoseCreatures
            | P::SacrificeForTopCard
            | P::CombatAfterMain
            | P::CounterIfFought
            | P::PassesAlong
            | P::LegendsProtected
            | P::ReturnExiledNosferatu
            | P::BlocksAnother => self.tail_procedure(ctx, what, &named),
            // Attack and block history (`procedures/combat.rs`).
            P::TapIdle
            | P::ActivePlayerAttacks
            | P::DestroyIdle
            | P::NonWallsAttack
            | P::DestroyIdleOfThose
            | P::DestroyUnattacking
            | P::DestroyBlockersAndBlocked
            | P::TapItsBlockers
            | P::DamageUnlessNew
            | P::MayReselectAttacked
            | P::MayReselectEach
            | P::SacrificeDamager
            | P::MustBeBlockedThisCombat
            | P::CombatAfterThisCombat
            | P::PlusCounterOnIt
            | P::DrawThreeAndTakeThis => self.combat_procedure(ctx, what, it, them),
            // Auras and Equipment (`attachments.rs`).
            P::SearchAuraOntoIt
            | P::GatherAuras
            | P::SearchOtherCurse
            | P::ReturnAurasToCreatures
            | P::TokensEquipped
            | P::TokensEnchanted
            | P::AuraSwap
            | P::EachAttachmentMoves
            | P::TakeWhatWasAttached
            | P::AttachToSameType
            | P::EquipThis
            | P::AttachToCreatureOrLand
            | P::ExileWithAuras
            | P::ReturnWithAuras
            | P::TakeItsEquipment
            | P::RemoveEnchantments => self.attachment_procedure(ctx, what, it),
            P::BanThatManaValue
            | P::ReturnExiledWithTapped
            | P::CounterIfNamedAsCard
            | P::AddManaOfMilled
            | P::ThreeTypesSacrificed
            | P::DamageUnlessSacrificed
            | P::DestroyUnlessLife
            | P::SacrificePerCreatureUnlessPaid
            | P::DiscardPerDrawnUnlessSacrifice
            | P::SacrificePerLifeUnlessDiscard
            | P::LosesUnlessSacrificesThatMany
            | P::TaintedPact
            | P::DestroyUnlessColorsDiffer
            | P::SylvanLibrary
            | P::SanityGrinding
            | P::VerdantMastery
            | P::DiscardThreeIfAnyPays
            | P::CounterUnlessGraveyardExiled
            | P::PutCreatureSharingTapped
            | P::SearchFiveDoctors
            | P::CounterUnlessPaysPerNamesake
            | P::ReturnIfSharesTypeWithExiled
            | P::PayThatMuchDrawThatMany
            | P::PutCreatureCountersIfX
            | P::CounterDiscardSpliced
            | P::ExileUnlessDiscardCreature
            | P::CountersPerExiledManaValue => {
                self.payment_procedure(ctx, what, &named, them, it);
            }
            P::CopyForEachOther
            | P::CopyEitherForEachOther
            | P::CopyThatOntoToken
            | P::CopyThatIfItTargets
            | P::CopyDifferentTokens
            | P::CopyDestroyedArtifacts
            | P::OthersCopyIt
            | P::EachCreatureTokenCopied
            | P::CopyRevealedCreatures
            | P::CopyGraveyardCreatures
            | P::CopyOneOfYours
            | P::DistributeThree
            | P::ExileTwoCastOne
            | P::TokensBecomeCopies
            | P::LandsBecomeCopies
            | P::LandTypeBecomesBasic
            | P::KeepOnePerPower
            | P::DestroyPowerGreater
            | P::DestroyIfNamesake
            | P::PumpDifferentPowers
            | P::BloodLust
            | P::CountersForDifference
            | P::BaseToughnessFromPower
            | P::BaseToughnessFromGraveyard
            | P::BaseSizeOfTarget
            | P::BecomesColorsOfChoice
            | P::Petrified
            | P::StopActivated
            | P::KeepParty
            | P::SacrificeSharedType
            | P::SwapCreatures
            | P::SwapCreaturesThat
            | P::ExchangeWithSpell
            | P::LoseForUnowned
            | P::ExileTwoPlayNextTurn
            | P::EnterAttackingAnyone
            | P::DeathtouchCounterOnToken
            | P::ExileAndCopySpirit => self.permanents_procedure(ctx, what, it, them),
            // Graveyards, exile and casting from them (`graveyards.rs`).
            P::ReturnOneTwoThree
            | P::ReturnOtherWarriors
            | P::ExileEveryNamesake
            | P::TakeLandFromGraveyard
            | P::Annihilation
            | P::SearchOneMoreColor
            | P::SearchPunishCasters
            | P::ThievesAuction
            | P::SearchThreeZones
            | P::MayReturnCreatureCard
            | P::UntapPerGraveyardCard
            | P::ReturnForItsOwner
            | P::RevealTopsCopy
            | P::TakeTopCreatureCard
            | P::RevealUntilCastsShuffles
            | P::CastFromTheirSeven
            | P::TwoFromTheirSeven
            | P::ExileOneFromEach
            | P::CastExiledAnyColor
            | P::NamesakesPlayOne
            | P::PoolSpell
            | P::StormSpell
            | P::CastLikeCycled
            | P::RefineFromHand
            | P::RefineTurn
            | P::CastOpponentsTops
            | P::RefinedCast
            | P::FloodThatLand
            | P::FloodIntoPlains
            | P::FloodIntoSwamp
            | P::FloodIntoMountain
            | P::FloodIntoForest
            | P::DrainFloods
            | P::DrainFloodsPlains
            | P::DrainFloodsSwamps
            | P::DrainFloodsMountains
            | P::DrainFloodsForests
            | P::CastOneMilled
            | P::BaseSpellsYouOwn => self.graveyards_procedure(ctx, what, &named),
            P::CreaturesOutOfTime
            | P::PhaseOutUntilLeaves
            | P::CantPhaseOut
            | P::PhasingSwapped
            | P::ChosenTypePhasesOut
            | P::ExcessPhasesOut
            | P::CreaturesTappedSwapped
            | P::LateCombat
            | P::LandsButThree
            | P::SacrificeTenth
            | P::ArtifactsForLife
            | P::LoseAllButOne
            | P::RegainLifeLost
            | P::LosesOneOfThree
            | P::ActiveMayEndTurn
            | P::UntappedLandsAtStart
            | P::ReturnIfCommonColor
            | P::DestroyIfCommonColor
            | P::LoyaltyTwiceThis
            | P::MayReturnOneOfThem
            | P::MayReturnOneOfThoseDragons => self.board_procedure(ctx, what, it, them),
            P::DrawForLife
            | P::DestroyDamager
            | P::CounterEachOfBatchDraw
            | P::ExileGreatestOf
            | P::PopulateX
            | P::RevealTopDuel
            | P::PlusOneOrTwoCharge
            | P::ReturnedAreFourFours
            | P::EachMayChooseDestroyed
            | P::LosersSacrificeGreatest
            | P::ShieldCountered
            | P::MayDrawUpToTwo
            | P::HandFaceDownArtifacts
            | P::ExileRevealedCreatures
            | P::BecomeExiledWithX
            | P::ReturnArtifactInstantSorcery
            | P::ReturnCreatureOrLand
            | P::TwoCountersOnTheirs
            | P::CounterOnEachOfTheirs
            | P::ExileTopPlayFree => self.phrase_procedure(ctx, what, it, them),
            // Digs and exiled piles (`piles.rs`).
            P::ExilePermanentsPerMutation
            | P::ExileUntilNonlandPermanent
            | P::GuildFeud
            | P::OwnerShufflesFindsName
            | P::ExileTopsPlayOne
            | P::ExileTopsCollected
            | P::ExileCheapCreaturesUntil
            | P::CastExiledCreatureFree
            | P::HatchOneOfThree
            | P::PrisonImprint
            | P::MemoryTokens
            | P::CountersOnKin
            | P::SearchTheCity
            | P::ExileOneOpposing
            | P::UntapYoursTapTheirs
            | P::PowerDamageByItsController
            | P::EachPaysLifeInTurns
            | P::NoteCreatureType
            | P::ReturnBothUnderYou
            | P::ThoseCounterKindsOn => self.piles_procedure(ctx, what, it, them),
            // Each player.
            P::HandAndPermanentsRedrawn => self.hand_and_permanents_redrawn(),
            P::PermanentsRerevealed => self.permanents_rerevealed(),
            P::RevealPerNonland => self.reveal_per_nonland(),
            P::EachDoomCounter
            | P::DiscardsOfOthersChoice
            | P::SearchThenTheyName
            | P::EachDestroysFourLands
            | P::LandsControllerMovesAura
            | P::ExileUnchosenCreatures
            | P::RevealRandomDiscardNamed
            | P::RandomDiscardUnlessLife
            | P::PlainsForDifference
            | P::TapAndLoseLandUnlessPaid
            | P::RandomHost
            | P::DrawUnlessAttacked
            | P::ReturnAttachedToFoes
            | P::CurseMovesOn
            | P::TwoPilesOpponentChooses
            | P::FlipChosenNumber
            | P::CopyThenReselectAtRandom
            | P::OpponentMayTakeCreature
            | P::PlainsSparedByTapping
            | P::EachMayCounterThenPeace
            | P::TakesThisCard => self.choice_procedure(ctx, what, &named, it, them),
            P::EquippedOrVecna => self.equipped_or_vecna(ctx),
            P::CastLesserSharingType
            | P::CastFromAnyGraveyard
            | P::PayThenDig
            | P::PlayExiledFree
            | P::PlayTopWithinDamage
            | P::ShuffleInOutside
            | P::CopyEnchantedCard
            | P::CopyThoseTwice => self.casts_procedure(ctx, what),
            P::NameThenReveal => self.name_then_reveal(ctx),
            P::ExtraTurnContest => self.extra_turn_contest(),
            P::EachDigsLandAndSpell => {
                for p in self.in_turn_order() {
                    let top = self.look_at(p, p, 5);
                    let land = self.pick_one(p, &top, true, Characteristics::is_land);
                    let rest: Vec<ObjId> =
                        top.iter().copied().filter(|c| Some(*c) != land).collect();
                    let spell = self.pick_one(p, &rest, true, |c| instant_or_sorcery(c.types));
                    for id in [land, spell].into_iter().flatten() {
                        self.reveal_in_library(id);
                        self.put_in_hand(id);
                    }
                    self.bottom_at_random(&top);
                }
            }
            P::Radiation => {
                // The intervening "if" (CR 603.4): with none left, nothing.
                if let Some(p) = them {
                    let n = self.player(p).rad;
                    let nonland = self.mill_seen(p, n).iter().filter(|c| !c.is_land()).count();
                    let nonland = u32::try_from(nonland).unwrap_or(u32::MAX);
                    if nonland > 0 {
                        self.lose_life(p, nonland);
                        self.remove_player_counters(p, PlayerCounter::Rad, nonland);
                    }
                }
            }
            P::KindsOntoThis => {
                let mine: Vec<ObjId> = self.permanents_of(me).collect();
                for k in self.counter_kinds_on(&mine) {
                    let opts = if k == CounterKind::PlusOnePlusOne {
                        vec![k]
                    } else {
                        vec![CounterKind::PlusOnePlusOne, k]
                    };
                    if let Some(k) = self.pick_kind(ctx, &opts, "put a", true)
                        && self.is_in(ctx.source, Zone::Battlefield)
                    {
                        self.add_counters(ctx.source, k, 1);
                    }
                }
            }
            P::KindsOntoEither => {
                let mine: Vec<ObjId> = self.creatures_of(me).collect();
                let tokens: Vec<ObjId> = ctx.created_tokens.iter().copied().collect();
                for k in self.counter_kinds_on(&mine) {
                    let there = self.still_in(&tokens, Zone::Battlefield);
                    if let Some(t) = self.pick_from(me, &there) {
                        self.add_counters(t, k, 1);
                    }
                }
            }
            P::MoveMissingKinds => {
                if let Some(from) = it.filter(|c| self.is_in(*c, Zone::Battlefield))
                    && self.is_in(ctx.source, Zone::Battlefield)
                {
                    let have = self.counter_kinds_on(&[ctx.source]);
                    for k in self.counter_kinds_on(&[from]) {
                        if !have.contains(&k) {
                            self.move_one_counter(from, ctx.source, k);
                        }
                    }
                }
            }
            P::MoveSomeOnto => {
                // The counters are chosen first, then moved together (CR
                // 122.5): Hardened Scales adds one, not one for each.
                let mut picked: Vec<(CounterKind, u32)> = Vec::new();
                let mut moved = false;
                if let Some(to) = it.filter(|c| self.is_in(*c, Zone::Battlefield))
                    && self.is_in(ctx.source, Zone::Battlefield)
                {
                    loop {
                        let left: Vec<CounterKind> = self
                            .counter_kinds_on(&[ctx.source])
                            .into_iter()
                            .filter(|k| {
                                let taken = picked.iter().find(|(p, _)| p == k).map_or(0, |e| e.1);
                                self.objects[ctx.source].counters(*k) > taken
                            })
                            .collect();
                        let Some(k) = self.pick_kind(ctx, &left, "move a", !picked.is_empty())
                        else {
                            break;
                        };
                        match picked.iter_mut().find(|(p, _)| *p == k) {
                            Some(e) => e.1 += 1,
                            None => picked.push((k, 1)),
                        }
                    }
                    for (k, n) in picked {
                        moved |= self.move_counters_of(ctx.source, to, k, n);
                    }
                }
                ctx.did = moved;
            }
            P::ChosenKindOntoOthers => {
                let with: Vec<ObjId> = self
                    .creatures_of(me)
                    .filter(|c| !self.counter_kinds_on(&[*c]).is_empty())
                    .collect();
                if let Some(c) = self.pick_from(me, &with) {
                    let kinds = self.counter_kinds_on(&[c]);
                    if let Some(k) = self.pick_kind(ctx, &kinds, "put a", false) {
                        let others: Vec<ObjId> =
                            self.creatures_of(me).filter(|x| *x != c).collect();
                        for x in others {
                            self.add_counters(x, k, 1);
                        }
                    }
                }
            }
            P::RemoveOrAddChosen => {
                if let Some(c) = it {
                    let kinds = self.counter_kinds_on(&[c]);
                    if let Some(k) = self.pick_kind(ctx, &kinds, "choose a", false) {
                        self.counter_off_or_on(ctx, c, k);
                    }
                }
            }
            P::AnotherOnEachNonSaga => {
                let all: Vec<ObjId> = self
                    .battlefield
                    .iter()
                    .copied()
                    .filter(|c| {
                        self.characteristics(*c)
                            .is_some_and(|k| !k.has_subtype(Subtype::SAGA))
                    })
                    .collect();
                let mut chosen = Vec::new();
                for c in all {
                    let kinds = self.counter_kinds_on(&[c]);
                    if let Some(k) = self.pick_kind(ctx, &kinds, "put another", true) {
                        chosen.push((c, k));
                    }
                }
                for (c, k) in chosen {
                    self.add_counters(c, k, 1);
                }
            }
            P::MoveAllPlusOnesHere => {
                let from: Vec<ObjId> = self
                    .battlefield
                    .iter()
                    .copied()
                    .filter(|c| {
                        *c != ctx.source
                            && self.characteristics(*c).is_some_and(|k| k.is_creature())
                    })
                    .collect();
                if self.is_in(ctx.source, Zone::Battlefield) {
                    let one = CounterKind::PlusOnePlusOne;
                    let mut total = 0;
                    let had = self.objects[ctx.source].counters(one);
                    let each: Vec<(ObjId, u32)> = from
                        .iter()
                        .map(|c| (*c, self.objects[*c].counters(one)))
                        .collect();
                    total += each.iter().map(|(_, n)| n).sum::<u32>();
                    self.add_counters(ctx.source, one, total);
                    // CR 122.5: one that can't be put there stays.
                    if self
                        .objects
                        .get(ctx.source)
                        .is_some_and(|o| o.counters(one) > had)
                    {
                        for (c, n) in each {
                            if n > 0 {
                                self.remove_counters(c, one, n);
                            }
                        }
                    }
                }
            }
            P::ShareOutPlusOnes => {
                // How many go where is chosen first (its ruling); each
                // creature then gets its counters together (CR 122.5), so
                // Hardened Scales adds one for it.
                let one = CounterKind::PlusOnePlusOne;
                if !self.is_in(ctx.source, Zone::Battlefield) {
                    return;
                }
                let others: Vec<ObjId> = self
                    .battlefield
                    .iter()
                    .copied()
                    .filter(|c| {
                        *c != ctx.source
                            && self.characteristics(*c).is_some_and(|k| k.is_creature())
                    })
                    .collect();
                let mut shares: Vec<(ObjId, u32)> = Vec::new();
                for _ in 0..self.objects[ctx.source].counters(one) {
                    let Some(to) = self.pick_or_stop(me, &others, Choice::Done) else {
                        break;
                    };
                    match shares.iter_mut().find(|(c, _)| *c == to) {
                        Some(e) => e.1 += 1,
                        None => shares.push((to, 1)),
                    }
                }
                for (to, n) in shares {
                    self.move_counters_of(ctx.source, to, one, n);
                }
            }
            P::EtrataHit => {
                if let Some(c) = it.filter(|c| self.is_in(*c, Zone::Battlefield)) {
                    let card = self.move_object(c, Zone::Exile, false);
                    // `add_counters` is for permanents.
                    if let Some(o) = self.objects.get_mut(card).filter(|o| o.zone == Zone::Exile) {
                        o.add_counters(CounterKind::Hit, 1);
                        self.bump();
                    }
                }
                if let Some(p) = ctx.trigger_player {
                    let marked = self
                        .player(p)
                        .exile
                        .iter()
                        // An exiled token, there until state-based actions
                        // are checked, is no card (its ruling).
                        .filter(|c| {
                            let o = &self.objects[**c];
                            o.kind == ObjKind::Card && o.counters(CounterKind::Hit) > 0
                        })
                        .count();
                    if marked >= 3 {
                        self.lose_by_effect(p);
                    }
                }
                // Once she has left the battlefield she stays where she
                // went (CR 400.7), but her owner shuffles all the same (her
                // ruling, CR 701.24c).
                let owner = self
                    .objects
                    .get(ctx.source)
                    .or_else(|| self.lki.get(&ctx.source).map(|l| &l.object))
                    .map(|o| o.owner);
                if self.is_in(ctx.source, Zone::Battlefield) {
                    self.move_object(ctx.source, Zone::Library, false);
                }
                if let Some(owner) = owner {
                    self.shuffle_library(owner);
                }
            }
            P::ExilePerDespair => {
                let n = self
                    .objects
                    .get(ctx.source)
                    .or_else(|| self.lki.get(&ctx.source).map(|l| &l.object))
                    .map_or(0, |o| o.counters(CounterKind::Despair));
                // CR 101.4: every choice, then all of them at once.
                let mut gone = Vec::new();
                for p in self.in_turn_order() {
                    let mut from: Vec<ObjId> = self.permanents_of(p).collect();
                    from.extend(self.player(p).hand.iter().copied());
                    gone.extend(self.pick_exactly(p, from, n as usize));
                }
                self.move_all(gone, Zone::Exile);
            }
            P::WheelOfPotential => {
                let paid = ctx.x;
                let mut mine = Vec::new();
                // All decide in turn order, then all who chose to exile
                // their hands, then they draw (CR 101.4, its ruling).
                let mut takers = self.in_turn_order();
                takers.retain(|p| self.asks_may(*p, ctx));
                for &p in &takers {
                    for card in self.player(p).hand.clone() {
                        let new = self.move_object(card, Zone::Exile, false);
                        if self.is_in(new, Zone::Exile) && self.objects[new].owner == me {
                            mine.push(new);
                        }
                    }
                }
                for &p in &takers {
                    self.draw_cards_by(p, paid as usize);
                }
                if paid >= 7 {
                    for c in mine {
                        self.may_play(
                            ctx,
                            c,
                            crate::card::PlayUntil::EndOfYourNextTurn,
                            false,
                            false,
                        );
                    }
                }
            }
            P::ExileUntilNonlandSuspend => {
                while let Some(top) = self.player(me).library.last().copied() {
                    let land = self.card_chars(top).is_land();
                    let new = self.move_object(top, Zone::Exile, false);
                    if !land {
                        self.make_suspended(new, 2);
                        break;
                    }
                }
            }
            P::RevealUntilThreeSuspend => {
                let (seen, hit) = self.reveal_until_three(me);
                if let Some(c) = hit {
                    let new = self.move_object(c, Zone::Exile, false);
                    self.make_suspended(new, 3);
                }
                self.bottom_at_random(&seen);
            }
            P::GraveyardsShuffleThree => self.graveyards_shuffle_three(me),
            P::CreaturesReplaced => self.creatures_replaced(),
            P::DiscardSharedType => self.discard_shared_type(me),
            P::DiscardCreatureOrLose => {
                let ps = self.in_turn_order();
                let gone = self.each_discards_one(&ps);
                for p in ps {
                    if !gone.iter().any(|(q, c, _)| *q == p && c.is_creature()) {
                        self.lose_life(p, 4);
                    }
                }
            }
            P::DiscardGreatestLoses => {
                let ps: Vec<PlayerId> = self
                    .in_turn_order()
                    .into_iter()
                    .filter(|p| *p != me)
                    .collect();
                let gone = self.each_discards_one(&ps);
                let most = gone.iter().map(|(_, _, mv)| *mv).max().unwrap_or(0);
                for (p, _, mv) in gone {
                    if mv == most {
                        self.lose_life(p, mv);
                    }
                }
            }
            P::EachDiscardsAnyDraws => {
                // CR 101.4: every choice, then every discard.
                let mut picks = Vec::new();
                for p in self.in_turn_order() {
                    let hand = self.player(p).hand.clone();
                    picks.push((p, self.pick_any(p, hand, usize::MAX)));
                }
                for (p, cards) in &picks {
                    for c in cards {
                        self.discard_card(*p, *c);
                    }
                }
                for (p, cards) in picks {
                    self.draw_cards_by(p, cards.len());
                }
            }
            P::EachDrawsPerCreatureCard => {
                let counts: Vec<(PlayerId, usize)> = self
                    .in_turn_order()
                    .into_iter()
                    .map(|p| (p, self.creature_cards_in_graveyard(p)))
                    .collect();
                for (p, n) in counts {
                    self.draw_cards_by(p, n);
                }
            }
            P::OthersMayDrawThree => {
                for p in self.in_turn_order() {
                    if p != me {
                        let n = self.pick_number(p, ctx, 0, 3);
                        self.draw_cards_by(p, n);
                    }
                }
            }
            P::JarExile => {
                let ps = self.in_turn_order();
                for p in &ps {
                    for card in self.player(*p).hand.clone() {
                        let new = self.move_object(card, Zone::Exile, false);
                        if self.is_in(new, Zone::Exile) {
                            self.link_exile(ctx.source, new, false);
                            self.turn_face_down_in_exile(new, crate::card::ExileFace::Down, *p);
                        }
                    }
                }
                for p in ps {
                    self.draw_cards_by(p, 7);
                }
            }
            P::JarReturn => {
                // "each card they exiled this way": by the resolution that
                // made this delayed trigger, not another of the same
                // source's (CR 607.2a; a copy of the ability).
                let back: Vec<ObjId> = (ctx.trigger_amount as usize)
                    .checked_sub(1)
                    .and_then(|i| self.remembered_exiles.get(i))
                    .map_or_else(Vec::new, |g| g.to_vec());
                for p in self.in_turn_order() {
                    for card in self.player(p).hand.clone() {
                        self.discard_card(p, card);
                    }
                    for card in &back {
                        if self.is_in(*card, Zone::Exile) && self.objects[*card].owner == p {
                            self.put_in_hand(*card);
                        }
                    }
                }
            }
            P::ManifestTwoFromHands => self.manifest_two_from_hands(me, &named),
            // Searches.
            P::SearchSameNamesFive => {
                let mine: Vec<ObjId> = self.permanents_of(me).collect();
                let five = self.pick_exactly(me, mine, 5);
                self.search_same_names(me, me, &five, false, true);
            }
            P::SearchSameNamesCreatures => {
                let mine: Vec<ObjId> = self.creatures_of(me).collect();
                self.search_same_names(me, me, &mine, true, false);
            }
            P::SearchSameNamesTheirs => {
                if let Some(p) = them {
                    let theirs: Vec<ObjId> = self
                        .permanents_of(p)
                        .filter(|id| {
                            self.objects[*id].tapped
                                && self.characteristics(*id).is_some_and(|c| !c.is_land())
                        })
                        .collect();
                    self.search_same_names(me, p, &theirs, false, false);
                }
            }
            P::SearchThreeSameName => {
                let found = match it.and_then(|id| self.characteristics(id)) {
                    Some(n) if n.name != crate::card::NameId::NONE => {
                        let pool = std::sync::Arc::clone(&self.pool);
                        self.search_some(me, me, 3, |c| pool.shares_name(c.name, n.name))
                    }
                    _ => {
                        self.note_search(me, me);
                        Vec::new()
                    }
                };
                self.reveal_into_hand(found);
                self.shuffle_library(me);
            }
            P::ControllerSearchesSameName => {
                let Some(l) = ctx.trigger_obj.and_then(|o| self.lki.get(&o)) else {
                    return;
                };
                let (p, name) = (l.object.controller, l.characteristics.name);
                // One who can't search can't choose to, and doesn't shuffle.
                if self.search_cap(p, p) > 0 && self.asks_may(p, ctx) {
                    let found = if name == crate::card::NameId::NONE {
                        self.note_search(p, p);
                        Vec::new()
                    } else {
                        let pool = std::sync::Arc::clone(&self.pool);
                        self.search_some(p, p, 1, |c| pool.shares_name(c.name, name))
                    };
                    self.enter_all(found.into_iter().map(|c| (c, p)).collect(), false);
                    self.shuffle_library(p);
                }
            }
            P::SearchBasicOrEnterprise => self.search_basic_or_enterprise(me),
            P::SearchEachBasicType => {
                self.note_search(me, me);
                let mut found: Vec<ObjId> = Vec::new();
                for color in Color::ALL {
                    let land = Subtype::basic(color);
                    let cands: Vec<ObjId> = self
                        .searchable(me, me)
                        .into_iter()
                        .filter(|c| !found.contains(c))
                        .collect();
                    found.extend(self.pick_one(me, &cands, true, |c| {
                        c.is_land() && c.subtypes.contains(&land)
                    }));
                }
                self.enter_all(found.into_iter().map(|c| (c, me)).collect(), false);
                self.shuffle_library(me);
            }
            P::SearchInstantCast => {
                self.note_search(me, me);
                let cands: Vec<ObjId> = self
                    .searchable(me, me)
                    .into_iter()
                    .filter(|c| {
                        let k = self.card_chars(*c);
                        k.types.contains(CardType::Instant)
                            && k.colors
                                .intersects(ColorSet::of([Color::Red, Color::White]))
                            && self.mana_value(&self.objects[*c]) <= 4
                    })
                    .collect();
                let found = self.pick_or_stop(me, &cands, Choice::Done);
                self.shuffle_library(me);
                // Cast as the resolution finishes (CR 608.2g), from the
                // library; one that can't be cast stays there.
                if let Some(c) = found {
                    ctx.created = Some(c);
                    self.cast_free(
                        ctx,
                        Some(Recipient::CreatedObject),
                        None,
                        None,
                        false,
                        crate::card::CastFreeMore {
                            from: crate::card::CastFreeFrom::Library,
                            ..crate::card::CastFreeMore::default()
                        },
                    );
                }
            }
            P::ExileSevenFromLibrary => {
                if let Some(p) = them {
                    for c in self.search_some(me, p, 7, |_| true) {
                        self.move_object(c, Zone::Exile, false);
                    }
                    self.shuffle_library(p);
                }
            }
            P::KeepFiveOfLibrary => {
                self.note_search(me, me);
                let mut all = self.searchable(me, me);
                all.extend(self.player(me).graveyard.iter().rev());
                let keep = self.pick_in_order(me, all, 5);
                let rest: Vec<ObjId> = self
                    .player(me)
                    .library
                    .iter()
                    .chain(&self.player(me).graveyard)
                    .copied()
                    .filter(|c| !keep.contains(c))
                    .collect();
                for c in rest {
                    self.move_object(c, Zone::Exile, false);
                }
                // Chosen from the top down.
                self.stack_on_top(me, me, keep);
                let life = u32::try_from(self.player(me).life).unwrap_or(0);
                self.lose_life(me, life.div_ceil(2));
            }
            P::ExileWithBasicReturn => self.exile_with_basic_return(me, it),
            P::HandReplaced | P::HandReplacedThe => {
                let Some(p) = them else { return };
                let hand = self.player(p).hand.clone();
                let n = hand.len();
                // The player orders them; the shuffle makes that moot.
                for c in hand {
                    self.move_object(c, Zone::Library, true);
                }
                self.note_search(me, p);
                let cands = self.searchable(me, p);
                let found = self.pick_exactly(me, cands, n);
                for c in found {
                    // The searcher saw it.
                    self.objects[c].revealed |= 1 << me.index().min(7);
                    self.put_in_hand(c);
                }
                self.shuffle_library(p);
            }
            // The controller's library and hand.
            P::LibraryFromExile => {
                let owned: Vec<ObjId> = self
                    .objects
                    .iter()
                    .filter(|(_, o)| {
                        o.zone == Zone::Exile
                            && o.kind == ObjKind::Card
                            && o.owner == me
                            && !o.exiled_face_down()
                    })
                    .map(|(id, _)| id)
                    .collect();
                let chosen = self.pick_any(me, owned, 7);
                for c in self.player(me).library.clone().into_iter().rev() {
                    self.move_object(c, Zone::Exile, false);
                }
                self.stack_on_top(me, me, chosen);
            }
            P::DigColorPairs => {
                let top = self.reveal_top_of(me, 10);
                let mut taken: Vec<ObjId> = Vec::new();
                for (i, a) in Color::ALL.into_iter().enumerate() {
                    for b in Color::ALL.into_iter().skip(i + 1) {
                        let pair = ColorSet::of([a, b]);
                        taken.extend(self.pick_one(me, &top, false, |c| c.colors == pair));
                    }
                }
                for c in taken {
                    self.put_in_hand(c);
                }
                self.bottom_at_random(&top);
            }
            P::DigCastTypes => {
                let mut cast = TypeSet::default();
                for s in self.casts_this_turn() {
                    if s.caster == me && !s.chars.is_creature() {
                        cast = cast.union(s.chars.types);
                    }
                }
                let top = self.reveal_top_of(me, 5);
                let mut taken: Vec<ObjId> = Vec::new();
                for t in cast.iter() {
                    let left: Vec<ObjId> =
                        top.iter().copied().filter(|c| !taken.contains(c)).collect();
                    taken.extend(self.pick_one(me, &left, true, |c| c.types.contains(t)));
                }
                for c in taken {
                    self.put_in_hand(c);
                }
                self.bottom_at_random(&top);
            }
            P::DigParty => {
                let top = self.look_at(me, me, 4);
                let mut taken: Vec<ObjId> = Vec::new();
                for name in ["Cleric", "Rogue", "Warrior", "Wizard"] {
                    let Some(s) = self.pool.subtype_lookup(name) else {
                        continue;
                    };
                    let left: Vec<ObjId> =
                        top.iter().copied().filter(|c| !taken.contains(c)).collect();
                    taken.extend(self.pick_one(me, &left, true, |c| c.has_subtype(s)));
                }
                self.reveal_into_hand(taken);
                self.bottom_at_random(&top);
            }
            P::DigLandAndElf => {
                let top = self.reveal_top_of(me, 6);
                let land = self.pick_one(me, &top, true, Characteristics::is_land);
                let elf = self.pool.subtype_lookup("Elf");
                let left: Vec<ObjId> = top.iter().copied().filter(|c| Some(*c) != land).collect();
                let elf = self.pick_one(me, &left, true, |c| elf.is_some_and(|e| c.has_subtype(e)));
                self.enter_all(land.into_iter().map(|c| (c, me)).collect(), true);
                if let Some(c) = elf {
                    self.put_in_hand(c);
                }
                self.bottom_at_random(&top);
            }
            P::DigPermanentTwoWays => {
                let top = self.reveal_top_of(me, 6);
                if let Some(c) = self.pick_one(me, &top, true, |c| c.types.is_permanent_type()) {
                    self.put_onto_battlefield_with(
                        c,
                        me,
                        Enter {
                            counters: Some((CounterKind::Indestructible, 1)),
                            ..Enter::default()
                        },
                    );
                }
                let left = self.still_in(&top, Zone::Library);
                if let Some(c) = self.pick_one(me, &left, true, |c| c.types.is_permanent_type()) {
                    self.put_in_hand(c);
                }
                for c in self.still_in(&top, Zone::Library) {
                    self.move_object(c, Zone::Graveyard, false);
                }
            }
            P::DigSmelted => {
                let most = self.sacrificed_last().map_or(0, |(_, mv)| mv);
                let top = self.reveal_top_of(me, 8);
                let mut taken: Vec<ObjId> = Vec::new();
                let mut used = 0;
                for _ in 0..2 {
                    let left: Vec<ObjId> = top
                        .iter()
                        .copied()
                        .filter(|c| {
                            !taken.contains(c) && used + self.mana_value(&self.objects[*c]) <= most
                        })
                        .collect();
                    let Some(c) = self.pick_one(me, &left, true, |c| {
                        c.types.contains(CardType::Artifact) && !c.is_creature()
                    }) else {
                        break;
                    };
                    used += self.mana_value(&self.objects[c]);
                    taken.push(c);
                }
                self.enter_all(taken.into_iter().map(|c| (c, me)).collect(), false);
                self.bottom_at_random(&top);
            }
            P::RevealPowerKeepOne => {
                let n = self
                    .sacrificed_last()
                    .map_or(0, |(c, _)| usize::try_from(c.power).unwrap_or(0));
                let top = self.reveal_top_of(me, n);
                if let Some(c) = self.pick_one(me, &top, false, |_| true) {
                    self.put_in_hand(c);
                }
                for c in self.still_in(&top, Zone::Library) {
                    self.move_object(c, Zone::Exile, false);
                }
            }
            P::SacrificeLandsDig => self.sacrifice_lands_dig(me),
            P::RevealUntilDoubleBase => self.reveal_until_double_base(ctx),
            P::TopBisonCreatureOrElse => self.top_bison_creature_or_else(ctx),
            P::HandLandsThenDiscard => {
                if !self.asks_may(me, ctx) {
                    ctx.did = false;
                    return;
                }
                self.reveal_hand(me);
                let lands: Vec<(ObjId, PlayerId)> = self
                    .player(me)
                    .hand
                    .iter()
                    .copied()
                    .filter(|c| self.card_chars(*c).is_land())
                    .map(|c| (c, me))
                    .collect();
                self.enter_all(lands, false);
                for c in self.player(me).hand.clone() {
                    self.discard_card(me, c);
                }
            }
            P::DiscardHandReturnThree => self.discard_hand_return_three(me),
            P::DrawFourKeepX => {
                self.draw_cards_by(me, 4);
                let hand = self.player(me).hand.clone();
                let keep = self.pick_exactly(me, hand.clone(), ctx.x as usize);
                for c in hand {
                    if !keep.contains(&c) {
                        self.discard_card(me, c);
                    }
                }
            }
            P::DrawThreePutTwoSameEnd => {
                self.draw_cards_by(me, 3);
                let hand = self.player(me).hand.clone();
                let two = self.pick_in_order(me, hand, 2);
                let def = self.source_def(ctx);
                // `accept` the top.
                let top = self.choose_mid(
                    me,
                    DecisionKind::TopOrBottom { def },
                    vec![Choice::Accept, Choice::Decline],
                ) == 0;
                // The first chosen lies above the second.
                if top {
                    self.stack_on_top(me, me, two);
                } else {
                    for c in two {
                        self.move_object(c, Zone::Library, false);
                    }
                }
            }
            P::DiscardAnySearchBasics => {
                let hand = self.player(me).hand.clone();
                let gone = self.pick_any(me, hand, usize::MAX);
                for c in &gone {
                    self.discard_card(me, *c);
                }
                let found = self.search_some(me, me, gone.len(), |c| {
                    c.is_land() && c.supertypes.contains(Supertype::Basic)
                });
                self.reveal_into_hand(found);
                self.shuffle_library(me);
            }
            P::ReturnPerSacrificedColor => {
                let n = self
                    .sacrificed_last()
                    .map_or(0, |(c, _)| c.colors.count() as usize);
                let cards = self.player(me).graveyard.clone();
                for c in self.pick_any(me, cards, n) {
                    self.put_in_hand(c);
                }
            }
            P::DrawPerNegativePower => {
                let n = self
                    .battlefield
                    .iter()
                    .filter(|id| {
                        self.characteristics(**id)
                            .is_some_and(|c| c.is_creature() && c.power < 0)
                    })
                    .count();
                self.draw_cards_by(me, n);
            }
            P::DrawLosePerCreatureCard => {
                if let Some(p) = them {
                    let n = self.creature_cards_in_graveyard(p);
                    self.draw_cards_by(me, n);
                    self.lose_life(me, u32::try_from(n).unwrap_or(u32::MAX));
                }
            }
            P::ExilePerLifeLost => {
                // One at a time (CR 608.2d), from any of the three.
                for _ in 0..ctx.trigger_amount {
                    let ps = self.player(me);
                    let mut from: Vec<ObjId> = ps.graveyard.clone();
                    from.extend(&ps.hand);
                    from.extend(self.permanents_of(me));
                    let Some(c) = self.pick_one(me, &from, false, |_| true) else {
                        break;
                    };
                    self.move_object(c, Zone::Exile, false);
                    // An answer not given yet: the rest waits for it.
                    if self.mid.pending.is_some() {
                        break;
                    }
                }
            }
            // Another player's hand and library.
            P::NameAndNumber => {
                let Some(p) = them else { return };
                let def = self.source_def(ctx);
                let name = self.choose_kind(
                    me,
                    ChoiceKind::CardName {
                        nonland: true,
                        look: false,
                    },
                    def,
                );
                let n = self.pick_number(me, ctx, 1, 99);
                for c in self.player(p).library.clone() {
                    self.reveal_in_library(c);
                }
                let have = self
                    .player(p)
                    .library
                    .iter()
                    .filter(|c| self.has_chosen_name(**c, name))
                    .count();
                if have == n {
                    self.deal_damage(ctx.source, Target::Player(p), 8, false);
                }
                self.shuffle_library(p);
            }
            P::TakeFromTheirTopX => {
                let Some(p) = them else { return };
                let top = self.reveal_top_of(p, ctx.x as usize);
                let small: Vec<ObjId> = top
                    .iter()
                    .copied()
                    .filter(|c| self.mana_value(&self.objects[*c]) <= ctx.x)
                    .collect();
                if let Some(c) = self.pick_one(me, &small, true, |c| {
                    c.types.is_permanent_type() && !c.is_land()
                }) {
                    ctx.created = Some(self.put_onto_battlefield(c, me));
                }
                self.bottom_at_random(&top);
            }
            P::HandExiledInTurns => {
                let Some(p) = them else { return };
                self.reveal_hand(p);
                let hand = self.player(p).hand.clone();
                let mut left = hand;
                let (mut theirs, mut others) = (Vec::new(), Vec::new());
                while !left.is_empty() {
                    for (chooser, pile) in [(p, &mut theirs), (me, &mut others)] {
                        if let Some(c) = self.pick_one(chooser, &left, false, |_| true) {
                            left.retain(|x| *x != c);
                            pile.push(self.move_object(c, Zone::Exile, false));
                        }
                    }
                }
                for (pile, to) in [(theirs, Zone::Hand), (others, Zone::Graveyard)] {
                    for c in pile {
                        if self.is_in(c, Zone::Exile) {
                            self.move_object(c, to, false);
                        }
                    }
                }
            }
            P::RevealUntilArtifactOrX => {
                let Some(p) = them else { return };
                let mut seen = Vec::new();
                let mut found = None;
                for c in self.top_of(p, ctx.x as usize) {
                    self.reveal_in_library(c);
                    seen.push(c);
                    if self.card_chars(c).types.contains(CardType::Artifact) {
                        found = Some(c);
                        break;
                    }
                }
                if let Some(c) = found {
                    self.put_onto_battlefield(c, me);
                    if self.is_in(ctx.source, Zone::Battlefield)
                        && self.objects[ctx.source].controller == me
                    {
                        self.sacrifice(ctx.source);
                    }
                }
                for c in self.still_in(&seen, Zone::Library) {
                    if Some(c) != found {
                        self.move_object(c, Zone::Graveyard, false);
                    }
                }
            }
            P::NameThenRevealUntil => {
                let Some(p) = them else { return };
                let def = self.source_def(ctx);
                let name = self.choose_kind(
                    me,
                    ChoiceKind::CardName {
                        nonland: false,
                        look: false,
                    },
                    def,
                );
                let mut seen = Vec::new();
                let mut found = false;
                for c in self.top_of(p, usize::MAX) {
                    self.reveal_in_library(c);
                    if self.has_chosen_name(c, name) {
                        found = true;
                        break;
                    }
                    seen.push(c);
                }
                if found {
                    // The named card is left on top.
                    for c in seen {
                        self.move_object(c, Zone::Graveyard, false);
                    }
                } else {
                    self.shuffle_library(p);
                }
            }
            P::HandOrTopToBottom => {
                let Some(p) = them else { return };
                self.reveal_hand(p);
                let mut cards = self.reveal_top_of(p, 1);
                cards.extend(&self.player(p).hand);
                if let Some(c) = self.pick_one(me, &cards, false, |_| true) {
                    self.move_object(c, Zone::Library, false);
                }
            }
            P::TheirTopThreeExileAny => {
                let Some(p) = them else { return };
                let top = self.look_at(me, p, 3);
                for c in self.pick_any(me, top.clone(), 3) {
                    self.move_object(c, Zone::Exile, false);
                }
                let rest = self.still_in(&top, Zone::Library);
                let rest = self.put_in_order(me, rest);
                self.stack_on_top(me, p, rest);
            }
            P::TheirTopFiveBottomAny => {
                let Some(p) = them else { return };
                let top = self.look_at(me, p, 5);
                let down = self.pick_any(me, top.clone(), 5);
                let up: Vec<ObjId> = top.into_iter().filter(|c| !down.contains(c)).collect();
                let bit = 1u8 << me.index().min(7);
                // Nor does the owner know which of them stayed on top.
                if !down.is_empty() {
                    for c in &up {
                        self.objects[*c].revealed &= bit;
                    }
                }
                for c in down {
                    let new = self.move_object(c, Zone::Library, false);
                    if let Some(o) = self.objects.get_mut(new) {
                        o.revealed |= bit;
                    }
                }
                let up = self.put_in_order(me, up);
                self.stack_on_top(me, p, up);
            }
            P::TopThreeKeepOne => {
                let Some(p) = them else { return };
                let top = self.look_at(p, p, 3);
                let keep = self.pick_one(p, &top, false, |_| true);
                for c in top {
                    if Some(c) != keep {
                        self.move_object(c, Zone::Exile, false);
                    }
                }
            }
            P::ReturnOneOfEach => {
                let Some(p) = them else { return };
                for t in [
                    CardType::Creature,
                    CardType::Artifact,
                    CardType::Enchantment,
                    CardType::Land,
                ] {
                    let cands: Vec<ObjId> = self
                        .permanents_of(p)
                        .filter(|id| {
                            self.characteristics(*id)
                                .is_some_and(|c| c.types.contains(t))
                        })
                        .collect();
                    if let Some(c) = self.pick_from(p, &cands) {
                        self.put_in_hand(c);
                    }
                }
            }
            P::DiscardAnyStripHand => {
                let hand = self.player(me).hand.clone();
                let gone = self.pick_any(me, hand, usize::MAX);
                for c in &gone {
                    self.discard_card(me, *c);
                }
                if let Some(p) = them {
                    self.reveal_hand(p);
                    let cands: Vec<ObjId> = self
                        .player(p)
                        .hand
                        .iter()
                        .copied()
                        .filter(|c| !self.card_chars(*c).is_land())
                        .collect();
                    for c in self.pick_exactly(me, cands, gone.len()) {
                        self.discard_card(p, c);
                    }
                }
            }
            P::StripXFromHand | P::StripVersesFromHand => {
                let Some(p) = them else { return };
                let up_to = what == P::StripVersesFromHand;
                let n = if up_to {
                    // Sacrificed for its cost: as it last existed.
                    self.objects
                        .get(ctx.source)
                        .filter(|o| o.zone == Zone::Battlefield)
                        .or_else(|| self.lki.get(&ctx.source).map(|l| &l.object))
                        .map_or(0, |o| o.counters(CounterKind::Verse))
                } else {
                    ctx.x
                };
                let hand = self.player(p).hand.clone();
                let bit = 1u8 << me.index().min(7);
                for c in &hand {
                    self.objects[*c].revealed |= bit;
                }
                let picks = if up_to {
                    self.pick_any(me, hand, n as usize)
                } else {
                    self.pick_exactly(me, hand, n as usize)
                };
                for c in picks {
                    self.discard_card(p, c);
                }
            }
            P::DiscardSacrificedColors => {
                let Some(p) = them else { return };
                self.reveal_hand(p);
                let colors = self
                    .sacrificed_last()
                    .map_or(ColorSet::default(), |(c, _)| c.colors);
                for c in self.player(p).hand.clone() {
                    if self.card_chars(c).colors.intersects(colors) {
                        self.discard_card(p, c);
                    }
                }
            }
            P::MillTwoRepeatColor => {
                let Some(p) = them else { return };
                // Bounded: a library that refills itself (Gaea's Blessing
                // waits; an Emrakul-like replacement doesn't exist here)
                // still ends at its size.
                for _ in 0..=self.player(p).library.len() {
                    let gone = self.mill_seen(p, 2);
                    // More than two with Bruvac: any two of them.
                    let shared = gone
                        .iter()
                        .enumerate()
                        .any(|(i, a)| gone[..i].iter().any(|b| a.colors.intersects(b.colors)));
                    if !shared {
                        break;
                    }
                }
            }
            P::MillUntilCreatureOrX => {
                let Some(p) = them else { return };
                let mut creatures = Vec::new();
                let mut put = 0;
                // A card that shuffles itself back in (Progenius) doesn't
                // stop it; one that always does would go on for ever.
                let mut back = 0;
                while put < ctx.x && creatures.is_empty() && back < 1000 {
                    let before = self.player(p).library.clone();
                    if before.is_empty() {
                        break;
                    }
                    self.mill(p, 1);
                    // Every card this one time milled: more than one with
                    // Bruvac the Grandiloquent (CR 614.1a).
                    let milled: Vec<ObjId> = before
                        .iter()
                        .rev()
                        .filter(|c| !self.objects.contains_key(**c))
                        .filter_map(|c| self.current_object(*c))
                        .collect();
                    if milled.iter().all(|c| self.is_in(*c, Zone::Library)) {
                        back += 1;
                        // An answer not given yet: the rest waits for it.
                        if self.mid.pending.is_some() {
                            break;
                        }
                    }
                    for c in milled {
                        if self.is_in(c, Zone::Graveyard) {
                            put += 1;
                            if self.card_chars(c).is_creature() {
                                creatures.push(c);
                            }
                        }
                    }
                }
                // "put one of them onto the battlefield".
                if let Some(c) = self.pick_from(me, &creatures) {
                    if self.is_in(ctx.source, Zone::Battlefield)
                        && self.objects[ctx.source].controller == me
                    {
                        self.sacrifice(ctx.source);
                    }
                    if self.is_in(c, Zone::Graveyard) {
                        ctx.created = Some(self.put_onto_battlefield(c, me));
                    }
                }
            }
            P::ExileFlashbackCards => {
                let Some(p) = them else { return };
                let cards = self
                    .player(p)
                    .graveyard
                    .iter()
                    .copied()
                    .filter(|c| self.has_flashback_now(*c))
                    .collect();
                self.move_all(cards, Zone::Exile);
            }
            P::TopGraveyardCreatureToLibrary => {
                if let Some(c) = them.and_then(|p| self.player(p).graveyard.last().copied())
                    && self.card_chars(c).is_creature()
                {
                    self.move_object(c, Zone::Library, true);
                }
            }
            // Every graveyard, and more.
            P::ExileNearlyAll => {
                let mut all: Vec<ObjId> = self
                    .battlefield
                    .iter()
                    .copied()
                    .filter(|id| {
                        self.characteristics(*id)
                            .is_some_and(|c| artifact_creature_land(c.types))
                    })
                    .collect();
                for p in self.in_turn_order() {
                    all.extend(&self.player(p).graveyard);
                    all.extend(&self.player(p).hand);
                }
                self.move_all(all, Zone::Exile);
            }
            P::ReturnAllZombieCards => {
                if let Some(z) = self.pool.subtype_lookup("Zombie") {
                    let cards = self.graveyard_cards(|c| c.has_subtype(z));
                    self.move_all(cards, Zone::Hand);
                }
            }
            P::ExileAllRelicCards => {
                let cards = self.graveyard_cards(|c| artifact_or_enchantment(c.types));
                self.move_all(cards, Zone::Exile);
            }
            P::ReturnAllRelicCards => {
                let cards = self.graveyard_cards(|c| artifact_or_enchantment(c.types));
                self.move_all(cards, Zone::Hand);
            }
            // What the resolution or the triggering object left.
            P::ExiledRevealShared => self.exiled_reveal_shared(),
            P::ControllerHandDownToFour => {
                let Some(p) = ctx.targets.iter().find_map(|t| match t {
                    Target::Object(id) => self
                        .objects
                        .get(*id)
                        .filter(|o| o.zone == Zone::Battlefield)
                        .map(|o| o.controller)
                        .or_else(|| self.lki.get(id).map(|l| l.object.controller)),
                    Target::Player(_) => None,
                }) else {
                    return;
                };
                let hand = self.player(p).hand.clone();
                let over = hand.len().saturating_sub(4);
                for c in self.pick_exactly(p, hand, over) {
                    self.move_object(c, Zone::Exile, false);
                }
            }
            P::CountersForMana => {
                if self.is_in(ctx.source, Zone::Battlefield) {
                    self.add_counters(ctx.source, CounterKind::PlusOnePlusOne, ctx.trigger_amount);
                }
            }
            P::FlipIfSevenLands => {
                // The hand stayed revealed until now (its ruling).
                self.reveal_hand(me);
                let lands = self
                    .player(me)
                    .hand
                    .iter()
                    .filter(|c| self.zone_characteristics(**c, &self.objects[**c]).is_land())
                    .count();
                if lands >= 7 && self.is_in(ctx.source, Zone::Battlefield) {
                    self.flip_now(ctx.source);
                }
            }
            P::FlipIfGraveyardEmpty => {
                // "that graveyard": the exiled card's owner's.
                let owner = ctx.targets.iter().find_map(|t| match t {
                    Target::Object(id) => self
                        .objects
                        .get(*id)
                        .map(|o| o.owner)
                        .or_else(|| self.lki.get(id).map(|l| l.object.owner)),
                    Target::Player(_) => None,
                });
                if owner.is_some_and(|p| self.player(p).graveyard.is_empty())
                    && self.is_in(ctx.source, Zone::Battlefield)
                {
                    self.flip_now(ctx.source);
                }
            }
            P::DrawIfPowerUnmatched => {
                let Some(id) = ctx.trigger_obj else { return };
                let now = self
                    .characteristics(id)
                    .filter(|_| self.is_in(id, Zone::Battlefield));
                let last = self.lki.get(&id);
                let Some((p, power)) = now
                    .map(|c| (self.objects[id].controller, c.power))
                    .or_else(|| last.map(|l| (l.object.controller, l.characteristics.power)))
                else {
                    return;
                };
                let greatest = self.battlefield.iter().all(|x| {
                    *x == id
                        || self
                            .characteristics(*x)
                            .is_none_or(|c| !c.is_creature() || c.power < power)
                });
                if greatest && self.asks_may(p, ctx) {
                    self.draw_n(p, 1);
                }
            }
            P::OtherSpellsUncounterable => {
                self.player_rule_effect(
                    ctx,
                    Recipient::You,
                    crate::card::PlayerRuleKind::SpellsUncounterable,
                );
            }
            P::EmptyHandsLoseTen => {
                for p in self.in_turn_order() {
                    if p != me && self.player(p).hand.is_empty() {
                        self.lose_life(p, 10);
                    }
                }
            }
            P::ReturnCreatureAndLand => {
                let cards = self.player(me).graveyard.clone();
                let creature = self.pick_one(me, &cards, true, Characteristics::is_creature);
                let rest: Vec<ObjId> = cards.into_iter().filter(|c| Some(*c) != creature).collect();
                let land = self.pick_one(me, &rest, true, Characteristics::is_land);
                for c in [creature, land].into_iter().flatten() {
                    self.put_in_hand(c);
                }
            }
            P::DanceWithCalamity => self.dance_with_calamity(ctx),
            P::ExileUntilLesserSpell => self.exile_until_lesser_spell(ctx),
            P::SearchRedSpellsAddSix => {
                self.note_search(me, me);
                let mut cards = self.player(me).graveyard.clone();
                cards.extend(self.searchable(me, me));
                cards.retain(|c| {
                    let k = self.card_chars(*c);
                    k.colors.contains(Color::Red) && instant_or_sorcery(k.types)
                });
                let found = self.pick_any(me, cards, usize::MAX);
                let mut exiled = Vec::new();
                for c in found {
                    exiled.push(self.move_object(c, Zone::Exile, false));
                }
                self.shuffle_library(me);
                for c in exiled {
                    self.may_cast_this_turn(ctx, c, false);
                }
                self.add_mana_effect(ctx, &[crate::mana::Mana::Colored(Color::Red); 6]);
            }
            P::ExileOneDiscardedCast => {
                // The cards of the batch still in the graveyard.
                let cards: Vec<ObjId> = self
                    .recipients(ctx, Recipient::BatchKept)
                    .into_iter()
                    .filter_map(|t| match t {
                        Target::Object(id) if self.is_in(id, Zone::Graveyard) => Some(id),
                        _ => None,
                    })
                    .collect();
                if let Some(c) = self.pick_one(me, &cards, true, |_| true) {
                    let new = self.move_object(c, Zone::Exile, false);
                    self.may_cast_this_turn(ctx, new, false);
                }
            }
            P::TurnExiledUpCounterNames => {
                let cards: Vec<ObjId> = self.exiled_by(ctx.source, ctx.lent).collect();
                let mut called = Vec::new();
                for c in cards {
                    if self.is_in(c, Zone::Exile) {
                        let o = &mut self.objects[c];
                        o.marks &= !crate::state::OBJ_FACE_DOWN_EXILE;
                        o.revealed = u8::MAX;
                        self.cbump();
                        let d = self.card_chars(c).def;
                        // A split card has both halves' called (CR 709.4a).
                        let halves = self.pool.get(d).name.split(" // ");
                        called.extend(halves.map(str::to_string));
                    }
                }
                for s in self.stack.clone() {
                    let spell = self.objects.get(s).is_some_and(|o| o.ability.is_none());
                    if spell
                        && self.characteristics(s).is_some_and(|c| {
                            let mut halves = self.pool.get(c.def).name.split(" // ");
                            halves.any(|h| called.iter().any(|n| n == h))
                        })
                    {
                        self.counter_spell(s, crate::card::CounteredTo::Graveyard, me);
                    }
                }
            }
            P::OpponentsExileFromHand => {
                // CR 610.3b: gone already, nothing is exiled.
                if self.not_left(ctx.source) {
                    let mut chosen = Vec::new();
                    for p in self.in_turn_order() {
                        if p != me {
                            let hand = self.player(p).hand.clone();
                            chosen.extend(self.pick_from(p, &hand));
                        }
                    }
                    for c in chosen {
                        let new = self.move_object(c, Zone::Exile, false);
                        if self.is_in(new, Zone::Exile) {
                            self.link_exile(ctx.source, new, true);
                            // It goes back where it was (CR 610.3).
                            if let Some(l) = self.linked_exiles.iter_mut().find(|l| l.card == new) {
                                l.to_hand = true;
                            }
                        }
                    }
                }
            }
            P::EachLandOrDraw => {
                let mut lands = Vec::new();
                let mut without = Vec::new();
                for p in self.in_turn_order() {
                    let hand = self.player(p).hand.clone();
                    match self.pick_one(p, &hand, true, Characteristics::is_land) {
                        Some(c) => lands.push((c, p)),
                        None if p != me => without.push(p),
                        None => {}
                    }
                }
                self.enter_all(lands, false);
                for p in without {
                    self.draw_n(p, 1);
                }
            }
            P::BottomCardEnters => {
                if let Some(c) = self.player(me).library.first().copied() {
                    let new = self.move_object(c, Zone::Graveyard, false);
                    let power = self
                        .characteristics(ctx.source)
                        .or_else(|| self.lki.get(&ctx.source).map(|l| l.characteristics))
                        .map_or(0, |c| c.power);
                    // Its ruling: also from exile, where Leyline of the
                    // Void put it instead.
                    if self.is_in(new, Zone::Graveyard) || self.is_in(new, Zone::Exile) {
                        let k = self.card_chars(new);
                        if k.is_creature() && k.power <= power {
                            self.enter_all(vec![(new, me)], false);
                        }
                    }
                }
            }
            P::ExiledToGraveyard => {
                let cards: Vec<ObjId> = self
                    .exiled_by(ctx.source, ctx.lent)
                    .filter(|c| self.is_in(*c, Zone::Exile))
                    .collect();
                ctx.created = self
                    .pick_from(me, &cards)
                    .map(|c| self.move_object(c, Zone::Graveyard, false));
                if let Some(new) = ctx.created {
                    if let Some(l) = &mut self.this_way {
                        l.revealed.push(new);
                    }
                    self.reveal_in_library(new);
                }
            }
            P::ExileThatManyFromBottom => {
                let n = usize::try_from(ctx.trigger_amount).unwrap_or(usize::MAX);
                let cards: Vec<ObjId> = self.player(me).library.iter().take(n).copied().collect();
                for c in cards {
                    let new = self.move_object(c, Zone::Exile, false);
                    if self.is_in(new, Zone::Exile) {
                        self.link_exile(ctx.source, new, false);
                    }
                }
            }
            P::TopEntersManifestation => {
                let top = self.reveal_top_of(me, 1);
                if let Some(c) = top.first().copied()
                    && artifact_creature_land(self.card_chars(c).types)
                    && self.asks_may(me, ctx)
                {
                    let new = self.put_onto_battlefield_with(
                        c,
                        me,
                        Enter {
                            counters: Some((CounterKind::Manifestation, 1)),
                            ..Enter::default()
                        },
                    );
                    if self.is_in(new, Zone::Battlefield) {
                        self.effect_on(
                            ctx,
                            new,
                            smallvec::smallvec![Modification::AddTypes(TypeSet::of([
                                CardType::Enchantment
                            ]))],
                            Duration::Permanent,
                        );
                    }
                }
            }
            P::SearchTheirsPlayUntilUpkeep => {
                if let Some(p) = them {
                    self.note_search(me, p);
                    let cards = self.searchable(me, p);
                    let found = self.pick_from(me, &cards);
                    let new = found.map(|c| self.move_object(c, Zone::Exile, false));
                    self.shuffle_library(p);
                    if let Some(new) = new.filter(|c| self.is_in(*c, Zone::Exile)) {
                        // No one has priority between the turn's beginning
                        // and its upkeep (CR 502.4).
                        let until = crate::card::PlayUntil::UntilYourNextTurn;
                        self.may_play(ctx, new, until, false, false);
                        self.link_exile(ctx.source, new, false);
                    }
                }
            }
            P::UnplayedToGraveyard => {
                let cards: Vec<ObjId> = self
                    .exiled_by(ctx.source, ctx.lent)
                    .filter(|c| self.is_in(*c, Zone::Exile))
                    .collect();
                for c in cards {
                    self.move_object(c, Zone::Graveyard, false);
                }
            }
            P::DiscardHandExileThree => {
                for c in self.player(me).hand.clone() {
                    self.discard_card(me, c);
                }
                for c in self.top_of(me, 3) {
                    let new = self.move_object(c, Zone::Exile, false);
                    let until = crate::card::PlayUntil::ThisTurn;
                    self.may_play(ctx, new, until, false, false);
                }
            }
            P::ExileThisCard => {
                if self.is_in(ctx.source, Zone::Stack) {
                    self.exile_from_stack(ctx.source);
                } else if self.is_in(ctx.source, Zone::Graveyard) {
                    self.move_object(ctx.source, Zone::Exile, false);
                }
            }
            // A card linked to a Saga.
            P::AesirExile => {
                let cards = self.player(me).graveyard.clone();
                if let Some(c) = self.pick_one(me, &cards, false, |c| c.types.is_permanent_type()) {
                    let mv = self.mana_value(&self.objects[c]);
                    let new = self.move_object(c, Zone::Exile, false);
                    if self.is_in(new, Zone::Exile) {
                        self.link_exile(ctx.source, new, false);
                    }
                    self.gain_life(me, mv);
                }
            }
            P::AesirReturn => {
                let mut both: Vec<ObjId> = self.exiled_by(ctx.source, ctx.lent).collect();
                both.retain(|c| self.is_in(*c, Zone::Exile));
                if self.is_in(ctx.source, Zone::Battlefield) {
                    both.push(ctx.source);
                }
                self.move_all(both, Zone::Hand);
            }
            // Two or more cards, the first chapter copied: what is asked of
            // "the exiled card" is asked of all of them (CR 607.3).
            P::TurnExiledUpLoseLife => {
                let cards: Vec<ObjId> = self.exiled_by(ctx.source, ctx.lent).collect();
                let (mut creature, mut total) = (false, 0);
                for c in cards {
                    let o = &mut self.objects[c];
                    o.marks &= !crate::state::OBJ_FACE_DOWN_EXILE;
                    o.revealed = u8::MAX;
                    self.cbump();
                    creature |= self.card_chars(c).is_creature();
                    total += self.mana_value(&self.objects[c]);
                }
                if creature {
                    self.lose_life(me, total);
                }
            }
            P::ExiledCreatureOrHand => {
                let cards: Vec<ObjId> = self.exiled_by(ctx.source, ctx.lent).collect();
                // Face down in exile a card has no characteristics (CR
                // 406.3a), so it isn't a creature card.
                let creature = cards.iter().any(|c| self.card_chars(*c).is_creature());
                if creature && self.asks_may(me, ctx) {
                    let enter = cards
                        .iter()
                        .filter(|c| self.card_chars(**c).types.is_permanent_type())
                        .map(|c| (*c, me))
                        .collect();
                    self.enter_all(enter, false);
                }
                for c in self.still_in(&cards, Zone::Exile) {
                    self.put_in_hand(c);
                }
            }
        }
    }

    // ----- the longer ones --------------------------------------------------

    /// The Great Aurora. Tokens count toward the cards drawn (its ruling).
    fn hand_and_permanents_redrawn(&mut self) {
        let ps = self.in_turn_order();
        let mut all: Vec<ObjId> = self.battlefield.clone();
        let mut counts = Vec::new();
        for p in &ps {
            let owned = all.iter().filter(|id| self.objects[**id].owner == *p);
            counts.push((*p, owned.count() + self.player(*p).hand.len()));
        }
        for p in &ps {
            all.extend(&self.player(*p).hand);
        }
        self.move_all(all, Zone::Library);
        for p in &ps {
            self.shuffle_library(*p);
        }
        for (p, n) in counts {
            self.draw_cards_by(p, n);
        }
        // Chosen in turn order, then put down together (CR 101.4).
        let mut lands = Vec::new();
        for p in ps {
            let mut hand = self.player(p).hand.clone();
            hand.retain(|c| self.card_chars(*c).is_land());
            for c in self.pick_any(p, hand, usize::MAX) {
                lands.push((c, p));
            }
        }
        self.enter_all(lands, false);
    }

    /// Warp World. Artifact, creature and land cards enter together, then
    /// enchantment cards; planeswalkers and battles are put on the bottom
    /// with the rest, in any order (its rulings).
    fn permanents_rerevealed(&mut self) {
        let ps = self.in_turn_order();
        let all: Vec<ObjId> = self.battlefield.clone();
        let counts: Vec<(PlayerId, usize)> = ps
            .iter()
            .map(|p| {
                let owned = all.iter().filter(|id| self.objects[**id].owner == *p);
                (*p, owned.count())
            })
            .collect();
        self.move_all(all, Zone::Library);
        for p in &ps {
            self.shuffle_library(*p);
        }
        let mut revealed: Vec<(PlayerId, Vec<ObjId>)> = Vec::new();
        for (p, n) in counts {
            let cards = self.reveal_top_of(p, n);
            revealed.push((p, cards));
        }
        for first in [true, false] {
            let mut group = Vec::new();
            for (p, cards) in &revealed {
                for c in self.still_in(cards, Zone::Library) {
                    let t = self.card_chars(c).types;
                    if (first && artifact_creature_land(t))
                        || (!first && t.contains(CardType::Enchantment))
                    {
                        group.push((c, *p));
                    }
                }
            }
            self.enter_all(group, false);
        }
        for (p, cards) in revealed {
            let rest = self.still_in(&cards, Zone::Library);
            for c in self.put_in_order(p, rest) {
                self.move_object(c, Zone::Library, false);
            }
        }
    }

    /// Over the Top.
    fn reveal_per_nonland(&mut self) {
        let ps = self.in_turn_order();
        let counts: Vec<usize> = ps
            .iter()
            .map(|p| {
                self.permanents_of(*p)
                    .filter(|id| self.characteristics(*id).is_some_and(|c| !c.is_land()))
                    .count()
            })
            .collect();
        let mut revealed = Vec::new();
        let mut group = Vec::new();
        for (p, n) in ps.into_iter().zip(counts) {
            for c in self.reveal_top_of(p, n) {
                revealed.push(c);
                if self.card_chars(c).types.is_permanent_type() {
                    group.push((c, p));
                }
            }
        }
        self.enter_all(group, false);
        for c in self.still_in(&revealed, Zone::Library) {
            self.move_object(c, Zone::Graveyard, false);
        }
    }

    /// Conundrum Sphinx: the names in turn order, then the cards at once.
    fn name_then_reveal(&mut self, ctx: &EffectCtx) {
        let def = self.source_def(ctx);
        let ps = self.in_turn_order();
        let mut names = Vec::new();
        for p in ps {
            let kind = ChoiceKind::CardName {
                nonland: false,
                look: false,
            };
            names.push((p, self.choose_kind(p, kind, def)));
        }
        let tops: Vec<(ObjId, Chosen)> = names
            .into_iter()
            .filter_map(|(p, n)| self.player(p).library.last().map(|c| (*c, n)))
            .collect();
        for (c, _) in &tops {
            self.reveal_in_library(*c);
        }
        for (c, name) in tops {
            if self.has_chosen_name(c, name) {
                self.put_in_hand(c);
            } else {
                self.move_object(c, Zone::Library, false);
            }
        }
    }

    /// Timesifter. A player who exiles no card is out of the contest (its
    /// ruling); each repeat uses up a card of every tied library, so it
    /// ends.
    fn extra_turn_contest(&mut self) {
        let mut left = self.in_turn_order();
        while !left.is_empty() {
            self.own_event();
            let mut exiled: Vec<(PlayerId, u32)> = Vec::new();
            for p in &left {
                let Some(top) = self.player(*p).library.last().copied() else {
                    continue;
                };
                let mv = self.mana_value(&self.objects[top]);
                let new = self.move_object(top, Zone::Exile, false);
                if self.is_in(new, Zone::Exile) {
                    exiled.push((*p, mv));
                }
            }
            let Some(most) = exiled.iter().map(|(_, mv)| *mv).max() else {
                return;
            };
            exiled.retain(|(_, mv)| *mv == most);
            if let [(p, _)] = exiled[..] {
                self.extra_turns.push(p);
                return;
            }
            left = exiled.into_iter().map(|(p, _)| p).collect();
        }
    }

    /// The Three Seasons. A player with no card in their graveyard doesn't
    /// shuffle (its ruling).
    fn graveyards_shuffle_three(&mut self, me: PlayerId) {
        let mut chosen = Vec::new();
        for p in self.in_turn_order() {
            let cards = self.player(p).graveyard.clone();
            let three = self.pick_exactly(me, cards, 3);
            if !three.is_empty() {
                chosen.push((p, three));
            }
        }
        for (_, cards) in &chosen {
            for c in cards {
                self.move_object(*c, Zone::Library, true);
            }
        }
        for (p, _) in chosen {
            self.shuffle_library(p);
        }
    }

    /// Collision of Realms.
    fn creatures_replaced(&mut self) {
        let ps = self.in_turn_order();
        let all: Vec<ObjId> = self
            .battlefield
            .iter()
            .copied()
            .filter(|id| self.characteristics(*id).is_some_and(|c| c.is_creature()))
            .collect();
        let nontoken: Vec<(ObjId, PlayerId)> = all
            .iter()
            .filter(|id| self.objects[**id].kind != ObjKind::Token)
            .map(|id| (*id, self.objects[*id].owner))
            .collect();
        self.move_all(all, Zone::Library);
        // "into their library this way": not one that went elsewhere.
        let shuffled: Vec<PlayerId> = nontoken
            .into_iter()
            .filter(|(id, _)| {
                self.current_object(*id)
                    .is_some_and(|n| self.is_in(n, Zone::Library))
            })
            .map(|(_, p)| p)
            .collect();
        for p in &ps {
            self.shuffle_library(*p);
        }
        let mut found = Vec::new();
        let mut rest = Vec::new();
        for p in ps {
            if shuffled.contains(&p) {
                let (cards, c) = self.reveal_until_card(p, Characteristics::is_creature);
                found.extend(c.map(|c| (c, p)));
                rest.push(cards);
            }
        }
        self.enter_all(found, false);
        for cards in rest {
            self.bottom_at_random(&cards);
        }
    }

    /// Creeping Dread: the types of each card as it was in hand.
    fn discard_shared_type(&mut self, me: PlayerId) {
        let ps = self.in_turn_order();
        let gone = self.each_discards_one(&ps);
        let mine = gone
            .iter()
            .filter(|(p, ..)| *p == me)
            .fold(TypeSet::default(), |t, (_, c, _)| t.union(c.types));
        for (p, c, _) in gone {
            if p != me && c.types.intersects(mine) {
                self.lose_life(p, 3);
            }
        }
    }

    /// Kozilek, the Broken Reality.
    fn manifest_two_from_hands(&mut self, me: PlayerId, who: &[Target]) {
        let mut group = Vec::new();
        for p in self.in_turn_order() {
            if who.contains(&Target::Player(p)) {
                let hand = self.player(p).hand.clone();
                for c in self.pick_exactly(p, hand, 2) {
                    group.push((c, p));
                }
            }
        }
        let n = group.len();
        for (c, _) in &group {
            // Face down before it moves (CR 701.40a).
            self.objects[*c].def = self.pool.face_down(false);
        }
        self.enter_all(group, false);
        self.draw_cards_by(me, n);
    }

    /// Clarion Ultimatum, Doubling Chant, Dichotomancy: one search of
    /// `lib`'s library by `me` for a card with the name of each of
    /// `like`, each optional (CR 701.23b), all entering together.
    fn search_same_names(
        &mut self,
        me: PlayerId,
        lib: PlayerId,
        like: &[ObjId],
        creature: bool,
        tapped: bool,
    ) {
        // "For each of those permanents, you may search your library ...":
        // one who can't search can't choose to, and doesn't shuffle.
        if lib == me && self.search_cap(me, me) == 0 {
            return;
        }
        self.note_search(me, lib);
        let names: Vec<crate::card::NameId> = like
            .iter()
            .filter_map(|id| self.characteristics(*id).map(|c| c.name))
            .filter(|n| *n != crate::card::NameId::NONE)
            .collect();
        let pool = std::sync::Arc::clone(&self.pool);
        let mut found: Vec<ObjId> = Vec::new();
        for name in names {
            let cands: Vec<ObjId> = self
                .searchable(me, lib)
                .into_iter()
                .filter(|c| !found.contains(c))
                .collect();
            found.extend(self.pick_one(me, &cands, true, |c| {
                pool.shares_name(c.name, name) && (!creature || c.is_creature())
            }));
        }
        self.enter_all(found.into_iter().map(|c| (c, me)).collect(), tapped);
        self.shuffle_library(lib);
    }

    /// Captain Kirk: a card in the graveyard may be taken without looking
    /// at the library; otherwise the library is searched, and shuffled
    /// whatever is found (CR 701.23a).
    fn search_basic_or_enterprise(&mut self, me: PlayerId) {
        let ok = |g: &GameState, c: ObjId| {
            let k = g.card_chars(c);
            (k.is_land() && k.supertypes.contains(Supertype::Basic))
                || g.pool.get(g.objects[c].def).name == "Starship Enterprise"
        };
        let mut grave = self.player(me).graveyard.clone();
        grave.retain(|c| ok(self, *c));
        if let Some(c) = self.pick_one(me, &grave, true, |_| true) {
            self.reveal_into_hand(vec![c]);
            return;
        }
        // "If you search your library this way, shuffle."
        let searches = self.search_cap(me, me) > 0;
        self.note_search(me, me);
        let mut cands = self.searchable(me, me);
        cands.retain(|c| ok(self, *c));
        // Searching both zones.
        cands.extend(grave);
        let found = self.pick_one(me, &cands, true, |_| true);
        self.reveal_into_hand(found.into_iter().collect());
        if searches {
            self.shuffle_library(me);
        }
    }

    /// Sword of Hearth and Home: both enter at the same time; an exiled
    /// token stays in exile (its rulings).
    fn exile_with_basic_return(&mut self, me: PlayerId, it: Option<ObjId>) {
        let mut both = Vec::new();
        if let Some(id) = it {
            let new = self.move_object(id, Zone::Exile, false);
            if self.is_in(new, Zone::Exile) && self.objects[new].kind == ObjKind::Card {
                both.push((new, me));
            }
        }
        let land = self.search_some(me, me, 1, |c| {
            c.is_land() && c.supertypes.contains(Supertype::Basic)
        });
        both.extend(land.into_iter().map(|c| (c, me)));
        self.enter_all(both, false);
        self.shuffle_library(me);
    }

    /// Hew the Entwood.
    fn sacrifice_lands_dig(&mut self, me: PlayerId) {
        let lands: Vec<ObjId> = self
            .permanents_of(me)
            .filter(|id| {
                self.characteristics(*id).is_some_and(|c| c.is_land())
                    && self.can_be_sacrificed(*id)
            })
            .collect();
        let gone = self.pick_any(me, lands, usize::MAX);
        let together = self.begin_together(gone.len());
        for id in &gone {
            self.sacrifice(*id);
        }
        self.end_together(together);
        let top = self.reveal_top_of(me, gone.len());
        let ok: Vec<ObjId> = top
            .iter()
            .copied()
            .filter(|c| {
                let t = self.card_chars(*c).types;
                t.contains(CardType::Artifact) || t.contains(CardType::Land)
            })
            .collect();
        let chosen = self.pick_any(me, ok, usize::MAX);
        let (lands, others): (Vec<ObjId>, Vec<ObjId>) = chosen
            .into_iter()
            .partition(|c| self.card_chars(*c).is_land());
        self.enter_all(others.into_iter().map(|c| (c, me)).collect(), false);
        self.enter_all(lands.into_iter().map(|c| (c, me)).collect(), true);
        self.bottom_at_random(&top);
    }

    /// Amplifire: with no creature card revealed it becomes 0/0 (its
    /// ruling).
    fn reveal_until_double_base(&mut self, ctx: &EffectCtx) {
        let me = ctx.controller;
        let (cards, found) = self.reveal_until_card(me, Characteristics::is_creature);
        if self.is_in(ctx.source, Zone::Battlefield) {
            let (power, toughness) = found.map_or((0, 0), |c| {
                let k = self.card_chars(c);
                (2 * k.power(), 2 * k.toughness())
            });
            self.effect_on(
                ctx,
                ctx.source,
                smallvec::smallvec![Modification::SetPt {
                    power: PtValue::Fixed(power),
                    toughness: PtValue::Fixed(toughness),
                }],
                Duration::UntilYourNextTurn(me),
            );
        }
        self.bottom_at_random(&cards);
    }

    /// Bison Whistle: a Bison creature card left alone the first time may
    /// still be revealed and taken.
    fn top_bison_creature_or_else(&mut self, ctx: &EffectCtx) {
        let me = ctx.controller;
        let [c] = self.look_at(me, me, 1)[..] else {
            return;
        };
        let k = self.card_chars(c);
        let bison = self
            .pool
            .subtype_lookup("Bison")
            .is_some_and(|s| k.has_subtype(s));
        if bison && self.asks_may(me, ctx) {
            self.put_onto_battlefield(c, me);
        }
        if !self.is_in(c, Zone::Library) {
            return;
        }
        if k.is_creature() {
            if self.asks_may(me, ctx) {
                self.reveal_into_hand(vec![c]);
            }
        } else if !bison && self.asks_may(me, ctx) {
            self.move_object(c, Zone::Graveyard, false);
        }
    }

    /// Queen Kayla bin-Kroog. The discarded cards are found where they
    /// went, in the graveyard or in exile (its ruling).
    fn discard_hand_return_three(&mut self, me: PlayerId) {
        let hand = self.player(me).hand.clone();
        for c in &hand {
            self.discard_card(me, *c);
        }
        self.draw_cards_by(me, hand.len());
        let gone: Vec<ObjId> = hand
            .into_iter()
            .filter_map(|c| self.current_object(c))
            .filter(|c| self.is_in(*c, Zone::Graveyard) || self.is_in(*c, Zone::Exile))
            .collect();
        let mut chosen = Vec::new();
        for n in 1..=3 {
            let of: Vec<ObjId> = gone
                .iter()
                .copied()
                .filter(|c| self.mana_value(&self.objects[*c]) == n)
                .collect();
            chosen.extend(self.pick_one(me, &of, true, |c| {
                c.is_creature() || c.types.contains(CardType::Artifact)
            }));
        }
        self.enter_all(chosen.into_iter().map(|c| (c, me)).collect(), false);
    }

    /// Chaotic Transformation: a player with several goes through them in
    /// an order of their choice, by what each was on the battlefield (its
    /// rulings).
    fn exiled_reveal_shared(&mut self) {
        let gone: Vec<(ObjId, PlayerId, TypeSet)> =
            self.this_way.as_ref().map_or_else(Vec::new, |log| {
                log.moved
                    .iter()
                    .filter(|m| m.is(ThisWay::Exiled) && m.from == Zone::Battlefield)
                    .filter_map(|m| {
                        self.lki
                            .get(&m.old)
                            .map(|l| (m.new, l.object.controller, l.characteristics.types))
                    })
                    .collect()
            });
        for p in self.in_turn_order() {
            let mut mine: Vec<(ObjId, TypeSet)> = gone
                .iter()
                .filter(|(_, q, _)| *q == p)
                .map(|(id, _, t)| (*id, *t))
                .collect();
            while !mine.is_empty() {
                let ids: Vec<ObjId> = mine
                    .iter()
                    .map(|(id, _)| *id)
                    .filter(|id| self.objects.contains_key(*id))
                    .collect();
                let first = if ids.len() == mine.len() && ids.len() > 1 {
                    self.pick_from(p, &ids)
                } else {
                    None
                };
                let k = first
                    .and_then(|c| mine.iter().position(|(id, _)| *id == c))
                    .unwrap_or(0);
                let (_, types) = mine.remove(k);
                let (_, found) = self.reveal_until_card(p, |c| c.types.intersects(types));
                if let Some(c) = found {
                    self.put_onto_battlefield(c, p);
                }
                self.shuffle_library(p);
            }
        }
    }

    /// Dance with Calamity: each time, whether to exile another; then
    /// the spells, if the total is 13 or less.
    fn dance_with_calamity(&mut self, ctx: &mut EffectCtx) {
        let me = ctx.controller;
        self.shuffle_library(me);
        let mut total = 0;
        let mut any = false;
        while let Some(top) = self.player(me).library.last().copied() {
            if !self.asks_may(me, ctx) {
                break;
            }
            let mv = self.mana_value(&self.objects[top]);
            self.own_event();
            let new = self.move_object(top, Zone::Exile, false);
            if self.is_in(new, Zone::Exile) {
                total += mv;
                any = true;
            }
            if self.mid.pending.is_some() {
                return;
            }
        }
        if any && total <= 13 {
            self.cast_among_effect(
                ctx,
                &crate::card::Effect::CastAmong {
                    exiled: true,
                    discarded: false,
                    graveyard: false,
                    count: None,
                    filter: None,
                    mv: None,
                    below: false,
                    cost: crate::card::AmongCost::Free,
                },
            );
        }
    }

    /// Codie, Vociferous Codex: lesser than the triggering spell's mana
    /// value, X as chosen for it (CR 202.3e).
    fn exile_until_lesser_spell(&mut self, ctx: &EffectCtx) {
        let me = ctx.controller;
        let Some(cap) = ctx.trigger_obj.and_then(|id| self.mana_value_or_lki(id)) else {
            return;
        };
        let mut others = Vec::new();
        while let Some(top) = self.player(me).library.last().copied() {
            let ok = self.mana_value(&self.objects[top]) < cap
                && instant_or_sorcery(self.card_chars(top).types);
            self.own_event();
            let new = self.move_object(top, Zone::Exile, false);
            if ok {
                self.may_cast_this_turn(ctx, new, true);
                break;
            }
            others.push(new);
            // A library card that didn't leave would be met again.
            if self.is_in(top, Zone::Library) {
                break;
            }
        }
        let mut rest = self.still_in(&others, Zone::Exile);
        rand::seq::SliceRandom::shuffle(rest.as_mut_slice(), &mut self.rng);
        for c in rest {
            self.move_object(c, Zone::Library, false);
        }
    }

    // ----- shared steps -----------------------------------------------------

    /// The players in the game, from the active player (CR 101.4).
    pub(super) fn in_turn_order(&self) -> Vec<PlayerId> {
        self.players_in_turn_order().collect()
    }

    /// The kinds of counters on any of `ids`, each once.
    fn counter_kinds_on(&self, ids: &[ObjId]) -> Vec<CounterKind> {
        let mut out = Vec::new();
        for id in ids {
            for (k, n) in self.objects.get(*id).iter().flat_map(|o| &o.counters) {
                if *n > 0 && !out.contains(k) {
                    out.push(*k);
                }
            }
        }
        out
    }

    /// The controller chooses one of `kinds` (or none, last, if `may`).
    fn pick_kind(
        &mut self,
        ctx: &EffectCtx,
        kinds: &[CounterKind],
        verb: &str,
        may: bool,
    ) -> Option<CounterKind> {
        if kinds.len() + usize::from(may) < 2 {
            return kinds.first().copied().filter(|_| !may);
        }
        let mut options: Vec<Choice> = (0..kinds.len()).map(Choice::Mode).collect();
        let mut labels: Vec<String> = kinds
            .iter()
            .map(|k| format!("{verb} {}", crate::decision::counter_label(*k)))
            .collect();
        if may {
            options.push(Choice::Done);
            labels.push(String::new());
        }
        let def = self.source_def(ctx);
        let i = self.choose_mid_labeled(
            ctx.controller,
            DecisionKind::ChooseOption { def },
            options,
            labels,
        );
        kinds.get(i).copied()
    }

    /// Move one counter (CR 122.5): one that can't be put where it is
    /// moved to stays where it was. Whether it moved.
    fn move_one_counter(&mut self, from: ObjId, to: ObjId, kind: CounterKind) -> bool {
        self.move_counters_of(from, to, kind, 1)
    }

    /// The same with `n` counters of a kind, put there together.
    fn move_counters_of(&mut self, from: ObjId, to: ObjId, kind: CounterKind, n: u32) -> bool {
        if from == to {
            return false;
        }
        let before = self.objects.get(to).map_or(0, |o| o.counters(kind));
        self.add_counters(to, kind, n);
        let took = self.objects.get(to).map_or(0, |o| o.counters(kind)) > before;
        if took {
            self.remove_counters(from, kind, n);
        }
        took
    }

    /// Take a counter of `kind` off the permanent or suspended card `c`,
    /// or put another on it, as the controller chooses.
    fn counter_off_or_on(&mut self, ctx: &EffectCtx, c: ObjId, kind: CounterKind) {
        let def = self.source_def(ctx);
        let label = crate::decision::counter_label(kind);
        let options = vec![Choice::Mode(0), Choice::Mode(1)];
        let labels = vec![format!("remove a {label}"), format!("add a {label}")];
        let i = self.choose_mid_labeled(
            ctx.controller,
            DecisionKind::ChooseOption { def },
            options,
            labels,
        );
        let there = self.is_in(c, Zone::Battlefield);
        match i {
            0 if there => self.remove_counters(c, kind, 1),
            0 => self.remove_exiled_counters(c, kind, 1),
            1 if there => self.add_counters(c, kind, 1),
            1 => {
                if let Some(o) = self.objects.get_mut(c) {
                    o.add_counters(kind, 1);
                    self.bump();
                }
            }
            _ => {}
        }
    }

    /// `p` reveals from the top of their library until a nonland card with
    /// mana value 3 or greater: every card revealed, and that one.
    fn reveal_until_three(&mut self, p: PlayerId) -> (Vec<ObjId>, Option<ObjId>) {
        let all = self.player(p).library.len();
        let hit = self
            .top_of(p, all)
            .into_iter()
            .position(|c| !self.card_chars(c).is_land() && self.mana_value(&self.objects[c]) >= 3);
        let seen = self.reveal_top_of(p, hit.map_or(all, |i| i + 1));
        let card = hit.and_then(|i| seen.get(i).copied());
        (seen, card)
    }

    pub(in crate::engine) fn is_in(&self, id: ObjId, zone: Zone) -> bool {
        self.objects.get(id).is_some_and(|o| o.zone == zone)
    }

    pub(super) fn still_in(&self, ids: &[ObjId], zone: Zone) -> Vec<ObjId> {
        ids.iter()
            .copied()
            .filter(|c| self.is_in(*c, zone))
            .collect()
    }

    fn card_chars(&self, id: ObjId) -> Characteristics {
        self.zone_characteristics(id, &self.objects[id])
    }

    fn draw_cards_by(&mut self, p: PlayerId, n: usize) {
        self.draw_n(p, u32::try_from(n).unwrap_or(u32::MAX));
    }

    fn creature_cards_in_graveyard(&self, p: PlayerId) -> usize {
        self.player(p)
            .graveyard
            .iter()
            .filter(|c| self.card_chars(**c).is_creature())
            .count()
    }

    fn graveyard_cards(&self, ok: impl Fn(&Characteristics) -> bool) -> Vec<ObjId> {
        let mut out = Vec::new();
        for p in self.in_turn_order() {
            out.extend(
                self.player(p)
                    .graveyard
                    .iter()
                    .copied()
                    .filter(|c| ok(&self.card_chars(*c))),
            );
        }
        out
    }

    /// Whether `c` has the name chosen (CR 201.4: any of a card's names).
    pub(in crate::engine) fn has_chosen_name(&self, c: ObjId, name: Chosen) -> bool {
        let Some(want) = name.card_ref() else {
            return false;
        };
        self.pool.defs_share_name(self.objects[c].def, want)
    }

    /// The first `n` cards from the top down.
    fn top_of(&self, p: PlayerId, n: usize) -> Vec<ObjId> {
        self.player(p)
            .library
            .iter()
            .rev()
            .take(n)
            .copied()
            .collect()
    }

    /// `looker` looks at the top `n` cards of `p`'s library.
    fn look_at(&mut self, looker: PlayerId, p: PlayerId, n: usize) -> Vec<ObjId> {
        let top = self.top_of(p, n);
        let bit = 1u8 << looker.index().min(7);
        for c in &top {
            self.objects[*c].revealed |= bit;
        }
        top
    }

    fn reveal_top_of(&mut self, p: PlayerId, n: usize) -> Vec<ObjId> {
        let top = self.top_of(p, n);
        for c in &top {
            self.reveal_in_library(*c);
        }
        top
    }

    /// Reveal from the top until a card that is `ok`: every card revealed,
    /// and that one.
    fn reveal_until_card(
        &mut self,
        p: PlayerId,
        ok: impl Fn(&Characteristics) -> bool,
    ) -> (Vec<ObjId>, Option<ObjId>) {
        let mut seen = Vec::new();
        for c in self.top_of(p, usize::MAX) {
            self.reveal_in_library(c);
            seen.push(c);
            if ok(&self.card_chars(c)) {
                return (seen, Some(c));
            }
        }
        (seen, None)
    }

    /// `p` chooses one of `cards` that is `ok` (as a card where it is),
    /// or, with `may`, none. Asks only when there is a choice.
    pub(super) fn pick_one(
        &mut self,
        p: PlayerId,
        cards: &[ObjId],
        may: bool,
        ok: impl Fn(&Characteristics) -> bool,
    ) -> Option<ObjId> {
        let fit: Vec<ObjId> = cards
            .iter()
            .copied()
            .filter(|c| {
                self.objects.contains_key(*c)
                    && if self.is_in(*c, Zone::Battlefield) {
                        self.characteristics(*c).is_some_and(|k| ok(&k))
                    } else {
                        ok(&self.card_chars(*c))
                    }
            })
            .collect();
        if !may {
            return self.pick_from(p, &fit);
        }
        self.pick_or_stop(p, &fit, Choice::Decline)
    }

    /// `p` chooses one of `cands`; the only one without being asked.
    pub(super) fn pick_from(&mut self, p: PlayerId, cands: &[ObjId]) -> Option<ObjId> {
        if cands.len() < 2 {
            return cands.first().copied();
        }
        let options = cands
            .iter()
            .map(|c| Choice::Target(Target::Object(*c)))
            .collect();
        let labels = self.card_labels(cands);
        let k = self.choose_mid_labeled(p, DecisionKind::ChooseCard, options, labels);
        cands.get(k).copied()
    }

    /// Each card by name, for its option: one the procedure itself moved
    /// ("a card you discarded this way") is an object the state shown while
    /// the question is open doesn't have yet. A permanent speaks for itself.
    fn card_labels(&self, cards: &[ObjId]) -> Vec<String> {
        cards
            .iter()
            .map(|c| match self.objects.get(*c) {
                Some(o) if o.zone != Zone::Battlefield => self.obj_name(o).to_string(),
                _ => String::new(),
            })
            .collect()
    }

    /// `p` chooses one of `cands` or `stop`, which is last.
    pub(super) fn pick_or_stop(
        &mut self,
        p: PlayerId,
        cands: &[ObjId],
        stop: Choice,
    ) -> Option<ObjId> {
        if cands.is_empty() {
            return None;
        }
        let mut options: Vec<Choice> = cands
            .iter()
            .map(|c| Choice::Target(Target::Object(*c)))
            .collect();
        options.push(stop);
        let mut labels = self.card_labels(cands);
        labels.push(String::new());
        let k = self.choose_mid_labeled(p, DecisionKind::ChooseCard, options, labels);
        cands.get(k).copied()
    }

    /// Up to `most` of `cands`, one at a time until `Choice::Done`.
    pub(super) fn pick_any(
        &mut self,
        p: PlayerId,
        mut cands: Vec<ObjId>,
        most: usize,
    ) -> Vec<ObjId> {
        let mut out = Vec::new();
        while out.len() < most {
            let Some(c) = self.pick_or_stop(p, &cands, Choice::Done) else {
                break;
            };
            cands.retain(|x| *x != c);
            out.push(c);
        }
        out
    }

    /// `n` of `cands`, or all if there are no more.
    pub(super) fn pick_exactly(
        &mut self,
        p: PlayerId,
        mut cands: Vec<ObjId>,
        n: usize,
    ) -> Vec<ObjId> {
        if cands.len() <= n {
            return cands;
        }
        let mut out = Vec::new();
        while out.len() < n {
            let Some(c) = self.pick_from(p, &cands) else {
                break;
            };
            cands.retain(|x| *x != c);
            out.push(c);
        }
        out
    }

    /// The same where the order matters: with no more than `n` cards the
    /// player still picks it.
    fn pick_in_order(&mut self, p: PlayerId, cands: Vec<ObjId>, n: usize) -> Vec<ObjId> {
        if cands.len() <= n {
            self.put_in_order(p, cands)
        } else {
            self.pick_exactly(p, cands, n)
        }
    }

    /// `cards` in an order `p` picks, first to last.
    fn put_in_order(&mut self, p: PlayerId, cards: Vec<ObjId>) -> Vec<ObjId> {
        let mut left = cards;
        let mut out = Vec::new();
        while let Some(c) = self.pick_from(p, &left) {
            left.retain(|x| *x != c);
            out.push(c);
        }
        out
    }

    /// Put `cards` on top of `p`'s library, the first of them uppermost;
    /// `by` knows them there, and of two or more nobody else knows which is
    /// where (CR 401.4).
    fn stack_on_top(&mut self, by: PlayerId, p: PlayerId, cards: Vec<ObjId>) {
        let bit = 1u8 << by.index().min(7);
        let several = cards.len() > 1;
        for c in cards.into_iter().rev() {
            if !self.objects.contains_key(c) {
                continue;
            }
            if several {
                self.objects[c].revealed &= bit;
            }
            if self.is_in(c, Zone::Library) {
                // Reordered, not moved (CR 400.7 doesn't apply).
                let lib = &mut self.player_mut(p).library;
                if let Some(i) = lib.iter().rposition(|x| *x == c) {
                    lib.remove(i);
                    lib.push(c);
                }
                self.objects[c].revealed |= bit;
                self.bump();
                continue;
            }
            let new = self.move_object(c, Zone::Library, true);
            if let Some(o) = self.objects.get_mut(new)
                && o.zone == Zone::Library
            {
                o.revealed |= bit;
            }
        }
    }

    /// The controller may cast the exiled card `c` until end of turn,
    /// `free` or for its costs.
    fn may_cast_this_turn(&mut self, ctx: &EffectCtx, c: ObjId, free: bool) {
        self.may_play(ctx, c, crate::card::PlayUntil::ThisTurn, true, free);
    }

    /// The controller may play the exiled card `c`, or only cast it.
    fn may_play(
        &mut self,
        ctx: &EffectCtx,
        c: ObjId,
        until: crate::card::PlayUntil,
        cast_only: bool,
        free: bool,
    ) {
        if !self.is_in(c, Zone::Exile) {
            return;
        }
        let me = ctx.controller;
        let own_ends = if until == crate::card::PlayUntil::UntilYourNextTurn {
            u8::try_from(me.index()).unwrap_or(0)
        } else if self.active_player == me {
            2
        } else {
            1
        };
        let e = self.exile_casts.get_or_insert_with(Box::default);
        e.playable.push(crate::state::PlayableExile {
            one_of: None,
            two: false,
            card: c,
            player: me,
            until,
            cond: None,
            own_ends,
            cast_only,
            free,
            source: ctx.source,
            adventure: false,
            faces: crate::state::PlayableExile::FACES_ALL,
            rider: crate::card::CastRider::default(),
        });
    }

    /// A yes or no from `p`: "may".
    pub(super) fn asks_may(&mut self, p: PlayerId, ctx: &EffectCtx) -> bool {
        let def = self.source_def(ctx);
        self.choose_mid(
            p,
            DecisionKind::YouMay { def },
            vec![Choice::Accept, Choice::Decline],
        ) == 0
    }

    /// A number from `least` to `most` (`choose X=2` in a scenario).
    fn pick_number(&mut self, p: PlayerId, ctx: &EffectCtx, least: u32, most: u32) -> usize {
        let def = self.source_def(ctx);
        let options = (least..=most).map(Choice::X).collect();
        least as usize + self.choose_mid(p, DecisionKind::ChooseOption { def }, options)
    }

    /// Those of `cards` still in a library go to its bottom in a random
    /// order.
    pub(super) fn bottom_at_random(&mut self, cards: &[ObjId]) {
        let mut rest = self.still_in(cards, Zone::Library);
        rand::seq::SliceRandom::shuffle(rest.as_mut_slice(), &mut self.rng);
        for c in rest {
            self.move_object(c, Zone::Library, false);
        }
    }

    /// Put each card onto the battlefield under its player's control, all
    /// at once.
    fn enter_all(&mut self, cards: Vec<(ObjId, PlayerId)>, tapped: bool) {
        if cards.is_empty() {
            return;
        }
        let together = self.begin_together(cards.len());
        self.entering.extend(cards.iter().map(|(c, _)| *c));
        for (c, p) in cards {
            if self
                .objects
                .get(c)
                .is_some_and(|o| o.zone != Zone::Battlefield)
            {
                self.put_onto_battlefield_with(
                    c,
                    p,
                    Enter {
                        tapped,
                        ..Enter::default()
                    },
                );
            }
        }
        self.end_together(together);
        if !self.held_keep {
            self.release_enters();
        }
    }

    /// Move every object to `to` at once.
    pub(in crate::engine) fn move_all(&mut self, ids: Vec<ObjId>, to: Zone) {
        let together = self.begin_together(ids.len());
        for id in ids {
            if self.objects.contains_key(id) {
                self.move_object(id, to, to == Zone::Library);
            }
        }
        self.end_together(together);
    }

    /// Move `c` to its owner's hand; whoever knew it (it was revealed, or
    /// they looked at it) still does.
    fn put_in_hand(&mut self, c: ObjId) -> ObjId {
        let known = self.objects.get(c).map_or(0, |o| o.revealed);
        let new = self.move_object(c, Zone::Hand, false);
        if let Some(o) = self.objects.get_mut(new)
            && o.zone == Zone::Hand
        {
            o.revealed |= known;
        }
        new
    }

    pub(super) fn reveal_into_hand(&mut self, cards: Vec<ObjId>) {
        for c in cards {
            let def = self.objects[c].def;
            self.emit(Event::Revealed { obj: c, def });
            let new = self.move_object(c, Zone::Hand, false);
            if let Some(o) = self.objects.get_mut(new)
                && o.zone == Zone::Hand
            {
                o.revealed = u8::MAX;
            }
        }
    }

    /// `searcher` searches `lib`'s library (CR 701.23): the turn's record,
    /// and the event when it is their own. A player who can't search has
    /// done nothing.
    pub(in crate::engine::casting) fn note_search(&mut self, searcher: PlayerId, lib: PlayerId) {
        if self.search_cap(searcher, lib) == 0 {
            return;
        }
        if searcher == lib {
            self.log_event(crate::card::TurnEvent::Searched, searcher, 1);
            self.emit(Event::Searched { player: searcher });
        }
        let bit = 1u8 << searcher.index().min(7);
        for c in self.searchable(searcher, lib) {
            self.objects[c].revealed |= bit;
        }
        if searcher == lib {
            self.cast_while_searching(searcher);
        }
    }

    /// "While you're searching your library, you may cast this card from
    /// your library." (Panglacial Wurm): asked as `p`'s search of their
    /// library begins, before a card is found, once for each such card they
    /// can pay for (the card's rulings). The spell is cast and paid for
    /// there and then, in the middle of the resolution, and stays on the
    /// stack; what triggers waits until a player would have priority. How
    /// many were cast.
    pub(super) fn cast_while_searching(&mut self, p: PlayerId) -> usize {
        let cards: Vec<ObjId> = self
            .searchable(p, p)
            .into_iter()
            .filter(|c| self.pool.get(self.objects[*c].def).cast_while_searching)
            .collect();
        let mut cast = 0;
        for card in cards {
            cast += usize::from(self.cast_mid_search(p, card));
        }
        cast
    }

    #[cold]
    #[inline(never)]
    fn cast_mid_search(&mut self, p: PlayerId, card: ObjId) -> bool {
        use crate::engine::cast_way::CastWay;
        use crate::state::{AltCast, Flow};
        let def = self.objects[card].def;
        if !self.exile_castable_as(p, card, AltCast::None, def) {
            return false;
        }
        // The searcher sees the card they decide about.
        self.objects[card].revealed |= 1 << p.index().min(7);
        if self.choose_mid(
            p,
            DecisionKind::CastFromExile { card },
            vec![Choice::Accept, Choice::Decline],
        ) != 0
        {
            return false;
        }
        // What the cast moves and pays is nothing the search did "this way".
        let log = self.this_way.take();
        let flow = self.flow.clone();
        let spell = self.begin_way(p, CastWay::new(card, AltCast::None));
        self.flow = Flow::Priority;
        self.finish_cast(spell, None, None);
        // What the payment asks of its caster is asked here, not by the
        // engine's flow.
        loop {
            match self.flow {
                Flow::ChoosingPhyrexian { spell: s, .. } if s == spell => {
                    let options = self.phyrexian_options(spell, None);
                    let k = self.choose_mid_labeled(
                        p,
                        DecisionKind::ChooseOption { def },
                        options.iter().map(|k| Choice::X(*k)).collect(),
                        options
                            .iter()
                            .map(|k| format!("pay {k} of its symbols with life"))
                            .collect(),
                    );
                    let k = options.get(k).copied().unwrap_or(0);
                    self.phyrexian_life
                        .push((spell, u8::try_from(k).unwrap_or(u8::MAX)));
                }
                Flow::ChoosingUncounterable {
                    spell: s, source, ..
                } if s == spell => {
                    let def = self.objects[source].def;
                    let yes = self.choose_mid(
                        p,
                        DecisionKind::YouMay { def },
                        vec![Choice::Accept, Choice::Decline],
                    ) == 0;
                    self.uncounterable_answers.push((spell, yes));
                }
                _ => break,
            }
            self.flow = Flow::Priority;
            self.finish_cast(spell, None, None);
        }
        self.flow = flow;
        self.this_way = log;
        true
    }

    /// The cards of `lib`'s library that `searcher` may find, one of each
    /// definition first come (copies are alike).
    pub(super) fn searchable(&self, searcher: PlayerId, lib: PlayerId) -> Vec<ObjId> {
        self.top_of(lib, self.search_cap(searcher, lib))
    }

    /// Up to `most` cards that are `ok` found in `lib`'s library.
    pub(super) fn search_some(
        &mut self,
        searcher: PlayerId,
        lib: PlayerId,
        most: usize,
        ok: impl Fn(&Characteristics) -> bool,
    ) -> Vec<ObjId> {
        self.note_search(searcher, lib);
        let cands: Vec<ObjId> = self
            .searchable(searcher, lib)
            .into_iter()
            .filter(|c| ok(&self.card_chars(*c)))
            .collect();
        self.pick_any(searcher, cands, most)
    }

    /// Each of `ps` discards a card: all chosen in turn order, then all
    /// discarded (CR 101.4). Who, the card as it was in hand, its mana
    /// value.
    fn each_discards_one(&mut self, ps: &[PlayerId]) -> Vec<(PlayerId, Characteristics, u32)> {
        let mut picks = Vec::new();
        for p in ps {
            for c in self.discard_picks(*p, 1) {
                let mv = self.mana_value(&self.objects[c]);
                picks.push((c, (*p, self.card_chars(c), mv)));
            }
        }
        for (c, (p, ..)) in &picks {
            self.discard_card(*p, *c);
        }
        picks.into_iter().map(|(_, g)| g).collect()
    }

    /// The last permanent the resolution or its costs sacrificed, as it
    /// last existed, with its mana value.
    fn sacrificed_last(&self) -> Option<(Characteristics, u32)> {
        let log = self.this_way.as_ref()?;
        let m = log.moved.iter().rev().find(|m| m.is(ThisWay::Sacrificed))?;
        let l = self.lki.get(&m.old)?;
        Some((l.characteristics, self.mana_value(&l.object)))
    }

    /// `p` mills `n`, or as many as that becomes (Bruvac the
    /// Grandiloquent): the cards milled, as they were in the library.
    fn mill_seen(&mut self, p: PlayerId, n: u32) -> Vec<Characteristics> {
        let n = self.mill_count(p, n);
        let top: Vec<(ObjId, Characteristics)> = self
            .top_of(p, n as usize)
            .into_iter()
            .map(|c| (c, self.card_chars(c)))
            .collect();
        self.mill_exactly(p, n);
        top.into_iter()
            .filter(|(c, _)| !self.is_in(*c, Zone::Library))
            .map(|(_, k)| k)
            .collect()
    }
}
