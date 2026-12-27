//! What single cards' procedures become: several engine effects, delayed
//! triggers among them, where the text reads as one paragraph
//! (`antikythera_core::card::Procedure`); and Bludgeon Brawl's static
//! ability.

use antikythera_core::card::{
    AbilityDef, ActivatedKeyword, Affects, CardType, CountExpr, CounterKind, Effect as CoreEffect,
    Keyword, KeywordSet, Lasting, Modification, Num, ObjFilter, OneOffTrigger, Procedure,
    REMOVE_ALL, Recipient as CoreRecipient, Replacement, ReplacementAbility, Replaces, Stat,
    StaticAbility, Subtype, SubtypeSet, TargetSpec, TriggerObj as CoreTriggerObj, TriggerSpec,
    TriggeredAbility, TurnLimit, TypeSet, Who,
};
use antikythera_core::turn::Step;

use super::{CompileError, Compiler, equip_ability};
use crate::ast::Cost;

impl Compiler<'_> {
    /// The effects procedure `what` about `who` stands for, or `None` if
    /// the engine does all of it.
    pub(super) fn one_card_effects(
        &mut self,
        what: Procedure,
        who: CoreRecipient,
    ) -> Result<Option<Vec<CoreEffect>>, CompileError> {
        let itself = CoreEffect::Procedure { what, who };
        Ok(Some(match what {
            Procedure::HoldAndWither => self.hold_and_wither(who),
            // "If you do, it gains ...": the trigger is made only for the
            // card this exiled (`GameState::gained_in_exile`).
            Procedure::SetSail => {
                let land = ObjFilter {
                    types: TypeSet::of([CardType::Land]),
                    ..ObjFilter::default()
                }
                .who(Who::You);
                let voyage = self.noted(
                    TriggerSpec::Enters(CoreTriggerObj::Filter(land)),
                    Procedure::Voyage,
                );
                vec![itself, delayed(voyage, CoreRecipient::Source, true, false)]
            }
            Procedure::BorrowHand => {
                let played = self.noted(
                    TriggerSpec::OneOff(OneOffTrigger::PlaysThatCard),
                    Procedure::PlayedOwnerDraws,
                );
                let back = self.noted(
                    TriggerSpec::BeginningOfStep {
                        step: Step::End,
                        whose: Who::Any,
                    },
                    Procedure::ReturnBorrowed,
                );
                vec![
                    itself,
                    delayed(played, CoreRecipient::ExiledThisWay, true, false),
                    delayed(back, CoreRecipient::Source, false, false),
                ]
            }
            Procedure::MitesForDamage => {
                let CoreRecipient::Target(i) = who else {
                    return self.err("the damage shield is about a target");
                };
                let Some(token) = self.pool.lookup("Phyrexian Mite") else {
                    return self.err("unknown token \"Phyrexian Mite\"");
                };
                vec![CoreEffect::Lasting {
                    lasting: Lasting::EndOfCombat,
                    effects: vec![CoreEffect::CreateReplacement(ReplacementAbility {
                        replaces: Replaces::Damage {
                            from: Some(Affects::Target(i)),
                            to: Affects::Players(Who::Any),
                            combat: Some(true),
                        },
                        replacement: Replacement::PreventNextTime,
                        then: vec![CoreEffect::CreateToken {
                            token,
                            count: Num::ThatMuch,
                            who: CoreRecipient::You,
                            tapped: false,
                            attached: None,
                        }],
                        condition: None,
                        joined: false,
                        may: false,
                    })],
                }]
            }
            _ => return Ok(None),
        }))
    }

    /// Giant Oyster (CR 611.2b): the hold and the draw-step trigger last
    /// while it stays tapped; the trigger that takes the counters off
    /// waits for it to untap or leave, whichever comes first.
    fn hold_and_wither(&mut self, who: CoreRecipient) -> Vec<CoreEffect> {
        let wither = self.pool.register_ability(triggered(
            TriggerSpec::BeginningOfStep {
                step: Step::Draw,
                whose: Who::You,
            },
            vec![CoreEffect::AddCounters {
                kind: CounterKind::MinusOneMinusOne,
                count: Num::N(1),
                to: CoreRecipient::SameObject,
            }],
        ));
        let heal = self.pool.register_ability(triggered(
            TriggerSpec::Either(Box::new((
                TriggerSpec::Leaves(CoreTriggerObj::This),
                TriggerSpec::BecomesUntapped(CoreTriggerObj::This),
            ))),
            vec![CoreEffect::RemoveCounters {
                kind: CounterKind::MinusOneMinusOne,
                count: Num::N(REMOVE_ALL),
                to: CoreRecipient::SameObject,
            }],
        ));
        vec![
            CoreEffect::Lasting {
                lasting: Lasting::SourceTapped,
                effects: vec![
                    CoreEffect::Grant {
                        keywords: KeywordSet::of([Keyword::DoesntUntap]),
                        to: who,
                    },
                    delayed(wither, who, true, true),
                ],
            },
            delayed(heal, who, false, true),
        ]
    }

    /// A trigger that does `what`.
    fn noted(
        &mut self,
        trigger: TriggerSpec,
        what: Procedure,
    ) -> antikythera_core::card::AbilityId {
        self.pool.register_ability(triggered(
            trigger,
            vec![CoreEffect::Procedure {
                what,
                who: CoreRecipient::You,
            }],
        ))
    }

    /// Bludgeon Brawl: "Each noncreature, non-Equipment artifact is an
    /// Equipment with equip {X} and "Equipped creature gets +X/+0," where
    /// X is that artifact's mana value."
    pub(super) fn artifacts_are_equipment(&mut self) -> Result<AbilityDef, CompileError> {
        let mut equip = self.ability(&equip_ability(
            Cost {
                keyword: Some(ActivatedKeyword::OwnManaValue),
                ..Cost::default()
            },
            &[crate::ast::Target::Spec(TargetSpec::CreatureYouControl)],
        ))?;
        if let AbilityDef::Activated(ab) = &mut equip {
            ab.text = "Equip {X}, where X is this artifact's mana value".to_string();
        }
        let equip = self.pool.register_ability(equip);
        let pump = self
            .pool
            .register_ability(AbilityDef::Static(StaticAbility {
                affected: ObjFilter {
                    enchanted: true,
                    ..ObjFilter::default()
                },
                parts: vec![Modification::ModifyPtPer {
                    power: 1,
                    toughness: 0,
                    count: CountExpr::Total(Stat::ManaValue, ObjFilter::this()),
                }],
                condition: None,
            }));
        Ok(AbilityDef::Static(StaticAbility {
            affected: ObjFilter {
                types: TypeSet::of([CardType::Artifact]),
                not_types: TypeSet::of([CardType::Creature]),
                not_subtypes: SubtypeSet::from_slice(&[Subtype::EQUIPMENT]),
                ..ObjFilter::default()
            },
            parts: vec![
                Modification::AddSubtype(Subtype::EQUIPMENT),
                Modification::AddAbility(equip),
                Modification::AddAbility(pump),
            ],
            condition: None,
        }))
    }
}

fn triggered(trigger: TriggerSpec, effects: Vec<CoreEffect>) -> AbilityDef {
    AbilityDef::Triggered(TriggeredAbility {
        free_targets: 0,
        limit: TurnLimit::None,
        trigger,
        condition: None,
        targets: Vec::new(),
        effects,
        from_graveyard: false,
        from_exile: false,
    })
}

fn delayed(
    ability: antikythera_core::card::AbilityId,
    about: CoreRecipient,
    this_turn: bool,
    watch_source: bool,
) -> CoreEffect {
    CoreEffect::Delayed {
        ability,
        about,
        this_turn,
        watch_source,
    }
}
