# Card language and coverage

Why cards are written the way they are. How it works now is in [The card compiler](../architecture/card-compiler.md). Decided October and November 2026.

## A language of our own

Writing tens of thousands of cards in Rust isn't practical, and no one could review them. Cards are data in a small language that models can write and people can check.

The language borrows two ideas from Forge: one file for each card, and a fixed set of effects. It borrows no syntax, names or scripts, because Forge is GPL-3.0. These were considered and rejected:

| Alternative | Why not |
|---|---|
| Use Forge's format | Its licence |
| Release this project under the GPL to allow that | It would also cover the Python bindings and anything linked to them |
| Forge's vocabulary with different syntax | Possibly allowed, but it blurs the line with every card translated |

The cost is working out again how to express cards that Forge already has.

## Restricted English, one statement a line

The alternatives were `Field: Value` lines, as in Forge, and free English. The first is harder to review. The second can't be limited to what the engine can do. Statements also keep the sentence structure of the card, so the exact Oracle text can be printed.

The parser is written by hand. The grammar is small enough that a parsing library would only have added dependencies.

## The printed card is the test

A card's text is generated from its file and compared with the real text. The idea comes from Argentum Engine's work. On its first run over 131 cards written by hand, it found four that did something other than what they said.

- A difference has to be fixed in the language, not excused. `oracle_mismatch` exists for text that can't be reproduced.
- It proves what the file says, not what the engine does. Scenarios cover that.

## No downloads to build or play

Card files hold everything the engine needs, and are built into the program. Scryfall data is used only to write and check cards. It isn't in the repository, but `data/sources.lock` names the exact version. This keeps the repository small, follows Scryfall's terms, and means a card can't change under a game.

MTGJSON's lists are in the repository, because old versions can't be downloaded again.

## Which cards first

Pauper, since it has many cards and few complex ones, then Standard, then Modern. Features are chosen by how many cards they allow across all three.
