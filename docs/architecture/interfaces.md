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

An action is an index into the current options, with a mask for the unused ones. Each option also comes with features (its kind, cards, targets and cost), so a policy can judge it by content instead of position. The encoding is in [`encode.rs`](../../crates/antikythera-py/src/encode.rs). `simulate_batch` plays whole games in parallel without holding the GIL.

## MCP server

The caller starts a game with `new_game`, then uses `act` with an option's number. A built-in agent plays the other seat unless the caller asks for both. The server keeps several games, each with a `game_id`. The logs and state it returns contain only what that seat may know.

It serves stdio, or HTTP with `--http`. `--record-dir` saves each finished game.

## Review

The store is a directory of record files with an SQLite index beside it. The server replays a record to get every step, so nothing else is saved. A reviewer sees both hands. The page is a single static file in [`static/`](../../crates/antikythera-review/static/index.html), with no build step.
