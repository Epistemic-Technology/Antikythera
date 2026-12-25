//! Sentences one or two cards print and nothing else would reuse, written
//! `whole <words>`: the Oracle text beside the engine effects it means.

use antikythera_core::card::{
    AmongCost, CounterKind, Effect, Keyword, KeywordSet, Num, ObjFilter, PickCards, PickFrom,
    PickTo, Recipient, TypeSet, WholeAct,
};

/// A row of the table.
pub struct Row {
    /// What follows `whole`.
    pub words: &'static str,
    /// The Oracle text without its last period: `{who}` is the recipient
    /// after `by`, `{this}` the source.
    pub text: &'static str,
    pub effects: fn(Option<Recipient>) -> Vec<Effect>,
}

const fn act(act: WholeAct, who: Option<Recipient>) -> Effect {
    Effect::Whole { act, who }
}

const fn draw(n: u32) -> Effect {
    Effect::DrawCards {
        count: Num::N(n),
        who: Recipient::You,
    }
}

fn cast_among(count: Option<u8>) -> Effect {
    Effect::CastAmong {
        exiled: true,
        discarded: false,
        graveyard: false,
        count,
        filter: None,
        mv: None,
        below: false,
        cost: AmongCost::Free,
    }
}

pub const ROWS: &[Row] = &[
    Row {
        words: "types return",
        text: "each player chooses a creature type. Each player returns all creature cards of a type chosen this way from their graveyard to the battlefield",
        effects: |_| vec![act(WholeAct::TypesReturn { battlefield: true }, None)],
    },
    Row {
        words: "types to hand",
        text: "each player chooses a creature type and returns any number of cards of that type from their graveyard to their hand",
        effects: |_| vec![act(WholeAct::TypesReturn { battlefield: false }, None)],
    },
    Row {
        words: "keep seven",
        text: "each player chooses up to seven cards in their hand, then shuffles the rest into their library",
        effects: |_| vec![act(WholeAct::KeepSeven, None)],
    },
    Row {
        words: "lose mana",
        text: "each player loses all unspent mana",
        effects: |_| vec![act(WholeAct::LoseMana, None)],
    },
    Row {
        words: "attack tax this turn",
        text: "this turn, creatures can't attack unless their controller pays {X} for each attacking creature they control",
        effects: |_| vec![act(WholeAct::TurnTax { block: false }, None)],
    },
    Row {
        words: "block tax this turn",
        text: "this turn, creatures can't block unless their controller pays {X} for each blocking creature they control",
        effects: |_| vec![act(WholeAct::TurnTax { block: true }, None)],
    },
    Row {
        words: "pay to prevent",
        text: "{who} may pay any amount of mana. {this} deals 2 damage to {who}. Prevent X of that damage, where X is the amount of mana {who} paid this way",
        effects: |who| vec![act(WholeAct::PayToPrevent, who)],
    },
    Row {
        words: "tap mana lands",
        text: "{who} tap all lands with mana abilities they control and lose all unspent mana",
        effects: |who| vec![act(WholeAct::TapManaLands, who)],
    },
    Row {
        words: "pack damage",
        text: "tap all untapped Wolf creatures you control. Each Wolf tapped this way deals damage equal to its power to {who}. That creature deals damage equal to its power divided as its controller chooses among any number of those Wolves",
        effects: |who| vec![act(WholeAct::PackDamage, who)],
    },
    Row {
        words: "three zones",
        text: "{who} exiles the top card of their library, a card at random from their graveyard, and a card at random from their hand",
        effects: |who| vec![act(WholeAct::ExileThreeZones, who)],
    },
    Row {
        words: "cast one exiled",
        text: "you may cast a spell from among cards exiled this way without paying its mana cost",
        effects: |_| vec![cast_among(Some(1))],
    },
    Row {
        words: "cast two others",
        text: "you may cast up to two spells from among the other cards exiled this way without paying their mana costs",
        effects: |_| vec![act(WholeAct::SetPickedAside, None), cast_among(Some(2))],
    },
    Row {
        words: "cast others",
        text: "you may cast the other cards without paying their mana costs",
        effects: |_| vec![act(WholeAct::SetPickedAside, None), cast_among(None)],
    },
    Row {
        words: "hand gambit",
        text: "each player chooses a card in their hand. Then each player reveals their chosen card. The owner of each creature card revealed this way with the lowest mana value puts it onto the battlefield",
        effects: |_| vec![act(WholeAct::HandGambit, None)],
    },
    Row {
        words: "numbers wheel",
        text: "each player secretly chooses a number 0 or greater, then all players reveal those numbers simultaneously and determine the highest and lowest numbers revealed this way. {this} deals damage equal to the highest number to each player who chose that number. Each player who didn't choose the lowest number discards their hand, then draws seven cards",
        effects: |_| vec![act(WholeAct::NumbersWheel, None)],
    },
    Row {
        words: "numbers ogre",
        text: "each player secretly chooses a number. Then those numbers are revealed. Each player with the highest number loses that much life. If you are one of those players, put two +1/+1 counters on this creature",
        effects: |_| {
            vec![
                act(WholeAct::NumbersOgre, None),
                Effect::IfYouDo(vec![Effect::AddCounters {
                    kind: CounterKind::PlusOnePlusOne,
                    count: Num::N(2),
                    to: Recipient::Source,
                }]),
            ]
        },
    },
    Row {
        words: "bid life",
        text: "each player may bid life. You start the bidding with a bid of any number. In turn order, each player may top the high bid. The bidding ends if the high bid stands. The high bidder loses life equal to the high bid and draws four cards",
        effects: |_| vec![act(WholeAct::BidLife, None)],
    },
    Row {
        words: "guess top",
        text: "an opponent guesses whether the top card of your library is the chosen kind. Reveal that card. If they guessed right, remove {this} from combat. Otherwise, you draw a card and {this} can't be blocked this turn",
        effects: |_| {
            vec![
                act(WholeAct::GuessTop, None),
                Effect::IfYouDo(vec![Effect::RemoveFromCombat {
                    what: Recipient::Source,
                }]),
                Effect::Otherwise(vec![
                    draw(1),
                    Effect::Grant {
                        keywords: KeywordSet::of([Keyword::Unblockable]),
                        to: Recipient::Source,
                    },
                ]),
            ]
        },
    },
    Row {
        words: "guess name",
        text: "{who} guesses whether a card with that name is in your hand. You may reveal your hand. If you do and your opponent guessed wrong, draw a card",
        effects: |who| {
            vec![
                act(WholeAct::GuessName, who),
                Effect::IfYouDo(vec![draw(1)]),
            ]
        },
    },
    Row {
        words: "guess mana value",
        text: "choose a card in your hand. {who} guesses whether the card's mana value is greater than 4. If the player guessed wrong, you may cast the card without paying its mana cost",
        effects: |who| {
            vec![
                act(WholeAct::ChooseInHand, None),
                act(WholeAct::GuessManaValue, who),
                Effect::IfYouDo(vec![Effect::CastFree {
                    what: Some(Recipient::CreatedObject),
                    filter: None,
                    max_mv: None,
                    exile: false,
                    play: false,
                    more: antikythera_core::card::CastFreeMore::default(),
                }]),
            ]
        },
    },
    Row {
        words: "random creature",
        text: "choose a creature at random",
        effects: |_| vec![act(WholeAct::RandomCreature, None)],
    },
    Row {
        words: "discard any at random",
        text: "discard any number of cards at random",
        effects: |_| vec![act(WholeAct::DiscardAnyRandom, None)],
    },
    Row {
        words: "reveal three",
        text: "reveal the top three cards of your library",
        effects: |_| vec![act(WholeAct::RevealTop { count: 3 }, None)],
    },
    Row {
        words: "reveal five",
        text: "reveal the top five cards of your library",
        effects: |_| vec![act(WholeAct::RevealTop { count: 5 }, None)],
    },
    Row {
        words: "reveal six",
        text: "reveal the top six cards of your library",
        effects: |_| vec![act(WholeAct::RevealTop { count: 6 }, None)],
    },
    Row {
        words: "owner of it loses",
        text: "its owner loses the game",
        effects: |_| vec![act(WholeAct::TriggeringOwnerLoses, None)],
    },
    Row {
        words: "least power destroyed",
        text: "destroy the creature with the least power. It can't be regenerated. If two or more creatures are tied for least power, you choose one of them",
        effects: |_| vec![act(WholeAct::LeastPowerDestroyed, None)],
    },
    Row {
        words: "exile two of ten",
        text: "look at the top ten cards of your library, exile up to two creature cards from among them, then shuffle",
        effects: |_| vec![act(WholeAct::ExileTwoOfTen, None)],
    },
    Row {
        words: "creature from any graveyard",
        text: "put a creature card from any graveyard onto the battlefield under your control",
        effects: |_| vec![act(WholeAct::AnyGraveyardCreature, None)],
    },
    Row {
        words: "creature from a graveyard",
        text: "you put a creature card from a graveyard onto the battlefield under your control",
        effects: |_| vec![act(WholeAct::AnyGraveyardCreature, None)],
    },
    Row {
        words: "color spared",
        text: "each player chooses a color. Then exile each permanent unless it's colorless or it's only the color its controller chose",
        effects: |_| vec![act(WholeAct::ColorSpared, None)],
    },
    Row {
        words: "give revealed",
        text: "{who} may choose to put those cards into your hand. If they don't, put those cards into your graveyard and draw five cards",
        effects: |who| vec![act(WholeAct::GiveRevealed, who)],
    },
    Row {
        words: "opponent exiles and casts",
        text: "an opponent exiles a nonland card from among them, then you put the rest into your hand. That opponent may cast the exiled card without paying its mana cost",
        effects: |_| {
            vec![
                Effect::PickCards(Box::new(PickCards {
                    who: None,
                    from: PickFrom::Revealed,
                    count: 1,
                    up_to: false,
                    filter: ObjFilter {
                        not_types: TypeSet::of([antikythera_core::card::CardType::Land]),
                        ..ObjFilter::default()
                    },
                })),
                Effect::MovePicked {
                    others: true,
                    to: PickTo::Hand,
                },
                Effect::MovePicked {
                    others: false,
                    to: PickTo::Exile,
                },
                act(WholeAct::OpponentCasts, None),
            ]
        },
    },
];
