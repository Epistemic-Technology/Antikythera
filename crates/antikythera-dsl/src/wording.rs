//! Phrases a card prints in other words than the renderer's, chosen by the
//! card with `wording <words>` in its header.
//!
//! The renderer picks one noun for each back-reference ("that creature",
//! "it"); Oracle text of different years picks others for the same object.
//! A row is one such pair of phrases. **Both must mean the same on every
//! card that names the row**: the effects are written in the card language
//! as always, and a row never stands in for a form that is missing. A
//! difference in meaning (another player, another moment, "may" or not,
//! "target" or not) needs a form of its own.

/// A row of the table.
pub struct Row {
    /// What follows `wording`.
    pub words: &'static str,
    /// The phrase as the renderer prints it.
    pub plain: &'static str,
    /// The phrase as the card prints it.
    pub printed: &'static str,
}

const fn row(words: &'static str, plain: &'static str, printed: &'static str) -> Row {
    Row {
        words,
        plain,
        printed,
    }
}

/// The card's text with each of its `wordings` put in. One whose plain
/// phrase isn't there is said so in the text, which then matches nothing:
/// a card names no row it doesn't need.
#[must_use]
pub fn apply(wordings: &[u16], text: String) -> String {
    let mut text = text;
    for w in wordings {
        let row = &ROWS[usize::from(*w)];
        if text.contains(row.plain) {
            text = text.replace(row.plain, row.printed);
        } else {
            text.push_str("\n[unused wording: ");
            text.push_str(row.words);
            text.push(']');
        }
    }
    text
}

pub const ROWS: &[Row] = &[
    row(
        "that permanent's controller first",
        "That player or that permanent's controller creates",
        "That permanent's controller or that player creates",
    ),
    row("you gained", "If you've gained 7", "If you gained 7"),
    row(
        "to the battlefield instead",
        "instead return that card to the battlefield under its owner's control.",
        "return that card to the battlefield instead.",
    ),
    row(
        "amount of life they lost",
        "the life that player lost this turn",
        "the amount of life they lost this turn",
    ),
    row(
        "if you control that creature",
        "if it's a permanent you control. Otherwise, its controller loses",
        "if you control that creature. If you don't control it, its controller loses",
    ),
    row(
        "that ability's controller",
        "unless its controller pays",
        "unless that ability's controller pays",
    ),
    row(
        "that creature's controller pays",
        "unless its controller pays",
        "unless that creature's controller pays",
    ),
    row(
        "that player pays",
        "unless its controller pays",
        "unless that player pays",
    ),
    row(
        "that player's hand",
        "minus the number of cards in their hand",
        "minus the number of cards in that player's hand",
    ),
    row(
        "those opponents control",
        "the total number of creatures those players control",
        "the number of creatures those opponents control",
    ),
    row(
        "the creature's power",
        "half that creature's power",
        "half the creature's power",
    ),
    row(
        "another counter",
        "has \"At the beginning of your upkeep, you may put a +1/+1 counter",
        "has \"At the beginning of your upkeep, you may put another +1/+1 counter",
    ),
    row(
        "bottom of that player's library",
        "on the bottom of your library",
        "on the bottom of that player's library",
    ),
    row(
        "on the battlefield with shadow",
        "creatures with shadow on the battlefield",
        "creatures on the battlefield with shadow",
    ),
    row(
        "the token created this way",
        "That token gains haste",
        "The token created this way gains haste",
    ),
    row("non-Elf", "dies, Non-Elf", "dies, non-Elf"),
    row(
        "has trample",
        "and gains trample for as long as",
        "and has trample for as long as",
    ),
    row(
        "has vigilance",
        "and gains vigilance for as long as",
        "and has vigilance for as long as",
    ),
    row(
        "if damage would be dealt",
        "Prevent all damage that would be dealt to it this turn. For each 1 damage prevented this way, put a +1/+1 counter on that creature.",
        "If damage would be dealt to that creature this turn, prevent that damage and put that many +1/+1 counters on it.",
    ),
    row(
        "amount of life you gained",
        "the number of 1 life you gained",
        "the amount of life you gained",
    ),
    row(
        "would be dealt by it",
        "all combat damage this creature would deal this turn",
        "all combat damage that would be dealt by it this turn",
    ),
    row(
        "would be dealt by this creature",
        "all combat damage this creature would deal this turn",
        "all combat damage that would be dealt by this creature this turn",
    ),
    row(
        "if that player does",
        "If the player does,",
        "If that player does,",
    ),
    row(
        "whenever it deals",
        "enters and whenever Ivora deals",
        "enters and whenever it deals",
    ),
    row(
        "lose life for that permanent",
        "Put that card onto the battlefield under your control and the rest on the bottom of your library in a random order. You lose life equal to that card's mana value.",
        "You put that card onto the battlefield under your control and lose life equal to that permanent's mana value. That player puts the rest of the revealed cards on the bottom of their library in a random order.",
    ),
    row(
        "each of those creatures doesn't",
        "Those creatures don't untap during their controller's",
        "Each of those creatures doesn't untap during its controller's",
    ),
    row(
        "the first creature",
        "If you do, enchanted creature assigns no combat damage",
        "If you do, the first creature assigns no combat damage",
    ),
    row(
        "that player puts the rest",
        "Put the exiled cards not cast this way on the bottom of your library",
        "Then that player puts the rest on the bottom of their library",
    ),
    row(
        "small this creature",
        "graveyard: This creature gets",
        "graveyard: this creature gets",
    ),
    row(
        "each creature you control gains",
        "Creatures you control gain trample and get +X/+0",
        "Each creature you control gains trample and gets +X/+0",
    ),
    row(
        "amount of excess damage",
        "the excess damage dealt this way",
        "the amount of excess damage dealt this way",
    ),
    row(
        "their owners'",
        "to the battlefield under their owner's control",
        "to the battlefield under their owners' control",
    ),
    row(
        "the discarded card from your graveyard",
        "return that card to its owner's hand",
        "return the discarded card from your graveyard to your hand",
    ),
    row(
        "that player's turn",
        "if it's not their turn",
        "if it's not that player's turn",
    ),
    row(
        "isn't that player's turn",
        "if it's not their turn",
        "if it isn't that player's turn",
    ),
    row(
        "destroy that land",
        "turn, destroy it.",
        "turn, destroy that land.",
    ),
    row(
        "to any target first",
        "deals damage equal to the discarded card's mana value to any target",
        "deals damage to any target equal to the mana value of the discarded card",
    ),
    row(
        "four kinds of permanent",
        "a Swamp, Mountain, or black or red permanent",
        "a Swamp, Mountain, black permanent, or red permanent",
    ),
    row(
        "damage to that permanent's controller",
        "damage to its controller",
        "damage to that permanent's controller",
    ),
    row("sacrifices one", " of their choice.", "."),
    row(
        "sacrifice the creature",
        "Sacrifice that creature at",
        "Sacrifice the creature at",
    ),
    row(
        "those cards",
        "Return the exiled cards to the battlefield under their owners' control",
        "Return those cards to the battlefield under their owner's control",
    ),
    row(
        "Islands",
        "the number of Island lands that player controls",
        "the number of Islands that player controls",
    ),
    row(
        "that opponent",
        "damage to an opponent, that player",
        "damage to an opponent, that opponent",
    ),
    row(
        "on the factory",
        "counters on this artifact",
        "counters on Vulshok Factory",
    ),
    row(
        "total power of the creatures sacrificed",
        "where X is their total power",
        "where X is the total power of the creatures sacrificed this way",
    ),
    row(
        "would be dealt by this artifact",
        "would be dealt to a permanent or player this turn by this artifact",
        "would be dealt by this artifact this turn",
    ),
    row(
        "that hero",
        "on that creature. Put a +1/+1 counter on Captain America",
        "on that Hero and a +1/+1 counter on Captain America",
    ),
    row(
        "exile this card from your graveyard",
        "Exile this creature and target creature unless that creature's controller pays {2}.",
        "Exile this card and target creature unless that creature's controller pays {2}. Activate only if this card is in your graveyard.",
    ),
    row(
        "if it has power",
        "Then draw a card if its power is 10 or greater",
        "Then if it has power 10 or greater, draw a card",
    ),
    row(
        "if there are five",
        "As long as the number of soul counters on this enchantment is five or greater",
        "As long as there are five or more soul counters on this enchantment",
    ),
    row(
        "the exiled card's mana value",
        "If the exiled card was a permanent with mana value 4 or greater, put a +1/+1 counter on that token",
        "Put a +1/+1 counter on it if the exiled card's mana value is 4 or greater",
    ),
    row(
        "it phases out with",
        "it phases out. Up to one target creature you control phases out",
        "it and up to one target creature you control phase out",
    ),
    row(
        "other than the chosen creature",
        "Each creature you control becomes a copy of it",
        "Each creature you control other than the chosen creature becomes a copy of that creature",
    ),
    row(
        "equal or lesser toughness",
        "with toughness less than or equal to that creature's toughness",
        "with equal or lesser toughness",
    ),
    row(
        "it enters with",
        "this turn, that creature enters with an additional",
        "this turn, it enters with an additional",
    ),
    row(
        "it has the ability",
        "creature token with \"{B}: Regenerate this token.\"",
        "creature token. It has \"{B}: Regenerate this token.\"",
    ),
    row(
        "named Zeppelin",
        "Vehicle artifact token with flying",
        "Vehicle artifact token named Zeppelin with flying",
    ),
    row(
        "untap each other",
        "untap all other artifact creatures you control",
        "untap each other artifact creature you control",
    ),
    row(
        "returned under their owners'",
        "to the battlefield under its owner's control",
        "to the battlefield under their owners' control",
    ),
    row(
        "deals that damage to itself",
        "that damage is dealt to it instead",
        "that creature deals that damage to itself instead",
    ),
    row(
        "then shuffle that library",
        "You may have that player shuffle.",
        "You may then have that player shuffle that library.",
    ),
    row(
        "put on it instead",
        "counters are put on that permanent instead",
        "counters are put on it instead",
    ),
    row(
        "if its mana value is",
        "a spell with mana value equal to 1 plus the number of soul counters on this enchantment, if that spell is a permanent with mana value equal to 1 plus",
        "a spell, if its mana value is equal to 1 plus",
    ),
    row(
        "X life for that spell",
        "you may pay life equal to that spell's mana value. If you do, create a 1/1 colorless Hero creature token. Put X +1/+1 counters on it, where X is that spell's mana value.",
        "you may pay X life, where X is that spell's mana value. If you do, create a 1/1 colorless Hero creature token and put X +1/+1 counters on it.",
    ),
    row(
        "the first card",
        "if there is a creature on the battlefield, return that card",
        "if another creature is on the battlefield, return the first card",
    ),
    row(
        "the copy of a permanent spell",
        "The copy gains haste and \"At the beginning of the end step, sacrifice this creature.\". You may choose new targets for the copy.",
        "You may choose new targets for the copy. If it's a permanent spell, the copy gains haste and \"At the beginning of the end step, sacrifice this permanent.\"",
    ),
    row(
        "the number of counters on that creature",
        "mana value X or less, where X is the number of counters on it from",
        "mana value less than or equal to the number of counters on that creature from",
    ),
    row(
        "tapped for the first time",
        "becomes tapped during your turn, if it's the first time that creature has become tapped this turn,",
        "becomes tapped for the first time during each of your turns,",
    ),
    row(
        "mana value of life lost",
        "with mana value X or less from your graveyard to the battlefield, where X is the life you've lost this turn",
        "with mana value less than or equal to the amount of life you lost this turn from your graveyard to the battlefield",
    ),
    row(
        "you draw and you lose",
        "You draw a card and lose 1 life",
        "You draw a card and you lose 1 life",
    ),
    row(
        "lost less than that",
        "Whenever a creature you control deals combat damage to an opponent, if the life that player lost this turn is less than eight, that player loses life equal to the difference",
        "Whenever an opponent is dealt combat damage by one or more creatures you control, if that player lost less than 8 life this turn, they lose life equal to the difference",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn card_lines(dir: &std::path::Path, out: &mut HashSet<String>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                card_lines(&p, out);
            } else if let Ok(t) = std::fs::read_to_string(&p) {
                out.extend(
                    t.lines()
                        .filter_map(|l| l.trim().strip_prefix("wording "))
                        .map(String::from),
                );
            }
        }
    }

    #[test]
    fn rows_are_distinct_and_used() {
        let mut used = HashSet::new();
        let cards = concat!(env!("CARGO_MANIFEST_DIR"), "/../../cards");
        card_lines(std::path::Path::new(cards), &mut used);
        let mut seen = HashSet::new();
        for r in ROWS {
            assert!(seen.insert(r.words), "two rows named {}", r.words);
            assert_ne!(r.plain, r.printed, "{}", r.words);
            assert!(used.contains(r.words), "no card uses {}", r.words);
        }
    }

    #[test]
    fn an_unused_wording_shows() {
        let text = apply(&[0], "Flying".to_string());
        assert!(text.contains("unused wording"), "{text}");
    }
}
