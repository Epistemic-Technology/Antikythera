# Testing

What tests there are, how to run them, and what to do when one fails. Which check shows what is in the [overview](../architecture/overview.md#what-checks-what).

## On a shared machine

Run one cargo command at a time, counting every checkout, worktree and agent, and don't run all scenarios during a build. Either can use up the machine's memory or all its cores. [`CLAUDE.md`](../../CLAUDE.md) has the rules, and [`.cargo/config.toml`](../../.cargo/config.toml) the limits on jobs and test threads.

While working, test only the crates you changed (`-p`). `cargo test --workspace` is for CI and for a last check. `cargo test --profile iter -p <crate>` reuses the `iter` build, but leaves out debug assertions.

## Which to run

| You changed | Run |
|---|---|
| A card | `aky-cards gate "Name"` and its scenarios ([Adding a card](adding-a-card.md)) |
| The card language | `cargo test -p antikythera-dsl -p antikythera-cards` |
| The rules engine | `aky scenario`, `cargo test -p antikythera-core`, [fuzzing](#fuzzing). For the handler of an effect, [these commands](adding-a-mechanic.md#checking-it) |
| How decisions are listed or described | Also `cargo test -p antikythera-mcp -p antikythera-review -p antikythera-sim` |
| Game records or replay | `cargo test -p antikythera-core record` ([Replaying records](#replaying-records)) |
| Anything, before it lands | What CI runs, below |

While working, use binaries from `cargo build --profile iter -p antikythera-cli -p antikythera-cards`, in `target/iter/`. They run about as fast as a release build and rebuild much sooner.

## Scenarios

A scenario sets up a board, plays some actions, and checks the result:

```
scenario "deathtouch kills regardless of toughness" {
  battlefield A: "Serra Angel"
  battlefield B: "Typhoid Rats"
  start turn 2 B
  turn 2 B: attack "Typhoid Rats"
  turn 2 A: block "Typhoid Rats" with "Serra Angel"
  run_to turn 2 postcombat_main
  assert graveyard A contains "Serra Angel"
}
```

```
target/iter/aky scenario                      # all of them
target/iter/aky scenario -v scenarios/m1      # some, with events when one fails
target/iter/aky scenario --jobs 2             # two files at a time
cargo test -p antikythera-scenario            # all, plus the checks on skips
```

Files run 8 at a time, or as many as `--jobs N` or `AKY_JOBS=N` says. The output is in the same order whatever the number. `AKY_JOBS` also bounds the corpus test, `aky-cards convert-xmage` and `aky-cards report`.

To run only the scenarios that name cards using one mechanic:

```
target/iter/aky scenario $(target/iter/aky-cards mechanics CounterEffect::RemoveCounters --files --scenarios scenarios)
```

`aky-cards mechanics` takes one or more mechanics: an enum variant of the syntax tree, a keyword such as `first strike`, or a type such as `Trigger` ([details](../architecture/overview.md#what-checks-what)).

The runner plays through the engine's normal decisions. An action the engine doesn't offer fails the scenario, and `illegal` checks that something isn't offered. The language is in [`SYNTAX.md`](../../crates/antikythera-scenario/SYNTAX.md).

| Directory | Holds |
|---|---|
| `scenarios/m1` to `m5`, `modern` | Written by hand, by feature |
| `scenarios/agents`, `scenarios/llm` | One file per card, written by agents and by `model-author` |
| `scenarios/xmage` | Converted from XMage. Don't edit these |
| `scenarios/puzzles` | Positions with a win this turn, also used by `aky-bench` |
| `scenarios/unconfirmed` | Checks of suspected faults |

Make sure a new scenario can fail: break the code it tests and see that it notices.

### Skipped scenarios

A `skip` line must give a reason in one of these forms. [`tests/skips.rs`](../../crates/antikythera-scenario/tests/skips.rs) checks them.

| Reason | Means |
|---|---|
| `known issue: <title>`, or `<title> (KNOWN-ISSUES.md)` | The engine is wrong. The title is the bold text of an entry in [`KNOWN-ISSUES.md`](../../KNOWN-ISSUES.md) |
| `adjudicated: <why>` | The test is wrong about the rules |
| `unadjudicated: <failure>` | A converted XMage test that no one has judged. The number of these is fixed by `UNADJUDICATED` in the test |

A skipped scenario that passes fails the test, so fixing a fault means removing its skips. Renaming an entry in `KNOWN-ISSUES.md` means changing the skips and verdicts that name it. Only defects are listed there; a missing card or feature goes in the [coverage backlog](../coverage-backlog.md), which a skip can't cite.

### XMage's tests

`aky-cards convert-xmage` translates XMage's Java tests into scenarios, runs them, and gives each failure a `skip` line. It needs a checkout of [XMage](https://github.com/magefree/mage) in `data/xmage`, with `Mage.Tests/src/test/java/org/mage/test` present. The last commit recorded for it is `d9b802438` (2026-11-16); `data/sources.lock` no longer names one.

```
target/iter/aky-cards convert-xmage --out scenarios/xmage
```

To settle a failing test, add a line to [`VERDICTS.tsv`](../../scenarios/xmage/VERDICTS.tsv) with the test, the verdict and a note, separated by tabs. Then convert again.

| Verdict | Use when | The note gives |
|---|---|---|
| `rules` | The test disagrees with the Comprehensive Rules | The rule |
| `engine` | The engine is wrong | The title of its `KNOWN-ISSUES.md` entry |
| `prompt` | The test answers a question the engine rightly doesn't ask, and passes without the answer | Why it isn't asked |

[`LEDGER.tsv`](../../scenarios/xmage/LEDGER.tsv) lists every XMage test and where it stands. The converter writes it.

| Status | Meaning |
|---|---|
| `pass`, `fail` | Converted; `fail` has no verdict yet |
| `adjudicated`, `known-issue` | Fails, with the verdict `rules` or `engine` |
| `untranslated` | The converter can't translate it |
| `uncovered` | Uses a card we don't have |
| `ignored`, `internals`, `variant`, `multiplayer` | Doesn't apply: switched off in XMage, about XMage's own code, another format, or more than two players |

## The Oracle gate

`aky-cards gate` compares every card's text with Scryfall's ([details](../architecture/card-compiler.md#the-oracle-gate)). `cargo test -p antikythera-cards` runs the same check. Without the downloaded data the test passes without checking anything, unless `AKY_REQUIRE_SNAPSHOT=1` is set.

## The pool digest

`aky-cards pool-digest` prints a hash of every compiled definition. A change to the compiler or the syntax tree that should leave the cards alone gives the same hash before and after. `--dump FILE` writes the text that was hashed, to diff when it doesn't.

## Replaying records

A record written by `aky sim --record-dir DIR` carries what each decision offered. `aky replay --check RECORD` plays it again and compares:

```
target/iter/aky sim --games 20 --record-dir /tmp/games    # before a change
target/iter/aky replay --check /tmp/games/sim-1.json      # after it
```

It exits with an error and names the first decision that differs, with the options now offered and the last events ([an example](../architecture/interfaces.md#records-and-replay)). A difference is either a bug or a rules fix that changed the game; decide which. A record made by another build (format, engine version or the text of its cards) is refused with the field and both values; `--best-effort` replays it anyway. Records from before versioning load as unversioned, and only their result and turn are checked.

Recording plays each game twice, so don't measure throughput with `--record-dir`.

The tests are in [`record.rs`](../../crates/antikythera-core/src/record.rs): `cargo test -p antikythera-core record`.

## Other tests

| Test | Checks |
|---|---|
| [`antikythera-dsl/tests/corpus.rs`](../../crates/antikythera-dsl/tests/corpus.rs) | Every card compiles, is in the right file, and survives being formatted |
| Other tests in `antikythera-dsl/tests` | The compiler refuses cards it would get wrong |
| [`antikythera-core/tests/tables.rs`](../../crates/antikythera-core/tests/tables.rs) | No two flags share a bit, lists of keywords and counters are complete, and `Effect::facts` names every effect |
| [`antikythera-dsl/tests/nested_effects.rs`](../../crates/antikythera-dsl/tests/nested_effects.rs) | Every effect held inside another effect or an ability is reached by `Effect::visit`: checked on a made-up value of every variant and on every compiled ability |
| [`antikythera-dsl/tests/static_analysis.rs`](../../crates/antikythera-dsl/tests/static_analysis.rs) | The facts worked out about cards ahead of a game ([static analysis](../architecture/static-analysis.md)): the stored flags of every ability, definition and the pool can be worked out again from the finished pool, and references to a granter, a batch or changing state are flagged wherever they sit in an ability |
| `antikythera-mcp`, `antikythera-review`, `antikythera-sim`, `antikythera-formats` | Those crates |
| `pytest crates/antikythera-py/python/tests` | The Python bindings, once built. CI runs it |

## Fuzzing

Fuzzing plays random games and looks for panics and games that never end. It doesn't check the rules.

```
scripts/fuzz.sh target/iter/aky               # built-in decks that stress each system
scripts/fuzz-random.sh target/iter/aky 1000   # random decks from every card
```

Both exit with an error if a game panics or doesn't finish, or a run takes longer than `FUZZ_TIMEOUT` seconds (600). Logs go to `target/fuzz`.

`VERIFY_CACHE=1` also checks every use of the [characteristics cache](../architecture/game-state.md#the-cache) against a fresh calculation, as described under [Cache equivalence](#cache-equivalence):

```
VERIFY_CACHE=1 scripts/fuzz.sh target/iter/aky
VERIFY_CACHE=1 scripts/fuzz-random.sh target/iter/aky 300
```

A debug build checks a sample of the cache's answers and questions asked [without a snapshot](../architecture/decisions.md#questions-in-the-middle-of-an-action). It is slower, so play fewer games:

```
cargo build -p antikythera-cli
scripts/fuzz-random.sh target/debug/aky 150
```

## The legality check

What a priority decision offers and what carrying an action out accepts must agree. `Engine::legality_disagreements` ([`engine/legality.rs`](../../crates/antikythera-core/src/engine/legality.rs)) checks one priority decision on clones of the game:

- Each action offered is begun and its questions answered, six ways, and up to forty if those all end undone. If every way ends with the cast or activation undone (CR 726), or it panics, the offer was wrong.
- Each card in the hand that isn't offered, and that no timing rule or prohibition bars, is cast or played anyway. If that works, the offer left out a legal action.

Nothing in a game calls it. Three things run it:

```
target/iter/aky legality --deck1 random:1 --deck2 random:2 --games 50   # seeded games
target/iter/aky scenario --legality scenarios                           # every priority decision of every scenario
cargo test -p antikythera-sim --test legality                           # a few seeded games, in the test suite
```

`aky legality` prints each disagreement and exits with an error if there is one. With `--legality` a scenario that has a disagreement fails and names it. Both are several times slower than a plain run. A disagreement is a defect: fix it, or give it an entry in [KNOWN-ISSUES.md](../../KNOWN-ISSUES.md).

The second test is narrow. Carrying a cast out trusts the choice it is given (it doesn't ask again whether the card has a mana cost or whether an additional cost can be paid), so those are counted as barring the card, and the test finds only what the timing rules and prohibitions would let through.

Over the scenarios the check reports 43 today, each an action offered that no choice of X and targets can finish; KNOWN-ISSUES.md has the two entries ("offered when no choice of X and targets can finish it", "Distribute ... among up to N targets"). In seeded games of random decks the same entry shows as Incriminate and Cannibalize.

## Cache equivalence

The engine keeps derived characteristics until something that can change them happens ([the cache](../architecture/game-state.md#the-cache)). With verification on, each use of the cache is compared with a layer pass made from scratch, and the first difference stops the game with a report: the permanent, the characteristic, the cached and fresh values, and the events since the cache was filled.

```
target/iter/aky --verify-cache scenario
target/iter/aky --verify-cache sim --deck1 layers --deck2 copy --logging
AKY_VERIFY_CACHE=1 <any program that runs the engine>
```

| Test | Runs with verification |
|---|---|
| [`antikythera-scenario/tests/cache_equivalence.rs`](../../crates/antikythera-scenario/tests/cache_equivalence.rs) | Every scenario |
| [`antikythera-sim/tests/cache_equivalence.rs`](../../crates/antikythera-sim/tests/cache_equivalence.rs) | Seeded games on the benchmark suite's decks |

Both are part of `cargo test --workspace`, so CI runs them. In a debug build the first takes two to three minutes, about twice the corpus without verification, and the second under one. Run them, and a verified fuzz, after any change to what calls `cbump` or `off_board_bump`, or to what the layer pass reads. A failure means one of two things:

| Cause | Fix |
|---|---|
| A change to the state affects characteristics and doesn't say so | Add the `cbump`, and a scenario in `scenarios/m5` that fails without it |
| The layer pass reads something off the board without noting it, so `off_board_bump` kept a cache it shouldn't have | Call `read_off_board` where the pass reads it |

## CI

[`ci.yml`](../../.github/workflows/ci.yml) runs on pull requests and on pushes to `main`:

```
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo run -p antikythera-cards -- ingest --locked
AKY_REQUIRE_SNAPSHOT=1 cargo test --workspace
```

A second job builds the Python bindings with the `iter` profile and runs their tests.

[`data.yml`](../../.github/workflows/data.yml) checks each week that the card data can still be downloaded and matches Scryfall's totals. [`release.yml`](../../.github/workflows/release.yml) runs on version tags ([Releases](../decisions/release.md)). Fuzzing and benchmarks aren't in CI.
