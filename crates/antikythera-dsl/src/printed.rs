//! Sentences one card prints in words of its own: what the renderer prints
//! for the card's statements, beside the Oracle wording of the same thing.
//!
//! This is for wording only. Both sides must mean the same, and the left
//! side must say everything the right side does (an amount, a duration, who
//! acts, what is a target): a difference in meaning belongs in the card
//! language. A wording three or more cards share belongs in the renderer.
//! `tests/printed.rs` checks that every row is still used.

/// A card's rows: its full name, then each wording and what it becomes.
pub struct Row {
    pub card: &'static str,
    pub wording: &'static [(&'static str, &'static str)],
}

const fn row(card: &'static str, wording: &'static [(&'static str, &'static str)]) -> Row {
    Row { card, wording }
}

/// In alphabetical order, for the search in [`reword`].
pub const ROWS: &[Row] = &[
    row(
        "Academy Elite",
        &[(
            "a number of +1/+1 counters on it equal to the number of instant or sorcery cards",
            "X +1/+1 counters on it, where X is the number of instant and sorcery cards",
        )],
    ),
    row(
        "Aisha of Sparks and Smoke",
        &[(
            "Whenever Aisha of Sparks and Smoke deals",
            "Whenever Aisha deals",
        )],
    ),
    row(
        "Alibou, Ancient Witness",
        &[(
            "any target, where X is the number of tapped artifacts you control. You scry X.",
            "any target and you scry X, where X is the number of tapped artifacts you control.",
        )],
    ),
    row(
        "Animate Artifact",
        &[(
            "is a noncreature permanent, it is an",
            "isn't a creature, it's an",
        )],
    ),
    row(
        "Banish into Fable",
        &[
            (
                "When you cast this spell, if this spell was cast from your hand, if you control an artifact, copy this spell. You may choose new targets for the copy. Then if you control an enchantment, copy this spell. You may choose new targets for the copy.",
                "When you cast this spell from your hand, copy it if you control an artifact, then copy it if you control an enchantment. You may choose new targets for the copies.",
            ),
            ("Create a 2/2 white Knight", "You create a 2/2 white Knight"),
        ],
    ),
    row(
        "Bellowing Fiend",
        &[(
            "to a creature, it deals",
            "to a creature, this creature deals",
        )],
    ),
    row(
        "Bob, Reluctant HYDRA Agent",
        &[("return him to its owner's", "return him to his owner's")],
    ),
    row(
        "Bone Mask",
        &[(
            "Exile that many cards from the top of your library.",
            "Exile cards from the top of your library equal to the damage prevented this way.",
        )],
    ),
    row(
        "Borborygmos and Fblthp",
        &[(
            "one or more land cards this way",
            "one or more cards this way",
        )],
    ),
    row(
        "Breathkeeper Seraph",
        &[
            ("Flying\nSoulbond", "Flying, soulbond"),
            (
                "As long as this creature is paired",
                "As long as Breathkeeper Seraph is paired",
            ),
        ],
    ),
    row(
        "Broodcaller Scourge",
        &[("to the amount of damage dealt from", "to that damage from")],
    ),
    row(
        "Cataclysm",
        &[(
            "chooses an artifact, a creature, an enchantment, and a land from among the permanents they control, then",
            "chooses from among the permanents they control an artifact, a creature, an enchantment, and a land, then",
        )],
    ),
    row(
        "Chaos Harlequin",
        &[
            ("If it's a land card", "If that card is a land card"),
            ("Otherwise, it gets", "Otherwise, this creature gets"),
        ],
    ),
    row(
        "Chaos Warp",
        &[
            (
                " library. Then that player reveals",
                " library, then reveals",
            ),
            (
                "If that card is a permanent card, that player puts that card onto",
                "If it's a permanent card, they put it onto",
            ),
        ],
    ),
    row(
        "Cloud's Limit Break",
        &[(
            "target tapped creatures controlled by different players",
            "target tapped creatures with different controllers",
        )],
    ),
    row(
        "Corpse Harvester",
        &[(
            "a Swamp card. Reveal those cards, put them into your hand",
            "a Swamp card, reveal them, put them into your hand",
        )],
    ),
    row(
        "Curse of Clinging Webs",
        &[("exile it and create", "exile it and you create")],
    ),
    row(
        "Danny Pink",
        &[(
            ", if it's the first time counters have been put on that creature this turn,",
            " for the first time each turn,",
        )],
    ),
    row(
        "Dream Fighter",
        &[(
            "this creature phases out. That creature phases out.",
            "this creature and that creature phase out.",
        )],
    ),
    row(
        "Dreampod Druid",
        &[("if it's enchanted", "if this creature is enchanted")],
    ),
    row(
        "Edea, Possessed Sorceress",
        &[(
            "Whenever Edea or another creature you control but don't own dies",
            "Whenever a creature you control but don't own dies",
        )],
    ),
    row(
        "Elder Spawn",
        &[(
            "you may sacrifice an Island. If you don't, sacrifice this creature and it deals",
            "unless you sacrifice an Island, sacrifice this creature and it deals",
        )],
    ),
    row(
        "Electric Seaweed",
        &[("dies, it deals", "dies, this creature deals")],
    ),
    row(
        "Elektra, Femme Fatale",
        &[("you may she deals", "you may have her deal")],
    ),
    row(
        "Empty the Laboratory",
        &[(
            "Sacrifice X Zombies. Reveal cards from the top of your library until you reveal that many Zombie creature cards. Put those Zombie creature cards onto",
            "Sacrifice X Zombies, then reveal cards from the top of your library until you reveal a number of Zombie creature cards equal to the number of Zombies sacrificed this way. Put those cards onto",
        )],
    ),
    row(
        "Epistolary Librarian",
        &[(
            "a spell from your hand with mana value less than or equal to the number of attacking creatures without paying its mana cost.",
            "a spell with mana value X or less from your hand without paying its mana cost, where X is the number of attacking creatures.",
        )],
    ),
    row(
        "Eshki, Temur's Roar",
        &[
            (
                "If that spell is a permanent with power 4 or greater",
                "If that spell's power is 4 or greater",
            ),
            (
                "If that spell is a permanent with power 6 or greater, it deals damage to each opponent equal to its power",
                "If that spell's power is 6 or greater, Eshki deals damage equal to Eshki's power to each opponent",
            ),
        ],
    ),
    row(
        "Evereth, Viceroy of Plunder",
        &[
            ("a Treasure, it gains", "a Treasure, Evereth gains"),
            (
                "it deals damage to each opponent equal to its power",
                "Evereth deals damage equal to its power to each opponent",
            ),
        ],
    ),
    row(
        "Fang, Roku's Companion",
        &[
            (
                "if it wasn't a Spirit, return him to",
                "if he wasn't a Spirit, return this card to",
            ),
            (
                "It's a Spirit in addition to its other",
                "He's a Spirit in addition to his other",
            ),
        ],
    ),
    row(
        "Felothar the Steadfast",
        &[(
            "then discard cards equal to the sacrificed creature's power",
            "then discard cards equal to its power",
        )],
    ),
    row(
        "Fire Nation Turret",
        &[("Remove 50 charge", "Remove fifty charge")],
    ),
    row(
        "From the Ashes",
        &[(
            "Then shuffle.",
            "Then each player who searched their library this way shuffles.",
        )],
    ),
    row(
        "Gandalf, Party Guest",
        &[(
            "an instant or sorcery spell from your hand with mana value less than or equal to twice the number of legendary Wizards you control without paying its mana cost.",
            "an instant or sorcery spell with mana value X or less from your hand without paying its mana cost, where X is twice the number of legendary Wizards you control.",
        )],
    ),
    row(
        "Grand Master of Flowers",
        &[(
            "loyalty counters on it, he has base power and toughness 7/7, is a creature, is a Dragon God in addition to its other types, has flying, and has indestructible.",
            "loyalty counters on him, he's a 7/7 Dragon God creature with flying and indestructible.",
        )],
    ),
    row(
        "Hansk, Slayer Zealot",
        &[
            (
                "three 2/2 black Zombie creature tokens named Walker",
                "three Walker tokens",
            ),
            ("Hansk deals 2", "Hansk, Slayer Zealot deals 2"),
        ],
    ),
    row(
        "Hate Mirage",
        &[(
            "Create a token that's a copy of up to two target creatures you don't control. They gain haste.",
            "Choose up to two target creatures you don't control. For each of those creatures, create a token that's a copy of that creature. Those tokens gain haste.",
        )],
    ),
    row(
        "Hecatomb",
        &[("sacrifice it unless", "sacrifice this enchantment unless")],
    ),
    row(
        "Hourglass of the Lost",
        &[
            (
                "from this artifact, Exile it:",
                "from this artifact and exile it:",
            ),
            ("each nonland card with", "each nonland permanent card with"),
        ],
    ),
    row(
        "Inspired Skypainter",
        &[("it becomes prepared", "this creature becomes prepared")],
    ),
    row(
        "Intuition",
        &[(
            "chooses one of those cards. Put the chosen card",
            "chooses one. Put that card",
        )],
    ),
    row(
        "Irenicus's Vile Duplication",
        &[(
            "except it isn't legendary and it has flying",
            "except the token has flying and it isn't legendary",
        )],
    ),
    row(
        "Jack of Hearts, Volatile Hero",
        &[(
            "damage to each creature equal to his power",
            "damage equal to his power to each creature",
        )],
    ),
    row(
        "Katara, Seeking Revenge",
        &[("unless this spell's additional", "unless her additional")],
    ),
    row(
        "Kes, Evolving Telepath",
        &[
            (
                "number of time counters on Kes",
                "number of time counters on her",
            ),
            (
                "if it has nine or more time counters on it",
                "if she has nine or more time counters on her",
            ),
        ],
    ),
    row(
        "Kirtar's Wrath",
        &[(
            "instead destroy all creatures. They can't be regenerated, then create two 1/1 white Spirit creature tokens with flying.",
            "instead destroy all creatures, then create two 1/1 white Spirit creature tokens with flying. Creatures destroyed this way can't be regenerated.",
        )],
    ),
    row("Knuckles the Echidna", &[("30 or more", "thirty or more")]),
    row(
        "Krosan Verge",
        &[(
            "a Plains card. Put those cards onto",
            "a Plains card, put them onto",
        )],
    ),
    row(
        "Maestro's Gift",
        &[("It gains haste", "That token gains haste")],
    ),
    row(
        "Magmasaur",
        &[(
            "sacrifice it and it deals damage to each creature without flying and each player equal to the number of +1/+1 counters on this creature.",
            "sacrifice this creature and it deals damage equal to the number of +1/+1 counters on it to each creature without flying and each player.",
        )],
    ),
    row(
        "Malignant Growth",
        &[
            (
                "draws a card for each growth",
                "draws an additional card for each growth",
            ),
            (
                "on this enchantment. This enchantment deals damage to that player equal to the number of cards drawn this way",
                "on this enchantment, then this enchantment deals damage to the player equal to the number of cards they drew this way",
            ),
        ],
    ),
    row(
        "Minion of Leshrac",
        &[(
            "sacrifice another creature. If a player is dealt damage this way, tap this creature",
            "sacrifice a creature other than this creature. If this creature deals damage to you this way, tap it",
        )],
    ),
    row(
        "Mirko, Obsessive Theorist",
        &[(
            "with lesser power from",
            "with power less than Mirko's from",
        )],
    ),
    row(
        "Octopus Umbra",
        &[("8/8 and \"Whenever", "8/8 and has \"Whenever")],
    ),
    row(
        "Persistent Constrictor",
        &[
            (
                "that player loses 1 life. Put a",
                "they lose 1 life and you put a",
            ),
            ("creature that player controls", "creature they control"),
        ],
    ),
    row(
        "Pollen Remedy",
        &[(
            "next 6 damage that would be dealt this turn to any number of targets, divided as you choose instead",
            "next 6 damage this way instead",
        )],
    ),
    row(
        "Princess Yue",
        &[
            (
                "if it was a nonland creature, return her to",
                "if she was a nonland creature, return this card to",
            ),
            (
                "It becomes a land named Moon. It gains",
                "She's a land named Moon. She gains",
            ),
        ],
    ),
    row(
        "Relic of Sauron",
        &[("{U} and/or {B} and/or {R}", "{U}, {B}, and/or {R}")],
    ),
    row(
        "Renewed Solidarity",
        &[(
            "for each token you control that entered this turn of the chosen type, create a token that's a copy of that permanent",
            "for each token you control of the chosen type that entered this turn, create a token that's a copy of it",
        )],
    ),
    row(
        "Rev, Tithe Extractor",
        &[
            (
                "a Treasure token. Look at",
                "a Treasure token, then look at",
            ),
            (
                "cast spells from among those cards for",
                "cast that card for",
            ),
        ],
    ),
    row(
        "Rhystic Tutor",
        &[(
            "Search your library for a card, put that card into your hand, then shuffle unless any player pays {2}.",
            "Unless any player pays {2}, search your library for a card, put that card into your hand, then shuffle.",
        )],
    ),
    row(
        "Riptide Mangler",
        &[(
            "equal to the power of target creature.",
            "equal to target creature's power.",
        )],
    ),
    row(
        "Rith, the Awakener",
        &[(
            "permanent of the chosen color on the battlefield",
            "permanent of that color",
        )],
    ),
    row(
        "Scouting Trek",
        &[(
            "reveal them, then shuffle and put those cards on top in any order.",
            "reveal those cards, then shuffle and put them on top.",
        )],
    ),
    row(
        "Serpent Generator",
        &[("Whenever this token deals", "Whenever this creature deals")],
    ),
    row(
        "She-Hulk, Wallbreaker",
        &[(
            "counter on it for each creature",
            "counter on that Hero for each creature",
        )],
    ),
    row(
        "Shilgengar, Sire of Famine",
        &[
            (
                "If the sacrificed permanent was an Angel",
                "If you sacrificed an Angel this way",
            ),
            (
                "equal to the sacrificed creature's toughness",
                "equal to its toughness",
            ),
            ("six Bloods", "six Blood tokens"),
            (
                "to the battlefield. Put a finality counter on each of those creatures. Those creatures become",
                "to the battlefield with a finality counter on it. Those creatures are",
            ),
        ],
    ),
    row(
        "Splinter, Aging Champion",
        &[(
            "you and target opponent each",
            "you and another target player each",
        )],
    ),
    row(
        "Summon: Valefor",
        &[
            (
                "creatures they control they control",
                "creatures they control",
            ),
            ("to its owner's hand", "to their owners' hands"),
        ],
    ),
    row(
        "Superior Numbers",
        &[
            ("Choose target opponent. ", ""),
            (
                "you control minus the number of creatures they control",
                "you control in excess of the number of creatures target opponent controls",
            ),
        ],
    ),
    row(
        "Tataru Taru",
        &[("if it's not their turn", "if it isn't that player's turn")],
    ),
    row(
        "Tek",
        &[
            (
                " as long as you control a Plains.\nThis creature has",
                " as long as you control a Plains, has",
            ),
            ("an Island.\nThis creature gets", "an Island, gets"),
            ("a Swamp.\nThis creature has", "a Swamp, has"),
            ("a Mountain.\nThis creature has", "a Mountain, and has"),
        ],
    ),
    row(
        "The Meep",
        &[(
            "until end of turn, creatures you control have base power and toughness X/X, where",
            "creatures you control have base power and toughness X/X until end of turn, where",
        )],
    ),
    row(
        "Time Bomb",
        &[(
            "It deals damage to each creature and each player equal to the number of time counters on it.",
            "This artifact deals damage equal to the number of time counters on it to each creature and each player.",
        )],
    ),
    row(
        "Tobias, Doomed Conqueror",
        &[(
            "nontoken creature that died under your control this turn",
            "nontoken creature you controlled that died this turn",
        )],
    ),
    row(
        "Toph, Greatest Earthbender",
        &[("to cast Toph", "to cast her")],
    ),
    row(
        "Treva, the Renewer",
        &[(
            "permanent of the chosen color on the battlefield",
            "permanent of that color",
        )],
    ),
    row(
        "Tribal Golem",
        &[
            ("a Beast.\nThis creature has", "a Beast,"),
            ("a Goblin.\nThis creature has", "a Goblin,"),
            ("a Soldier.\nThis creature has", "a Soldier,"),
            ("a Wizard.\nThis creature has", "a Wizard, and"),
            ("this creature.\" as", "this creature\" as"),
        ],
    ),
    row(
        "Ultimate Nullification",
        &[(
            "Exile all creatures. Exile all graveyards.",
            "Exile all creatures and graveyards.",
        )],
    ),
    row(
        "Varchild, Betrayer of Kjeldor",
        &[(
            "can't block.\nSurvivors your opponents control can't attack",
            "can't block, and they can't attack",
        )],
    ),
    row(
        "Vow of Flight",
        &[(
            "+2/+2 and has flying.\nEnchanted creature can't",
            "+2/+2, has flying, and can't",
        )],
    ),
    row(
        "Winds of Abandon",
        &[(
            "a basic land card, put it onto the battlefield tapped, then shuffle.",
            "a basic land card. Those players put those cards onto the battlefield tapped, then shuffle.",
        )],
    ),
    row(
        "Witch of the Moors",
        &[("and return up to one", "and you return up to one")],
    ),
    row(
        "Worldly Tutor",
        &[("put that card on top", "put the card on top")],
    ),
    row(
        "Yuna, Grand Summoner",
        &[(
            "control dies, if it had counters on it, you may put a number of +1/+1 counters on target creature equal to the number of counters on it.",
            "control is put into a graveyard from the battlefield, if it had one or more counters on it, you may put that number of +1/+1 counters on target creature.",
        )],
    ),
    row(
        "Zoological Study",
        &[(
            "Mill five cards. Put a creature card from among the cards milled this way into your hand.",
            "Mill five cards, then return a creature card milled this way to your hand.",
        )],
    ),
];

/// `text`, a card's rendered text, with its own rows applied.
pub fn reword(card: &str, text: String) -> String {
    let Ok(i) = ROWS.binary_search_by(|r| r.card.cmp(card)) else {
        return text;
    };
    ROWS[i].wording.iter().fold(text, |text, (plain, printed)| {
        text.replacen(plain, printed, 1)
    })
}
