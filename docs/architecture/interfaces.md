# Interfaces

The crates that use the engine. All of them go through the [decision interface](decisions.md).

| Crate | What it is | More |
|---|---|---|
| [`antikythera-cli`](../../crates/antikythera-cli/src/main.rs) | `aky`: simulate, play, replay, run scenarios, check decks, benchmark | `aky --help` |
| [`antikythera-py`](../../crates/antikythera-py/src/lib.rs) | Python bindings and a PettingZoo environment | [README](../../crates/antikythera-py/README.md) |
| [`antikythera-mcp`](../../crates/antikythera-mcp/src/lib.rs) | `aky-mcp`: games for language models | [README.md](../../README.md) |
| [`antikythera-review`](../../crates/antikythera-review/src/lib.rs) | `aky-review`: list and play back recorded games | [README.md](../../README.md) |
| [`antikythera-bench`](../../crates/antikythera-bench/src/main.rs) | `aky-bench`: rate language models | [BENCHMARK.md](../../BENCHMARK.md) |
| [`antikythera-agents`](../../crates/antikythera-agents/src/lib.rs) | Random, greedy and IS-MCTS players | |
| [`antikythera-sim`](../../crates/antikythera-sim/src/lib.rs) | Many games in parallel | |

## Python

`Engine` wraps the step function. `MtgEnv` in [`env.py`](../../crates/antikythera-py/python/antikythera/env.py) is a PettingZoo AEC environment: players act in turn, never at once.

An action is an index into the current options, with a mask for the unused ones. Each option also comes with features (its kind, cards, targets and cost), so a policy can judge it by content instead of position. The encoding is in [`encode.rs`](../../crates/antikythera-py/src/encode.rs). `simulate_batch` plays whole games in parallel without holding the GIL. `Engine(..., pay_by_hand=True)`, or `set_pay_by_hand(player)` before the first step, has the player choose how costs are paid.

## MCP server

The caller starts a game with `new_game`, then uses `act` with an option's number. A built-in agent plays the other seat unless the caller asks for both. The server keeps several games, each with a `game_id`. With `pay_by_hand` the caller chooses which lands to tap and what mana to spend. The logs and state it returns contain only what that seat may know.

It serves stdio, or HTTP with `--http`. `--record-dir` saves each finished game.

## Records and replay

`aky sim --record-dir DIR`, `aky-mcp --record-dir DIR` and the benchmark write each game as a JSON [record](decisions.md#game-records) with a format version, the engine version, a fingerprint of its cards and a trace of every decision.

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

The numbers in brackets are hashes of the options' text. The record keeps those and not the text, so only the current side lists its options. A record from before versioning loads and is reported as unversioned; only its result and turn can be checked.

## Review

The store is a directory of record files with an SQLite index beside it. The server replays a record to get every step, so nothing else is saved. A reviewer sees both hands. The page is a single static file in [`static/`](../../crates/antikythera-review/static/index.html), with no build step.
