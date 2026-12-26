# The interface to players

Why agents and models see the game the way they do. How it works now is in [Decisions](../architecture/decisions.md) and [Interfaces](../architecture/interfaces.md). Decided October to December 2026.

## List every legal option

A decision lists all legal choices and nothing else. Learning agents can mask exactly, and language models can't make up a play.

## Cast first, choose later

"Cast this spell" is one choice, and its mode, targets, X and costs follow as separate decisions. Listing every combination at once would be far too many options. This is also how the rules describe casting.

## The engine pays

The engine picks which lands to tap. Offering each tap as a choice would add many decisions that rarely matter. The cost is that a player sometimes can't choose which land to leave untapped. Where it matters more, such as Phyrexian mana, the engine asks.

A player who wants to choose can: payment by hand asks about each cost, step by step ([payment by hand](payment-by-hand.md)). It is off unless asked for.

## Attack and block in one choice

Each option is a whole set of attackers or blockers, which suits masking. The number of sets doubles with each creature, so large boards choose one creature at a time.

## Actions are positions, not a fixed table

In Python an action is a position in the current list, with features that describe it. A fixed table of actions, as other Magic environments have used, only works for the decks it was made for.

## Players act in turn

The Python environment uses PettingZoo's AEC interface, not its parallel one. PettingZoo's documentation warns that treating turn-based games as simultaneous causes bugs.

## Each MCP call names its game

The MCP version used has no sessions, so the server gives each game an id and every call includes it.

## Records store choices, not states

A game can be replayed from its seed and choices. Records stay small and the review tool can work out any step. The cost is that a record depends on the engine version that made it.

## Reviewers see everything

The review tool once could hide one player's cards. The option list still gave the other player's choices away, and a reviewer has no need for it, so it was removed.

The page is one file of plain JavaScript. SolidJS was the original plan, but the page didn't need it, and this way there is nothing to build.
