# Interfaces

The crates that use the engine. All of them go through the [decision interface](decisions.md).

| Crate | What it is | More |
|---|---|---|
| [`antikythera-cli`](../../crates/antikythera-cli/src/main.rs) | `aky`: simulate, play, replay, run scenarios, check decks, benchmark | `aky --help` |
| [`antikythera-py`](../../crates/antikythera-py/src/lib.rs) | Python bindings and a PettingZoo environment | [README](../../crates/antikythera-py/README.md) |
| [`antikythera-mcp`](../../crates/antikythera-mcp/src/lib.rs) | `aky-mcp`: games for language models | [README.md](../../README.md) |
| [`antikythera-review`](../../crates/antikythera-review/src/lib.rs) | `aky-review`: list and play back recorded games and matches | [README.md](../../README.md) |
| [`antikythera-bench`](../../crates/antikythera-bench/src/main.rs) | `aky-bench`: rate language models | [BENCHMARK.md](../../BENCHMARK.md) |
| [`antikythera-agents`](../../crates/antikythera-agents/src/lib.rs) | Random, greedy and IS-MCTS players. Greedy looks one action ahead and judges cards by their effects (`worth.rs`): who gains, and whether an ability gains more than it costs. IS-MCTS plays out its games with greedy | |
| [`antikythera-match`](../../crates/antikythera-match/src/lib.rs) | Matches: games, sideboarding, the score | [Matches](#matches) |
| [`antikythera-sim`](../../crates/antikythera-sim/src/lib.rs) | Many games in parallel | |

## Python

`Engine` wraps the step function. `MtgEnv` in [`env.py`](../../crates/antikythera-py/python/antikythera/env.py) is a PettingZoo AEC environment: players act in turn, never at once.

An action is an index into the current options, with a mask for the unused ones. Each option also comes with features (its kind, cards, targets and cost), so a policy can judge it by content instead of position. The encoding is in [`encode.rs`](../../crates/antikythera-py/src/encode.rs). `simulate_batch` plays whole games in parallel without holding the GIL. `Engine(..., pay_by_hand=True)`, or `set_pay_by_hand(player)` before the first step, has the player choose how costs are paid.

## MCP server

The caller starts a game with `new_game`, then uses `act` with an option's number. A built-in agent plays the other seat unless the caller asks for both. The server keeps several games, each with a `game_id`. With `pay_by_hand` the caller chooses which lands to tap and what mana to spend. The logs and state it returns contain only what that seat may know.

With `best_of`, `new_game` starts a [match](#matches) instead. The same `game_id` then covers every game of it, and `act` goes on from one to the next:

| Question or result | How it appears |
|---|---|
| Sideboarding | A decision of kind `Sideboard`. `act` moves one card at a time, ending with "done sideboarding". The `sideboard` tool takes the whole change (`take_out`, `bring_in`) and finishes |
| Play or draw | A decision of kind `PlayOrDraw`, for the player who chooses |
| Score | `match` in every decision: `best_of`, `wins_needed`, `game`, `wins` by seat. `over` is true only when the match is |
| Games so far, own deck and sideboard now and as registered | `match` in `get_state` (a `MatchView`). `board_game` says which game the board shown belongs to: the last one, between games |
| Events | `get_log` has one log and one cursor for all the games |

`new_game`, `act` and `sideboard` give what happened since the last answer both in the text and as `events`, because Claude Code shows a model only the structured content.

The built-in opponent answers its own questions. What it did to its deck isn't told, and `get_record` refuses a match against it that isn't over. Decks are checked as constructed decks: at least 60 cards, and at most 15 in the sideboard.

It serves stdio, or HTTP with `--http`. `--record-dir` saves each finished game, and each finished match as one match record.

## Matches

`Match` ([`antikythera-match`](../../crates/antikythera-match/src/lib.rs)) plays the best of any odd number of games. The rules it follows and the choices made are in [its decision record](../decisions/matches.md).

```
aky sim --best-of 3 --games 100 --deck1 file:a.txt --deck2 file:b.txt   # 100 matches
aky play --best-of 3 --deck file:mine.txt --record match.json
aky replay match.json
```

A deck list file's `Sideboard` section is the sideboard. `--max-games`, `--max-turns`, `--sideboard-from` and `--limited` change the settings.

| Call | Does |
|---|---|
| `Match::new(pool, MatchConfig)` | Checks the settings and deck sizes, and runs to the first question |
| `current()` | `Between(&MatchDecision)`, `Game(&Engine)` or `Over(result)` |
| `step(option)` | Answers whichever question is open, between games or in one |
| `sideboard(out, bring_in)` | Answers a whole sideboarding question at once, or changes nothing |
| `with_game(f)` | Lends the game under way to a driver, then counts it if it ended |
| `view(player)` | The score and that player's own deck, serializable. Nothing about the opponent's sideboarding |
| `games()` | The finished games, each with its engine, so its final state and log can still be read |
| `record()` | A `MatchRecord` of the match so far |

`MatchDecision` has the player, the game it is about, `question()` and `describe_options()`. `seat::play_match` runs a match between two `Controller`s. A seat answers through `decide_between`, which keeps the deck and plays first unless overridden. If a seat fails, call `play_match` again to carry on. `antikythera_sim::matches::match_batch` runs many.

## Records and replay

Every program that plays games can write each as a JSON [record](decisions.md#game-records) with a format version, the engine version, a fingerprint of its cards and a trace of every decision:

| Program | Option | Writes |
|---|---|---|
| `aky sim` | `--record-dir DIR` | Each game, or each match with `--best-of` |
| `aky play` | `--record FILE` | The game or match, also when you quit |
| `aky-mcp` | `--record-dir DIR` | Each finished game |
| `aky-bench ladder`, `rated`, `puzzles`, `duel` | `--records DIR` | Each game, with a model's notes. `duel` writes to `data/games` by default. A puzzle's record has its starting position as the label `position`; `aky-review` plays it back and `aky replay` can't |
| Python | `Engine.record_json()`, `simulate_batch(..., record_dir=DIR)` | The game so far; each game |

`aky replay RECORD` plays a record again, prints the event log and the result, and says whether the replay is the recorded game. It exits with an error if not.

| Flag | Effect |
|---|---|
| `--check` | Print the result and the check without the event log |
| `--best-effort` | Replay a record another build made. Without it, a different format, engine version or card fingerprint is an error that names the field and both values |

A replay that differs is reported at the first decision that does:

```
diverges at decision 100 (turn 6, PostcombatMain): the chosen option differs
  recorded: P1, PriorityAction, 3 options [bf28d3c4], chose option 0 [b62aee42]
  current:  P1, PriorityAction, 3 options [bf28d3c4], option 0 is "cast Raging Goblin" [16dd95ce]
  current decision: PriorityAction
      0 cast Raging Goblin
      1 cast Boggart Brute
      2 pass
  last events:
      226 Pass { player: PlayerId(0) }
      227 Pass { player: PlayerId(1) }
      228 StepBegin { step: PostcombatMain }
the replay ends differently:
  result: recorded Some(Win { winner: PlayerId(1) }), current None
  turns: recorded 21, current 7
```

A match record (it has a `match_format`) goes through the same command. Every answer between games, every game and the results are checked. `MatchRecord::replay_verified` returns the replayed `Match`, which can be played on if it wasn't over. Each entry of the record's `games` holds a complete game record.

The numbers in brackets are hashes of the options' text. The record keeps those and not the text, so only the current side lists its options. A record from before versioning loads and is reported as unversioned; only its result and turn can be checked.

## Review

The store is a directory of record files with an SQLite index beside it. The server replays a record to get every step, so nothing else is saved. A reviewer sees both hands. The page is a single static file in [`static/`](../../crates/antikythera-review/static/index.html), with no build step.

A match is one item in the list. Its page has the score, how each game ended, who chose to play or draw, each player's sideboarding before each game and the deck it was played with. The sideboarding is worked out from those decks. Each game opens in the same view as a single game.

The server checks a replay as `aky replay` does. A record another version made is shown, with a note, if its trace agrees at every decision. Otherwise the page gives the reason and offers the steps before the first difference, or the whole replay if the record has no trace to compare with.

| Request | Answer |
|---|---|
| `/api/games?q=TEXT&kind=game\|match&limit=N` | The list, newest first, and the files that could not be read as records |
| `/api/games/ID` | The index's row and the record |
| `/api/games/ID/replay` | A game's steps; for a match, its summary |
| `/api/games/ID/replay?game=N` | The steps of a match's game `N`, from 1, and the match's summary |

A replay that isn't the recorded game is an error, 409 if another build made the record and 500 if not, with the reason as JSON. `best_effort=1` returns the steps anyway.
