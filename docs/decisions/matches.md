# Matches

How best-of-N play is built, and why. The code is [`crates/antikythera-match`](../../crates/antikythera-match/src/lib.rs); how to use it is in [Interfaces](../architecture/interfaces.md#matches). Decided 2026-12-26.

## What the rules say

| Rule | Says |
|---|---|
| CR 100.6a, MTR 2.1 | A match is played until one player has won a set number of games. Drawn games don't count towards it. If time runs out, whoever has won more games wins; if equal, the match is a draw |
| CR 103.1, MTR 2.2 | A random method decides who chooses to play or draw in game one. After that the loser of the previous game chooses. After a drawn game, whoever chose for that game chooses again. The choice may wait until after sideboarding |
| CR 100.4, MTR 3.16 | Between games a player may exchange any number of cards with the sideboard, not necessarily one for one, and doesn't say how many. Game one, and the first game of the next match, use the registered deck |
| CR 100.2a, 100.4a | Constructed: at least 60 cards in the main deck, at most 15 in the sideboard |
| CR 100.2b, 100.4b | Limited: at least 40 cards; the rest of the card pool is the sideboard |

CR numbers are from the text of 2026-09-25 in `data/cr`; MTR section numbers were read on 2026-12-26.

## A layer above the engine

`Match` holds an `Engine` for the game under way and asks its own questions between games. The engine doesn't know about matches. The only thing it gained is `GameConfig::starting_player`. The seed's coin is still flipped when that is set, so a seed shuffles the same way with or without it, and single games are unchanged.

It is its own crate, below the agents, so that anything with a pool can run a match: the simulator, the MCP server, the review tool.

## Sideboarding one card at a time

A sideboarding question lists every single move, plus "done" when the deck is legal. That keeps the promise that every option is legal and nothing else is, without listing every possible deck. A player may pass through an illegal deck size on the way.

`Match::sideboard` takes a whole plan at once, for a model or a person who knows what they want. It is recorded as the same single moves.

Player 1 is asked first. Player 2's view of the match says nothing about what player 1 did. A player whose deck can't change (no sideboard, and a main deck at the minimum) isn't asked.

## Option 0 is the default

"Done" and "play first" come first in their lists. An agent that knows nothing about matches answers 0 and keeps its deck. Greedy and IS-MCTS do that. The random agent swaps a few cards and chooses play or draw at random, so fuzzed matches use sideboards.

## Limits in place of a clock

There is no round clock. Two limits stand in for it, and both are settings of the match kept in its record:

- **A game** is a draw once 200 turns are over or 50,000 decisions are taken. Two 60-card decks run out by turn 108, so a normal game never gets there. This is separate from the engine's rules for loops, which act within a turn.
- **A match** ends after two games more than its length (five for a best of three). Whoever is ahead wins, and otherwise it is a draw.

A game ended by a limit is a draw to the match and "not over" to the engine, so its `GameRecord` has no result and the match record says how it ended.

## Records

A `MatchRecord` has a format version of its own, the registered decks, the settings, the answers between games in words, and a full `GameRecord` for each game. The decks of games two and later could be worked out from the answers. They are stored anyway, so that each game can be replayed or reviewed alone, and replaying the match checks that they agree. Answers are in words and not option numbers because there are few of them, and words survive a change in the order of options.

Replaying an unfinished record gives back a match that can be played on.

The game record's format went from 1 to 2 for the starting player. Records of format 1 still replay. An older build refuses format 2 instead of replaying a different game.

## Over MCP

Decided 2027-01-01. A match is `new_game` with a `best_of` argument, not a `new_match` tool: the two would share every other argument, and a client that can play a game can play a match without learning anything but the two new kinds of decision. Every tool takes the match's id as it would a game's.

`sideboard` is the one new tool. Moving a card at a time works through `act`, but a swap of four cards would be nine calls.

`get_record` refuses an unfinished match against a built-in opponent, because the record holds both players' answers between games.

## Left out

- **Companions** (CR 702.139). Revealing one needs a check of each companion's deck condition before the game, and an action during it (pay {3}, put it into your hand) that the engine doesn't have. Companions are still ordinary cards. The place to declare one is after sideboarding, before the play/draw choice.
- **Conceding and agreed draws.** A record has no way to say a game ended by either.
- **Adding basic lands between games of a limited match.** Put them in the sideboard for now.
- **A winner for a drawn elimination match.** An event that needs one has to decide it.
