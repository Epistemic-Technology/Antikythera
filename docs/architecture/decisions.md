# Decisions, hidden information and records

The interface between the engine and whoever is playing. Agents, the Python bindings and the MCP server all use only this. The types are in [`decision.rs`](../../crates/antikythera-core/src/decision.rs).

## The step function

`Engine::new` runs to the first decision, and `Engine::step` applies the chosen option and runs to the next. Where the game stands is a `StepResult`: a `Decision`, or `Over`. The engine never calls the player's code.

A `Decision` has a player, a `DecisionKind`, and a list of `Choice` options. The choice is an index into that list (`ChoiceId`).

- **The list is complete and legal.** Agents don't need to know the rules, and choosing any option at random is safe.
- **It is never empty.**
- **`describe_option`** gives an option in words.

Some lists would be too long, so the engine changes the question:

| Decision | Normally | On a large board |
|---|---|---|
| Attackers, blockers | One option for each legal declaration | One creature at a time, above `MAX_SET_OPTIONS` declarations |
| Dividing combat damage | Every division | The amount for one creature or player at a time, at `MAX_DIVISION_OPTIONS` divisions or more |
| Paying mana | The engine picks a plan; a player who [pays by hand](../decisions/payment-by-hand.md) is asked for each step (`PayMana`) | |

Casting is several decisions in a row; see [Casting and resolution](casting-and-resolution.md).

## Questions in the middle of an action

Between actions, `Flow` records what the engine is waiting for, so it can stop and be cloned. In the middle of resolving an effect it can't stop. `choose_mid` handles a question there, and `MidDecision` records it. Both types are in [`state/pending.rs`](../../crates/antikythera-core/src/state/pending.rs):

1. Before an action that might ask, the engine copies the state. `may_need_mid_decision` says which might.
2. When the question comes up, `choose_mid` records it and the action runs on with the first option. The result is thrown away.
3. The engine restores the copy and returns the question.
4. `step` repeats the action with the answer. If another question comes up, the same happens with both answers.

Repeating is safe because the random generator is part of the state.

- Effects can run several times, so they must depend only on the state and the answers.
- An effect that can ask must be listed in `Effect::asks`. If the engine had made no copy, a debug build fails with "mid-event decision without a snapshot"; a release build takes the first option.
- An effect that puts onto the battlefield a card it doesn't name needs `ENTERS_UNKNOWN`: the card may choose as it enters or meet the legend rule. A permanent that turns into a legend where it is (transforms, flips, is turned face up, phases in, stops being a copy) needs no fact: `legends_may_meet` compares every name each permanent could come to have.
- While such a question is open, the state shown is the one from before the action. Cards the player has just looked at are marked as seen.

## Loops

When a player has made the same choices twice in a row and used nothing up, `step` puts a question of its own in front of the game's next decision: how many more times to repeat them (`LoopCount`), and then whether the opponent accepts (`LoopResponse`, `LoopPlace`). `Engine::loop_question` tells such a question from the game's. Option `n` of `LoopCount` is `n` times. The lists are long, so `Decision::listed` cuts them short. A position that keeps coming back with nothing chosen is a draw. The code is in [`engine/loops.rs`](../../crates/antikythera-core/src/engine/loops.rs), the reasoning in [Loops](../decisions/loops.md).

## Hidden information

`GameState::observe` returns a `GameView`: what one player may know. `visible_to` decides it for one object, and `GameObject::revealed` remembers which players have seen a hidden card. The code is in [`view.rs`](../../crates/antikythera-core/src/view.rs).

`Engine::determinize` replaces what a player can't know with a random guess, for search. It redraws the opponent's hand from their hand and library, shuffles the libraries, and reseeds the generator. Cards the player has seen stay where they are. Don't call it while a mid-action question is open (`Engine::mid_decision`).

## Game records

A game follows entirely from its decks, seed and choices, so a `GameRecord` ([`record.rs`](../../crates/antikythera-core/src/record.rs)) stores only those, plus the result, the turn it ended on, labels, and any notes from a model.

The choices are option numbers. They mean the same game only to a build that lists the same options in the same order: after a rules fix or a card change, option 3 may be a different action and still be in range. So a record also says what made it, and what it saw.

| Field | Holds | Checked on replay |
|---|---|---|
| `format` | `RECORD_FORMAT` (now 2). Absent in records from before the field: those are "unversioned" | A newer format than this build's is a mismatch |
| `engine_version` | `ENGINE_VERSION`, the workspace's Cargo version | Must be equal |
| `cards` | `card_fingerprint` of the decks and sideboards: a hash of each distinct card's name, cost, types, power and toughness and rules text, every face | Must be equal, if the record has it |
| `trace` | Optional. For each decision: the player, the kind, the number of options, a hash of the options' text and a hash of the chosen option's text. A hash of the state every 50 decisions (`STATE_HASH_EVERY`) and at the end | Each decision and state hash is compared |

The card fingerprint covers only the cards the game was played with, so adding or changing other cards doesn't invalidate a record. It is made from the text a card renders to. A change to how the engine carries out the same text doesn't show in it, and the engine version changes only when someone bumps it. The trace is what catches those.

`from_engine` fills in everything but the trace. `add_trace` makes the trace by playing the record a second time, so nothing is hashed while a game is played, and a game played without keeping its record costs nothing more. `aky sim --record-dir`, the MCP server and the benchmark add it to the records they write. `state_hash` hashes what both players see, by card name and not by object id. It leaves out the order of the libraries.

There are two ways to replay:

- **`replay`** applies the recorded numbers to whatever this build offers and checks nothing. The review server and the Python bindings use it.
- **`replay_verified`** first compares the version fields (`compatibility`). A mismatch is an error naming the field with the recorded and the current value, unless the caller asks for a best-effort replay. Then it compares each decision with the trace before answering it. The first difference is a `Divergence`: the decision's index, what differs (player, kind, options, chosen option, state hash, or the game being over), the turn and step, both sides, and the last events. It goes on applying choices while it can, and at the end compares the result, the turn and the final state hash. `Verified::report` is the text `aky replay` prints.

An unversioned record still loads. Its engine version is compared, its cards can't be, and without a trace only a choice out of range, the result and the turn can show that the replay went wrong.
