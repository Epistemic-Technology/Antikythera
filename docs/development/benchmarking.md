# Benchmarking

How to tell whether a change made the engine faster or slower. This is about speed; [BENCHMARK.md](../../BENCHMARK.md) is about rating language models.

## Compare two binaries

Always measure the old and new versions together, not against figures from another day.

```
git switch main
cargo build --release -p antikythera-cli && cp target/release/aky /tmp/aky-before
git switch my-branch
cargo build --release -p antikythera-cli
scripts/bench-suite.sh /tmp/aky-before target/release/aky
```

[`bench-suite.sh`](../../scripts/bench-suite.sh) takes turns running each binary on one thread and one core, and keeps the best of three runs. Set `CORE` or `ROUNDS` to change that. Both binaries must use the same build profile.

The last column compares each binary with the first: above 1.00 is faster. A `*` means that the games themselves changed, so the binaries didn't do the same work and the figure means little.

## Workloads

They are defined in [`suite.rs`](../../crates/antikythera-cli/src/suite.rs).

| Workload | Stresses |
|---|---|
| `load` | Reading and compiling every card, which every program does when it starts |
| `mono-red` | Basic play, with no unusual cards |
| `layers`, `triggers`, `replacement`, `copy` | One system each |
| `standard-*` | Real Standard decks |
| `random-*` | Decks of random cards, saved in `bench/decks` |
| `mcts` | Search: copying the game and playing it out |
| `wide-board` | One effect making thousands of tokens |

Don't change a workload; its results could no longer be compared. Add a new one instead.

For one pair of decks, use [`bench.sh`](../../scripts/bench.sh), which keeps the best of five runs of 2,000 games:

```
scripts/bench.sh mono-red mono-red /tmp/aky-before target/release/aky
```

`aky bench` measures copying the game state.

## What the suite doesn't show

The [`perf_probe`](../../crates/antikythera-cli/examples/perf_probe.rs) example counts what explains a figure. Run it on one pinned core, like the suite:

```
cargo build --release -p antikythera-cli --example perf_probe
taskset -c 14 target/release/examples/perf_probe snapshots replacement replacement 40
```

| Mode | Reports |
|---|---|
| `snapshots <deck> <deck> [games]` | State copies taken before an action, how many were needed, and allocations for each decision |
| `clone <deck> <deck>` | The cost of one state copy during a game, and its largest parts |
| `mcts` | Time and allocations for each simulation of a search, and the cost of the copy and the resampling that start one |
| `tokens` | Time to make N tokens beside B other creatures, for several N and B |

It counts every allocation, which slows it a little: compare its times only with its own.

## Noise

- Two copies of one binary came out within 1% of each other in the [baseline run](../history/benchmarks/2026-12-23-baseline.md).
- Moving code around can shift a build by about 3% either way ([performance log](../history/performance-log.md)). Don't draw conclusions from less.
- Time means little on a busy machine. Count instructions instead, as described under "Performance checks" in [`process-notes.md`](../../scripts/coverage/process-notes.md).

## Recording a baseline

Baselines are in [`docs/history/benchmarks`](../history/benchmarks/2026-12-23-baseline.md), named by date. Record one after work that changes performance noticeably, as [the snapshot, token and search work of 2026-12-24](../history/benchmarks/2026-12-24-snapshots-tokens-mcts.md) did:

| Record | What it measures |
|---|---|
| [2026-12-23 baseline](../history/benchmarks/2026-12-23-baseline.md) | The suite when it was added |
| [2026-12-24 layer invalidation](../history/benchmarks/2026-12-24-layer-invalidation.md) | Before and after keeping the characteristics cache through events off the board |


1. Build with `--release` and run `scripts/bench-suite.sh target/release/aky`.
2. Save the output with the command, the profile and the commit, including the line naming the processor.
3. Say what stands out.

The [priority enumeration profile](../history/benchmarks/2026-12-24-priority-enumeration.md) of 2026-12-24 shows how to profile one area: call graphs from a frame-pointer build, instruction counts per commit, and a ranked list of what is left.

For 1.0 the engine must play at least 3,500 games a second on one core in the mono-red mirror ([requirements](../v1-requirements.md)).

## Common causes of a slowdown

- **Work on a path every object or decision takes.** Check a flag or a count first.
- **A bigger `GameObject`.** Growing it from 120 to 128 bytes cost 4 to 5%.
- **More snapshots.** Each action that `may_need_mid_decision` flags copies the state. One card can cause this for every action. `perf_probe snapshots` counts the copies and how many were needed.
- **Work for each object on the battlefield for each event.** Making N tokens beside B creatures then takes N × B steps. `perf_probe tokens` shows the growth.
