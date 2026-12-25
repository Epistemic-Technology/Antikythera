//! Sentences one card words its own way.
//!
//! Each pair is a sentence as the ordinary forms print it and as Oracle
//! does, the same in meaning. A pair says enough of its sentence that no
//! other card prints the first by itself (the gate checks every card), and
//! belongs here only if no rule about wording would tell the two apart.

use crate::text::Text;

const PRINTED: &[(&str, &str)] = &[
    // Bedlam, Song of Serenity: a rule about all creatures, and what they
    // can't do, never begins with "all".
    ("All creatures can't ", "Creatures can't "),
    (
        "All creatures that are enchanted can't ",
        "Creatures that are enchanted can't ",
    ),
    // Rhino, Terrible Trampler.
    ("target another creatures", "other target creatures"),
    // Count Nefaria.
    (
        "you've sacrificed a  this turn",
        "you've sacrificed a permanent this turn",
    ),
    // Liliana's Talent.
    (
        "Enchant planeswalker\nEnchanted creature ",
        "Enchant planeswalker\nEnchanted planeswalker ",
    ),
    (
        "Whenever a creature deals damage to enchanted permanent, destroy that creature.",
        "Whenever a creature deals damage to enchanted planeswalker, destroy that creature.",
    ),
    // Alex Wilder, Runaway.
    (
        ", if it was cast from anywhere other than your hand, it gets +2/+0",
        ", if you cast it from anywhere other than your hand, it gets +2/+0",
    ),
    // Allosaurus Shepherd.
    (
        "base power and toughness 5/5 and becomes a Dinosaur in addition to its other types.",
        "base power and toughness 5/5 and becomes a Dinosaur in addition to its other creature types.",
    ),
    // Ambush Commander.
    (
        "Each Forest you control has base power and toughness 1/1, is green in addition to its other colors, is a creature in addition to its other types, and is an Elf in addition to its other types.",
        "Forests you control are 1/1 green Elf creatures that are still lands.",
    ),
    // Archon of Valor's Reach.
    (
        "Players can't cast of the chosen type spells.",
        "Players can't cast spells of the chosen type.",
    ),
    // Balan, Wandering Knight.
    (
        "Attach each Equipment you control to Balan.",
        "Attach all Equipment you control to Balan.",
    ),
    // Basandra, Battle Seraph.
    (
        "During combat, players can't cast spells.",
        "Players can't cast spells during combat.",
    ),
    // Breaking Point.
    (
        "If no one does, destroy all creatures. They can't be regenerated.",
        "If no one does, destroy all creatures. Creatures destroyed this way can't be regenerated.",
    ),
    // Breath of the Sleepless: whose turn it is can't change before the
    // ability resolves.
    (
        "Whenever you cast a creature spell, if it's not your turn, tap ",
        "Whenever you cast a creature spell during an opponent's turn, tap ",
    ),
    // Cait Sith, Fortune Teller.
    (
        "When you do, target creature you control gets +X/+0 until end of turn, where X is the exiled card's mana value.",
        "When you exile a card this way, target creature you control gets +X/+0 until end of turn, where X is that card's mana value.",
    ),
    // Captain America, Unbowed.
    (
        "enters, soldiers and Heroes you control",
        "enters, Soldiers and Heroes you control",
    ),
    // Chrome Mox.
    (
        "nonland card from your hand.\n{T}: Add one mana of any of the exiled cards' colors.",
        "nonland card from your hand.\n{T}: Add one mana of any of the exiled card's colors.",
    ),
    // Cloud, Ex-SOLDIER.
    (
        "Then if Cloud's power is 7 or greater,",
        "Then if Cloud has power 7 or greater,",
    ),
    // Contaminant Grafter.
    (
        "deal combat damage to a player, proliferate.\nCorrupted",
        "deal combat damage to one or more players, proliferate.\nCorrupted",
    ),
    // Custody Battle.
    (
        "target opponent gains control of this creature unless you sacrifices a land of their choice.",
        "target opponent gains control of this creature unless you sacrifice a land.",
    ),
    // Dance of the Manse.
    (
        "enchantment cards with mana value X or less from your graveyard to the battlefield. If X is 6 or more, those",
        "enchantment cards each with mana value X or less from your graveyard to the battlefield. If X is 6 or more, those",
    ),
    // Darksteel Mutation.
    (
        "is an Insect artifact creature with base power and toughness 0/1. It has indestructible and loses all other abilities.",
        "is an Insect artifact creature with base power and toughness 0/1 and has indestructible, and it loses all other abilities, card types, and creature types.",
    ),
    // Disciple of Perdition.
    (
        "If you have exactly 13 life, choose both instead.\n• You draw a card and lose 1 life.",
        "If you have exactly 13 life, you may choose both instead.\n• You draw a card and you lose 1 life.",
    ),
    // Doorman.
    (
        "Until end of turn, target creature gains \"This creature can't be blocked by creatures with power 2 or less or Walls.\"",
        "Until end of turn, target creature can't be blocked by creatures with power 2 or less and/or Walls.",
    ),
    // Duelist's Flame.
    (
        "You may exile a nonland card from among them. Put the rest on the bottom of your library in a random order. You may cast that card without paying its mana cost.\"",
        "Exile up to one nonland card from among them and put the rest on the bottom of your library in a random order. You may cast the exiled card without paying its mana cost.\"",
    ),
    // Echo Chamber.
    (
        "Create a token that's a copy of target creature of an opponent's choice they control. It gains haste until end of turn. At the beginning of the next end step, exile that token.",
        "An opponent chooses target creature they control. Create a token that's a copy of that creature. That token gains haste until end of turn. Exile the token at the beginning of the next end step.",
    ),
    // Endbringer's Revel.
    (
        " Activate only as a sorcery. Any player may activate this ability.",
        " Any player may activate this ability but only as a sorcery.",
    ),
    // Faldorn, Dread Wolf Herald.
    (
        "Whenever you cast a spell from exile and whenever a land you control enters from exile, create a 2/2",
        "Whenever you cast a spell from exile or a land you control enters from exile, create a 2/2",
    ),
    // Feldon of the Third Path.
    (
        "a copy of target creature card from your graveyard, except it's an artifact in addition to its other types. It gains haste. At the beginning of the next end step, sacrifice that token.",
        "a copy of target creature card in your graveyard, except it's an artifact in addition to its other types. It gains haste. Sacrifice it at the beginning of the next end step.",
    ),
    // Forget.
    (
        "Target player discards two cards, then draws that many cards.",
        "Target player discards two cards, then draws as many cards as they discarded this way.",
    ),
    // Hawkeye, Avenging Archer.
    (
        "Whenever a creature an opponent controls dealt damage by Hawkeye this turn dies, draw a card.",
        "Whenever a creature an opponent controls dies, if Hawkeye dealt damage to it this turn, draw a card.",
    ),
    // Herald's Horn.
    (
        "Creature spells of the chosen type you cast cost {1} less",
        "Creature spells you cast of the chosen type cost {1} less",
    ),
    // Hog-Monkey Rampage.
    (
        "on the creature you control if its power is 4 or greater.",
        "on the creature you control if it has power 4 or greater.",
    ),
    // Ichorid.
    (
        "you may exile another black creature card from your graveyard. If you do, return this card from your graveyard to the battlefield.",
        "you may exile a black creature card other than this card from your graveyard. If you do, return this card to the battlefield.",
    ),
    // Katsumasa, the Animator.
    (
        "If it's a non-Vehicle permanent, it has base power and toughness 1/1",
        "If it's not a Vehicle, it has base power and toughness 1/1",
    ),
    // Knickknack Ouphe.
    (
        "any number of Aura cards with mana value X or less from among them onto the battlefield. Put the rest on the bottom",
        "any number of Aura cards with mana value X or less from among them onto the battlefield. Then put all cards revealed this way that weren't put onto the battlefield on the bottom",
    ),
    // Kry Shield.
    (
        "dealt by target creature you control this turn. That creature gets +0/+X until end of turn, where X is that creature's mana value.",
        "dealt this turn by target creature you control. That creature gets +0/+X until end of turn, where X is its mana value.",
    ),
    // Kwain, Itinerant Meddler.
    (
        "Each player may draw a card, then each player who does gains",
        "Each player may draw a card, then each player who drew a card this way gains",
    ),
    // Living Lands, Nature's Revolt.
    (
        "Each Forest is a 1/1 creature.",
        "All Forests are 1/1 creatures that are still lands.",
    ),
    (
        "Each land is a 2/2 creature.",
        "All lands are 2/2 creatures that are still lands.",
    ),
    // Malicious Affliction.
    (
        "Morbid — When you cast this spell, if a creature died this turn, you may copy this spell and",
        "Morbid — When you cast this spell, if a creature died this turn, you may copy Malicious Affliction and",
    ),
    // Mana Vapors.
    (
        "Each land target player controls doesn't untap during its controller's next untap step.",
        "Lands target player controls don't untap during their next untap step.",
    ),
    // Martyrs of Korlis.
    (
        "dealt to you by artifact sources is dealt to this creature instead.",
        "dealt to you by artifacts is dealt to this creature instead.",
    ),
    // Molten Lavamancer: one source damages all of them at once, and the
    // ability triggers once a turn anyway.
    (
        "noncombat damage to an opponent, if it's your turn, you create a 1/1 red Elemental",
        "noncombat damage to one or more of your opponents during your turn, you create a 1/1 red Elemental",
    ),
    // Mu Yanling.
    (
        "Tap all creatures your opponents control. Take an extra turn after this one.",
        "Tap all creatures your opponents control. You take an extra turn after this one.",
    ),
    // Obelisk of Undoing.
    (
        "target permanent you own you control to your hand",
        "target permanent you both own and control to your hand",
    ),
    // Once Upon a Time.
    (
        "you've cast this game, you may cast this spell without paying",
        "you've cast this game, you may cast it without paying",
    ),
    // Origin of Black Widow.
    (
        "gain deathtouch until end of turn.\nIII — Each opponent loses 1 life for each creature card in that player's graveyard.",
        "gain deathtouch until end of turn.\nIII — Each opponent loses 1 life for each creature card in their graveyard.",
    ),
    // Phenomenon Investigators.
    (
        "you may return a nonland permanent you own to its owner's hand.",
        "you may return a nonland permanent you own to your hand.",
    ),
    // Planar Guide.
    (
        "Exile all creatures. At the beginning of the next end step, return those cards to the battlefield under their owner's control.",
        "Exile all creatures. At the beginning of the next end step, return those cards to the battlefield under their owners' control.",
    ),
    // Power Artifact.
    (
        "Activated abilities of enchanted artifact cost {2} less",
        "Enchanted artifact's activated abilities cost {2} less",
    ),
    // Prosper, Tome-Bound.
    (
        "Pact Boon — Whenever you play a land from exile or cast a spell from exile,",
        "Pact Boon — Whenever you play a card from exile,",
    ),
    // Psychic Allergy.
    (
        "nontoken permanents they control of the chosen color.",
        "nontoken permanents of the chosen color they control.",
    ),
    // Psychomancer.
    (
        "Whenever this creature or another nontoken artifact you control dies or is put into exile from the battlefield, target opponent",
        "Whenever this creature or another nontoken artifact you control is put into a graveyard from the battlefield or is put into exile from the battlefield, target opponent",
    ),
    // Rashka the Slayer.
    (
        "Whenever Rashka blocks by one or more black creatures",
        "Whenever Rashka blocks one or more black creatures",
    ),
    // Reveka, Wizard Savant.
    (
        "Reveka deals 2 damage to any target. She doesn't untap",
        "Reveka deals 2 damage to any target and doesn't untap",
    ),
    (
        "Reveka deals 2 damage to any target. It doesn't untap",
        "Reveka deals 2 damage to any target and doesn't untap",
    ),
    // Sand Scout.
    (
        "from anywhere, create a 1/1 Sand Warrior creature token that's red, green, and white.",
        "from anywhere, create a 1/1 red, green, and white Sand Warrior creature token.",
    ),
    // Serendib Djinn.
    (
        "sacrifice a land. If you sacrificed an Island this way,",
        "sacrifice a land. If you sacrifice an Island this way,",
    ),
    // Snort.
    (
        "deals 5 damage to each opponent who does.",
        "deals 5 damage to each opponent who discarded their hand this way.",
    ),
    // Stature, Young Avenger.
    (
        "Stature's base power and toughness become 4/4 until end of turn.",
        "Stature has base power and toughness 4/4 until end of turn.",
    ),
    // Swarmyard Massacre.
    (
        "that's an Insect or Rat or Spider or Squirrel.",
        "that's an Insect, Rat, Spider, or Squirrel.",
    ),
    // Taeko, the Patient Avalanche.
    (
        "leaves the battlefield without dying, scry 1 and",
        "leaves the battlefield, if it didn't die, scry 1 and",
    ),
    // The Blue Spirit.
    (
        "The first creature spell you cast each turn costs {0} less to cast and can be cast as though it had flash.",
        "You may cast the first creature spell you cast each turn as though it had flash.",
    ),
    (
        "Whenever a nontoken creature you control enters, if during combat, draw",
        "Whenever a nontoken creature you control enters during combat, draw",
    ),
    // The Horus Heresy.
    (
        "each player chooses a creature . Destroy those creatures.",
        "each player chooses a creature. Destroy each creature chosen this way.",
    ),
    // Thurid, Mare of Destiny.
    (
        "cast a Pegasus or Unicorn or Horse creature spell",
        "cast a Pegasus, Unicorn, or Horse creature spell",
    ),
    // Tifa, Martial Artist: creatures you control damage a player on your
    // turn.
    (
        "untap all creatures you control. If it's the first combat phase of the turn, there",
        "untap all creatures you control. If it's the first combat phase of your turn, there",
    ),
    // Tourach's Gate.
    (
        "remove a time counter from this Aura. If it has no time counters on it, sacrifice it.",
        "remove a time counter from this Aura. If there are no time counters on this Aura, sacrifice it.",
    ),
    (
        "Tap enchanted permanent: Attacking creatures you control get +2/-1",
        "Tap enchanted land: Attacking creatures you control get +2/-1",
    ),
    // U.S.S. Enterprise-C, Time-Tossed.
    (
        "Enterprise-C enters or is put into a graveyard from the battlefield,",
        "Enterprise-C enters or dies,",
    ),
    // Vault 101: Birthday Party.
    (
        "onto the battlefield. If you do, if it's an Equipment, you may attach it",
        "onto the battlefield. If an Equipment is put onto the battlefield this way, you may attach it",
    ),
    // Virtual Assistant.
    (
        "Whenever you cast a spell, if that spell was cast using teamwork, create",
        "Whenever you cast a spell using teamwork, create",
    ),
    // Vision, Spectral Synthezoid.
    (
        "cast a noncreature spell or a Robot spell from your hand",
        "cast a noncreature or Robot spell from your hand",
    ),
    // Voq, Torchbearer.
    (
        "enter as a copy of any creature card in a graveyard, except he's a Klingon Spy in addition to his other types and he has menace.",
        "enter as a copy of a creature card in a graveyard, except he's a Klingon Spy in addition to his other types and has menace.",
    ),
    // Wayward Angel.
    (
        "is black, and has trample and \"At the beginning of your upkeep, sacrifice a creature.\"",
        "is black, has trample, and has \"At the beginning of your upkeep, sacrifice a creature.\"",
    ),
    // Wilhelt, the Rotcleaver.
    (
        "Whenever another Zombie you control without decayed dies,",
        "Whenever another Zombie you control dies, if it didn't have decayed,",
    ),
    // Wormfang Behemoth.
    (
        "exile all the cards from your hand.\nWhen this creature leaves the battlefield, return the exiled cards to their owners' hands.",
        "exile all cards from your hand.\nWhen this creature leaves the battlefield, return the exiled cards to their owner's hand.",
    ),
];

/// `text` with the sentences above as Oracle prints them.
pub(super) fn as_printed(mut text: String) -> String {
    for (plain, printed) in PRINTED {
        if text.has(plain) {
            text = text.sub(plain, printed);
        }
    }
    text
}
