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
| Dividing combat damage | Every division | A limited set of divisions, above `MAX_DIVISION_OPTIONS` |
| Paying mana | The engine picks a plan | |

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
- While such a question is open, the state shown is the one from before the action. Cards the player has just looked at are marked as seen.

## Hidden information

`GameState::observe` returns a `GameView`: what one player may know. `visible_to` decides it for one object, and `GameObject::revealed` remembers which players have seen a hidden card. The code is in [`view.rs`](../../crates/antikythera-core/src/view.rs).

`Engine::determinize` replaces what a player can't know with a random guess, for search. It redraws the opponent's hand from their hand and library, shuffles the libraries, and reseeds the generator. Cards the player has seen stay where they are. Don't call it while a mid-action question is open (`Engine::mid_decision`).

## Game records

A game follows entirely from its decks, seed and choices, so a `GameRecord` ([`record.rs`](../../crates/antikythera-core/src/record.rs)) stores only those, plus the result, labels, and any notes from a model. `replay` plays it again.

A record is only good for the engine that made it. If a rules fix changes which options are listed, the same indices mean different choices. The record keeps the engine version.
