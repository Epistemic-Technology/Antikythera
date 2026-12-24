# High-level repository review

**Date:** 2026-12-23  
**Repository snapshot:** `91c3d72f0`

**My overall assessment is that Antikythera has a sound fundamental architecture, an unusually strong testing philosophy, and a growing maintainability problem.** I would keep the fundamental design. I would, however, start investing substantially more in the architecture of the implementation and the infrastructure for developing and validating cards.

The project has reached a point where its original engineering challenges are changing. Getting a general-purpose Magic rules engine working is one problem. Maintaining one with 26,000 cards, tens of thousands of scenarios, and many simultaneous contributors is a different problem.

I think the biggest opportunity now is to make **correctness scale with coverage**, while reducing the cost of implementing each additional mechanic.

This review is based on source inspection, Git history, corpus analysis, existing benchmarks, the design documentation, and the known-issues backlog. The review was read-only. There were already Cargo jobs running on the shared machine, so I did not run additional builds or benchmarks. Performance figures below are from the repository's existing measurements, not fresh measurements of the reviewed commit.

## Executive summary

| Area | Assessment | Priority for improvement |
|---|---|---|
| Fundamental engine architecture | Very good | Low |
| Separation of engine and interfaces | Very good | Low |
| Card DSL as a design choice | Very good | Low |
| DSL implementation | Increasingly difficult to maintain | **High** |
| Rules implementation organization | Increasingly difficult to maintain | **High** |
| Testing methodology | Very good | Medium |
| Evidence of individual card correctness | Uneven | **High** |
| Runtime performance on simple boards | Excellent | Low |
| Runtime performance on complex boards | Significant opportunities | High |
| Card-authoring iteration time | Significant opportunities | High |
| CI and automated regression detection | Weaker than the development process | **High** |
| Documentation and project management | Good, but accumulating debt | Medium |

The five things I would prioritize are:

1. **Make semantic correctness measurable across the card corpus.**
2. **Reduce the number of independent places that must be changed to implement a mechanic.**
3. **Turn the existing verification processes into enforceable automated checks.**
4. **Improve the card-authoring feedback loop, particularly repeated loading and compilation.**
5. **Establish a permanent performance regression suite covering more than the mono-red mirror.**

---

## 1. What you're doing well

### 1.1. The fundamental engine architecture is right

The central abstraction of a resumable engine that advances from decision to decision is an excellent choice.

```mermaid
graph TD
    A[Game state] --> B[Advance rules engine]
    B --> C{Player decision required?}
    C -->|No| B
    C -->|Yes| D[Enumerated legal choices]
    D --> E[Controller]
    E --> F[Selected choice]
    F --> A
    C -->|Game over| G[Result]
```

This gives you a common foundation for:

- Human play
- Random and heuristic agents
- Tree search
- Reinforcement learning
- Language model agents
- Scenario testing
- Deterministic replay
- Debugging

That is a considerable architectural achievement. These are not separate simulations of Magic that need to be kept in agreement. They are clients of the same simulation.

The separation between `antikythera-core`, `antikythera-agents`, `antikythera-sim`, `antikythera-scenario`, the Python bindings, MCP, and the review tools is largely sensible.

I would resist introducing significant alternative execution paths for particular clients. In particular, I would keep the rules engine independent of the assumptions made by AI agents.

### 1.2. The card DSL is the right approach

I think using a closed, declarative DSL rather than implementing each card as arbitrary Rust code is one of the project's best decisions.

Consider `cards/l/lightning-bolt.card`:

```text
card "Lightning Bolt" {
  oracle_id 4457ed35-7c10-48c8-9776-456485fdf070
  cost {R}
  type Instant
  spell: deal 3 damage to any target
}
```

This is approximately what a card definition should look like.

The advantages are substantial:

- Cards can be implemented without recompiling the engine.
- Implementations are relatively easy to review.
- Common mechanics share execution logic.
- A fix to one primitive can correct hundreds of cards.
- Automated authoring becomes possible.
- The card corpus itself becomes a useful structured dataset.
- Static analysis of card behavior is possible.

The temptation, particularly as you approach the difficult tail of Modern and Legacy, will be to introduce escape hatches for individually difficult cards.

**I would continue to resist arbitrary executable card implementations.** There are other ways to address the long tail without giving up the benefits of the DSL.

### 1.3. The Oracle round-trip gate is unusually valuable

The combination of:

- Parsing a card definition
- Compiling it
- Rendering it into Oracle text
- Comparing that text against an authoritative snapshot
- Checking card headers
- Running scenarios

is a much stronger approach than simply implementing a card and checking whether an example game works.

The gate in `crates/antikythera-cards/src/gate.rs` catches entire categories of errors that a scenario-only approach would miss.

The Scryfall snapshot and committed legality table are also good choices for reproducibility.

I have important reservations about what the gate *doesn't* establish, discussed below, but I would absolutely retain it.

### 1.4. The project takes performance seriously without sacrificing the overall design

There are many good implementation decisions here:

- Shared, immutable card definitions through `Arc<CardPool>`.
- Compact identifiers rather than pervasive object references.
- Generational object IDs.
- Explicit separation between printed and derived characteristics.
- Caching derived characteristics.
- Watch masks to avoid unnecessary trigger work.
- Fast paths for games without particular mechanics.
- Reuse of decision-option allocations.
- Parallelism across independent games.
- Deterministic seeded simulations.
- A/B benchmarking against previous binaries.

The discussion in `design.md` §8 shows something particularly valuable: the project has a history of measuring optimizations rather than assuming they work, including documenting attempted optimizations that did not help.

That is a good engineering culture to preserve.

### 1.5. The correctness culture is strong

`KNOWN-ISSUES.md` is a sign of a healthy project, not an unhealthy one.

In particular, I like the distinction between:

- Errors in ordinary play
- Errors requiring specific interactions
- Decisions made by the engine instead of the player
- Multiplayer limitations
- Card-language traps
- Tooling problems

The historical implementation notes, converted XMage tests, explicit references to Comprehensive Rules clauses, and attempts to distinguish rules errors from limitations in the test runner are all unusually thorough.

The project is considerably more honest about its limitations than many projects at a similar stage.

The next step is to turn more of this institutional knowledge into executable safeguards.

---

## 2. The largest architectural problem: the cost of implementing a mechanic

The repository contains approximately **298,000 lines of Rust**. The distribution of those lines is more concerning than the total.

| File | Lines |
|---|---:|
| `antikythera-dsl/src/render.rs` | 52,532 |
| `antikythera-dsl/src/parse.rs` | 42,398 |
| `antikythera-core/src/engine/casting.rs` | 38,181 |
| `antikythera-core/src/card.rs` | 24,196 |
| `antikythera-dsl/src/compile.rs` | 18,180 |
| `antikythera-dsl/src/format.rs` | 18,117 |
| `antikythera-dsl/src/ast.rs` | 13,784 |
| `antikythera-core/src/state.rs` | 12,361 |
| `antikythera-cards/src/author.rs` | 12,171 |
| `antikythera-core/src/engine/mod.rs` | 6,176 |

All paths in this table are under `crates/`.

The first four files account for more than half of the Rust source in the repository. The first ten account for approximately 80%.

A large file is not inherently bad. Magic is a complicated game, and a large amount of code is inevitable.

The more serious problem is **change coupling**.

I examined the last 250 non-merge commits that touched `crates/`.

| File | Commits touching it | Percentage |
|---|---:|---:|
| `casting.rs` | 176 | 70% |
| `card.rs` | 159 | 64% |
| `parse.rs` | 157 | 63% |
| `render.rs` | 154 | 62% |
| `format.rs` | 147 | 59% |
| `compile.rs` | 138 | 55% |
| `decompile.rs` | 125 | 50% |
| `ast.rs` | 125 | 50% |
| `state.rs` | 115 | 46% |

**114 of those 250 commits changed six DSL source files.** And 120 changed both the Oracle renderer and the engine's casting implementation.

This is a stronger indication of architectural debt than line counts alone.

### 2.1. One concept has too many representations

A new mechanic may involve changes to some or all of:

```mermaid
graph TD
    A[New mechanic] --> B[DSL syntax]
    B --> C[Parser]
    C --> D[DSL AST]
    D --> E[DSL formatter]
    D --> F[Oracle renderer]
    D --> G[Compiler]
    G --> H[Core representation]
    H --> I[Decompiler]
    H --> J[Rules execution]
    H --> K[Static analysis and flags]
    H --> L[Game state]
    J --> M[Scenarios]
```

Some duplication is necessary. The source language and runtime representation need not be identical, and there is a good argument for keeping them distinct.

But there is a great deal of repetitive structural work here. Every independent implementation of the same concept creates opportunities for:

- Forgetting to propagate a field.
- Rendering a condition that the compiler doesn't preserve.
- Compiling an effect that the runtime interprets differently.
- Incorrectly classifying the effect for an optimization.
- Failing to traverse a nested effect.
- Supporting something in one context but not another.

Several entries in `KNOWN-ISSUES.md` are exactly these kinds of failures.

#### What I would do

Introduce a **declarative source of truth for the repetitive parts of mechanics**, incrementally.

For example, a simple effect could have a single specification describing:

- Its name and fields.
- Its DSL syntax.
- Its canonical DSL formatting.
- Its Oracle wording.
- Its runtime lowering.
- Its static dependencies and capabilities.
- Any nested effects.

From this specification, generate the straightforward transformations.

Keep handwritten implementations for genuinely complicated parsing, English grammar, and execution semantics.

I would start with one relatively regular family, such as:

- Counter manipulation
- Simple life changes
- Straightforward card movement
- Simple numerical conditions
- Simple continuous modifications

The goal would not be to build a universal metaprogramming language. It would be to eliminate mechanical repetition where the mapping is already straightforward.

**A good success criterion:** adding an ordinary new effect should usually require one definition, one execution implementation, and tests—not coordinated manual edits across eight files.

I would also reassess the cost-benefit ratio of `decompile.rs`. It is over 6,000 lines, appears in half of recent Rust-changing commits, and the known-issues list documents both lossy transformations and unreachable cases. If this functionality is important, make its supported subset explicit and test it. If it isn't important enough to maintain at feature parity, stop requiring that parity.

### 2.2. `casting.rs` is doing far too much

`crates/antikythera-core/src/engine/casting.rs` is the clearest candidate for architectural improvement.

It contains:

- Priority enumeration
- Casting permissions
- Alternative costs
- Additional costs
- Mana payment
- Target legality
- Conditions
- Spell resolution
- Ability resolution
- Token creation
- Damage effects
- Counter manipulation
- Library manipulation
- Numerous mechanics only tangentially related to casting

One function, `apply_effect_now`, spans approximately **11,600 lines**, beginning at line 24,113.

That is an extraordinary amount of logic to put behind a single function boundary.

I would split this based on **rules responsibilities**, not merely file size.

For example:

```text
engine/
  casting/
    mod.rs
    permissions.rs
    ways.rs
    costs.rs
    payment.rs
    targets.rs
    grants.rs
    announcement.rs
  resolution/
    mod.rs
    context.rs
    conditions.rs
    recipients.rs
    effects/
      damage.rs
      life.rs
      counters.rs
      tokens.rs
      zones.rs
      library.rs
      copying.rs
      combat.rs
      choices.rs
      continuous.rs
```

Rust makes this reasonably straightforward because you can continue implementing methods on `GameState` across multiple modules.

But I would not stop at physically separating files.

The real goal is to establish boundaries around what each part of the engine is responsible for deciding.

For example:

- Casting permissions decide whether a player may propose a cast.
- Cost computation determines what must be paid.
- Payment determines whether and how that cost can be paid.
- Resolution interprets the resulting effects.
- Zone movement enforces the invariants of changing zones.

These responsibilities should not each have slightly different answers to the same underlying question.

The recently extracted `casting/ways.rs`, `casting/grants.rs`, and `cast_way.rs` are moves in the right direction.

### 2.3. Casting needs a more unified semantic model

I think this is one of the most worthwhile architectural investments from a correctness perspective.

The engine has numerous methods such as:

- `castable`
- `exile_castable_as`
- `bestow_castable`
- `mutate_castable`
- `overload_castable`
- `disturb_castable`
- `warp_castable`
- `escape_castable`
- `free_flashback_castable`
- `top_castable`

There are legitimate differences between these mechanics. But they also have a considerable amount in common.

The existing `CastWay` is a valuable abstraction for recording how a cast begins. I would extend this general idea further upstream.

Conceptually:

```rust
struct CastProposal {
    card: ObjId,
    player: PlayerId,
    origin: Zone,
    face: CardRef,
    permission: CastPermission,
    alternative: AlternativeCost,
    timing: TimingPermission,
}
```

The various mechanics should primarily be responsible for **producing proposals**.

A shared pipeline should be responsible for validating them:

```mermaid
graph TD
    A[Generate cast proposals] --> B[Determine spell characteristics]
    B --> C[Check permissions and prohibitions]
    C --> D[Check timing]
    D --> E[Check modes and targets]
    E --> F[Determine costs]
    F --> G[Check payment feasibility]
    G --> H[Offer legal choice]
    H --> I[Execute casting procedure]
```

This is a conceptual model, not a suggestion that every stage needs a heap-allocated object or a separate runtime pass.

The important property is that an alternative way to cast a card should inherit ordinary casting restrictions unless a specific rule overrides them.

The open issues concerning alternate costs, granted permissions, casting particular faces, and casts offered without a feasible payment are evidence of the problem this would address.

I would consider this a higher-value refactor than simply splitting `casting.rs` into smaller files.

### 2.4. Make more engine invariants mechanically enforceable

One of the more concerning entries in `KNOWN-ISSUES.md` is the warning about independently developed branches silently colliding on bit assignments and table lengths.

That is exactly the sort of thing developers should never have to remember to coordinate manually.

I would look for opportunities to generate or statically verify:

- Bit assignments for flags.
- Enum variant counts.
- Tables of all keywords.
- Counter-kind tables.
- Trigger and event masks.
- Nested effect traversal.
- Effect capability summaries.

Where possible, a new enum variant should produce a compiler error until its necessary handling has been supplied.

For example, an exhaustive effect visitor should be the single authoritative description of which effects contain other effects. Consumers should build on that visitor rather than maintaining their own partial recursive walks.

This becomes especially important given the project's parallel, agent-assisted development process.

---

## 3. Correctness: the biggest issue going forward

### 3.1. Oracle matching is necessary but not sufficient

The Oracle gate establishes something approximately like:

> The card definition can be rendered as the expected card text.

It does not establish:

> The compiled card definition causes the rules engine to implement that text correctly.

The parser, renderer, compiler, and execution engine can disagree. They can also agree on an incorrect interpretation.

For example, a definition involving a choice of player might have the right:

- Player choice
- Effect
- Number
- Oracle wording

while applying that effect to the wrong player at runtime.

The renderer cannot detect that.

This is not a hypothetical concern. The repository's own implementation history documents batches in which cards passed the gate with incorrect meanings.

`KNOWN-ISSUES.md` currently lists 130 card-language traps, according to its summary table.

I would make the distinction between textual and semantic coverage much more visible throughout the project.

### 3.2. Measure multiple kinds of card coverage

At present, the most prominent coverage metric is card availability.

I would introduce a generated report with several independent dimensions.

| Coverage level | Meaning |
|---|---|
| Defined | A card definition exists |
| Compiled | The engine accepts the definition |
| Oracle-verified | Header and rendered Oracle text match |
| Scenario-referenced | An active scenario references the card |
| Exercised | A scenario actually invokes its relevant ability |
| Behavior-verified | An assertion checks its distinctive effect |
| Interaction-tested | Relevant interactions with other mechanics are tested |
| Known limitations | The card is affected by an open correctness issue |

These need not form a perfectly linear progression. They are different kinds of evidence.

#### A preliminary corpus measurement

I performed a simple textual analysis of the current checkout.

- I found **26,066** distinct names in top-level `card` declarations with quoted names.
- I found approximately **33,781** scenario declarations.
- Approximately **373** of those scenario blocks contained a `skip` directive.
- Of 25,309 card names without a ` // ` separator, **10,130** did not occur as an exact quoted string in the body of an active scenario.

That last number is approximately **40%**.

This is a heuristic, not an authoritative coverage result. It does not account for all ways of referring to cards, indirect testing, generated setups, or mechanics shared across cards. Conversely, merely mentioning a card in a scenario is not evidence that its distinctive behavior is tested.

Nevertheless, it is a strong reason to implement a proper coverage report.

It would let you distinguish between:

- A vanilla creature with no dedicated scenario because its behavior is thoroughly covered by other cards.
- A newly implemented complex card with no evidence that its unique mechanic works.
- A card appearing in dozens of scenarios solely because it provides mana or serves as a target.

Those are very different situations.

### 3.3. Test mechanics, not just cards

One of the greatest advantages of the DSL is that it gives you access to the *structure* of card behavior.

I would exploit this considerably more.

Suppose 150 cards share a particular effect involving moving an object to another zone.

Instead of writing 150 similar scenarios, create a parameterized set of tests for the mechanic's relevant semantics:

- The normal case.
- The target has become illegal.
- The target has changed zones and returned.
- The source has left the battlefield.
- The controller of the source has changed.
- The target has changed controller.
- The event is replaced.
- Multiple replacement effects apply.
- A triggered ability observes the event.
- The effect is copied.
- An optional choice is declined.

Not every test applies to every effect. The compiler knows enough about the structure of many effects to establish which ones do.

This would produce a **mechanic-by-interaction coverage matrix**.

| Mechanic | Normal | Illegal target | Copy | Replacement | Controller change | Source gone |
|---|---|---|---|---|---|---|
| Deal damage | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| Move permanent | ✓ | ✓ | ✓ | ✓ | ? | ✓ |
| Delayed trigger | ✓ | — | ? | ✓ | ? | ✓ |
| Granted cast | ✓ | ✓ | ? | — | ? | ? |

The table is illustrative, not a measurement of current coverage.

This approach would help identify systematically missing tests rather than relying on someone to think of a troublesome card pairing.

### 3.4. Use metamorphic and differential testing

There are many Magic correctness properties that can be tested without knowing the exact expected result of an arbitrary game.

#### Determinism

Given the same initial setup, seed, and decisions:

- The same legal choices appear.
- The same events occur.
- The same game result is reached.

#### Clone equivalence

Cloning the engine at any decision and applying equivalent choices to both instances should give equivalent subsequent states.

#### Logging independence

Running a game with logging enabled or disabled should not change any rule-relevant result.

#### Cache equivalence

Cached characteristics should equal freshly recomputed characteristics.

#### Legality consistency

Subject to exceptions explicitly permitted by the rules, actions represented as legal should have a legal continuation through the relevant choice and payment process.

#### Representation equivalence

Cards implemented using two deliberately equivalent DSL constructions should have equivalent behavior.

#### Observation invariance

Changing information hidden from a player, while preserving everything that player is allowed to know, should not change that player's observation or expose the hidden information through agent interfaces.

Some of these properties already have partial coverage. I would make them systematic, particularly for seeded random games.

**The cache-equivalence test is especially valuable**, because it would also unlock safer performance optimizations.

---

## 4. CI and verification need to catch up with the development process

I found a concrete discrepancy between the project's stated acceptance process and what its GitHub workflows enforce.

### 4.1. The Oracle gate can silently be skipped in CI

`crates/antikythera-cards/tests/gate.rs` contains:

```rust
if !gate::snapshot_present(&data) {
    eprintln!("no Scryfall snapshot; skipping the round-trip gate");
    return;
}
```

That behavior is perfectly reasonable for an offline developer checkout.

However:

- `.github/workflows/ci.yml` checks out the repository and runs formatting, Clippy, and workspace tests.
- The full Scryfall snapshot is not committed.
- `.github/workflows/data.yml` fetches the snapshot and checks statistics, but does not run the Oracle gate tests.

Therefore, **a clean CI checkout can report passing tests without having verified the Oracle correspondence of the card corpus**.

The same problem applies to the committed legality-table consistency test.

I would fix this relatively soon.

Introduce a required data-backed verification job that:

1. Obtains the pinned snapshot, using a cache keyed by `data/sources.lock`.
2. Verifies the snapshot.
3. Runs the full Oracle gate.
4. Verifies the committed legality table.
5. Fails if the snapshot is missing rather than treating that as a successful test.

Maintain the current offline behavior for ordinary local testing.

I would also consider replacing the gate's current minimum of 100 matched cards with a meaningful regression check against a generated baseline. Similarly, the DSL corpus test's minimum of 130 definitions is no longer a useful safeguard against significant accidental corpus loss.

### 4.2. Skipped scenarios need enforceable accountability

`crates/antikythera-scenario/tests/corpus.rs` counts skipped scenarios but does not fail because of them.

Again, allowing known failures is sensible. The problem is that the policy in `docs/v1-requirements.md` is stronger than the actual check.

I would give known issues stable identifiers:

```text
CAST-0042
LAYERS-0017
DSL-0081
```

Then require skipped scenarios to reference them:

```text
skip "CAST-0042"
```

Have the verification tooling check that:

- Every skipped scenario references an open issue.
- Every referenced issue exists.
- A closed issue has no remaining skipped scenarios.
- The number of skipped scenarios cannot increase without an explicit corresponding change.
- Known failing scenarios are periodically run without skipping, to detect unexpected passes.

This makes it much harder for a regression to disappear into a skipped test, and much easier to discover when a fix has resolved several related problems.

### 4.3. Fuzzing needs machine-verifiable outcomes

`scripts/fuzz.sh` and `scripts/fuzz-random.sh` are useful development tools, but they are primarily designed to produce output for a human or agent to inspect.

I would make them suitable for automated gating.

They should fail explicitly on:

- A panic.
- An unfinished game.
- A timeout.
- Missing or malformed results.
- A failed simulation process.

The failed game configuration, seed, and action history should be retained as an artifact.

There is also an important distinction between putting a card in a random deck and actually exercising its behavior.

A fuzz coverage report should ideally distinguish cards that were:

- Included in a deck
- Drawn
- Cast
- Resolved
- Activated
- Triggered
- Involved in a replacement effect

That would make the fuzzing acceptance criterion in `docs/v1-requirements.md` much more meaningful.

### 4.4. The feedback loop for scenarios appears more serial than it needs to be

Both the workspace corpus test and the CLI scenario runner iterate through files sequentially in the code I inspected:

- `crates/antikythera-scenario/tests/corpus.rs`
- `crates/antikythera-cli/src/main.rs:252`

The card pool is already shared through `Arc`, and individual scenarios should largely be independent.

I would benchmark bounded parallel execution by file or group of scenarios, collecting reports in deterministic order before printing them.

This should respect the shared machine's resource limits; I would not simply give every test process access to every core.

More importantly, I would build a **targeted scenario runner** that can select scenarios based on affected mechanics rather than requiring the entire corpus to establish confidence in a local change.

---

## 5. Runtime performance

The existing runtime performance is impressive for the size and complexity of the rules engine.

I would not pursue a wholesale rewrite of the state representation or introduce a more complicated execution architecture without compelling measurements.

There are, however, several concrete opportunities.

### 5.1. Broaden the definition of performance

The mono-red mirror is a good microbenchmark for common-path overhead. It should remain.

It is insufficient as the principal performance acceptance criterion for a general Magic engine.

The project's existing measurements show a substantial difference between:

- Simple aggressive decks.
- Decks with many continuous effects.
- Random decks drawn from the wider card corpus.
- Pathological boards with thousands of tokens.

The existing historical profiles in `KNOWN-ISSUES.md` report:

| Area | Historical measurement |
|---|---:|
| Priority-option enumeration | ~40% of random-deck gameplay |
| Layer computation | ~⅓ of random-deck gameplay |
| State snapshots | ~9% of random-deck gameplay |
| Engine initialization | ~5% of mono-red gameplay |
| Record construction | ~3% of mono-red gameplay |
| Card-pool startup | ~0.70 seconds |
| Peak startup heap | ~434 MB |

These are historical and partly inclusive measurements; they should not be added together.

I would establish a small permanent benchmark suite.

| Benchmark | What it protects |
|---|---|
| Mono-red mirror | Baseline execution overhead |
| Frozen random decks | General card complexity |
| Trigger-heavy decks | Event dispatch |
| Continuous-effect decks | Layer computation |
| Replacement-heavy decks | Mid-event decisions |
| Modern archetype matchups | Realistic competitive workloads |
| Large token battlefield | Scaling behavior |
| MCTS decisions | Search-specific overhead |
| Card compilation | Developer iteration time |
| Scenario corpus | Correctness feedback time |

Measure not only games per second but also:

- Decisions per second.
- Time per decision.
- Allocations per game.
- Peak memory.
- Number of characteristic recomputations.
- Number of state snapshots.
- Number of snapshots that actually encounter a question.
- Tail latency for particularly expensive games.

The last three are especially useful because they explain *why* a performance regression occurred.

### 5.2. A concrete low-risk improvement: stop retaining unnecessary game records

There is a specific opportunity in `crates/antikythera-sim/src/lib.rs`.

`play()` constructs a complete `GameRecord` for every game, including cloned card names and copied action history.

Then `batch_with()` does this, conceptually:

```rust
let summaries: Vec<GameSummary> = games
    .into_par_iter()
    .map(play_game)
    .collect();

for summary in summaries {
    update_statistics(summary);
}
```

Even when the caller only wants aggregate statistics and the `on_game` callback does nothing, all game records are constructed and retained until the entire batch finishes.

That has two costs:

1. Unnecessary record construction.
2. Memory consumption growing with the total number of games rather than the number of concurrent games.

There is even duplicate record construction on the panic path.

I would introduce an explicit recording policy:

```rust
enum RecordPolicy {
    None,
    Failures,
    All,
}
```

Then aggregate statistics using per-worker accumulation and reduction, emitting requested records immediately and dropping them.

For ordinary simulations, records need only be constructed when requested or when a failure requires one.

This is one of the first runtime optimizations I would implement because it is relatively isolated and does not require changing the rules engine.

#### A related benchmarking issue

The reported `games_per_second_cpu()` is calculated from the sum of per-game `Instant` durations, not directly measured CPU time. Furthermore, the normal record construction happens after the per-game `elapsed` field is evaluated.

Consequently, an improvement to record construction may improve actual batch wall time without appearing in the current headline per-core metric used by `scripts/bench.sh`.

I would distinguish clearly between:

- End-to-end batch throughput.
- Engine-only throughput.
- Per-worker elapsed-time estimates.

Otherwise, some useful optimizations can be invisible to the benchmark.

### 5.3. Layer computation is probably the largest important structural optimization

`crates/antikythera-core/src/layers.rs` already contains considerable optimization work. The implementation is not naïve.

The larger problem is cache invalidation.

The existing notes indicate that relatively small changes can invalidate the derived characteristics of the entire board. A subsequent trigger check or characteristics query then recomputes the layer system.

This is particularly expensive when:

- Cards move in and out of graveyards.
- Many tokens enter.
- A sequence of effects makes repeated small changes.
- Only a small fraction of the board depends on the changed fact.

I would investigate **dependency-aware invalidation** before attempting fully incremental layers.

For example, card compilation could produce a conservative summary of which environmental facts an ability reads:

```rust
struct Dependencies {
    reads_hand_sizes: bool,
    reads_graveyards: bool,
    reads_life_totals: bool,
    reads_creature_counts: bool,
    reads_counters: bool,
    reads_tapped_state: bool,
}
```

The active battlefield would maintain a summary of these dependencies.

If no active relevant effect reads graveyards, a graveyard change should not invalidate a cache solely because some card somewhere in the corpus could depend on graveyards.

The important qualification is that these summaries must account for dynamic grants, copies, abilities in other zones, and other non-obvious dependencies.

That is why I would pair this project with a slow, authoritative recomputation mode:

```text
Run optimized cached path
Run conservative uncached path
Compare characteristics
Report first difference
```

This is an ideal example of a development investment that could improve both performance and correctness.

I would **not** start with a sophisticated per-object incremental layer engine. Magic's dependency rules, timestamps, ability removal, and effects spanning layers make that a considerably riskier undertaking.

### 5.4. State snapshots deserve a focused optimization pass

The engine's solution to mid-event decisions is clever.

In `crates/antikythera-core/src/engine/mod.rs:548`, the engine may:

1. Clone the state.
2. Attempt an action.
3. Encounter a decision during execution.
4. Restore the earlier state.
5. Ask the player.
6. Replay the action with the answer.

This allows a great deal of rules code to be written in a natural imperative style instead of turning every effect into an explicit continuation.

I consider that a reasonable tradeoff.

The existing measurements suggest the problem is primarily that the engine takes many snapshots unnecessarily. The issue tracker records 478 of 709 snapshots encountering no question in one sample.

I would instrument:

- Why a snapshot was requested.
- Which mechanic caused it.
- Whether a question occurred.
- How much state was cloned.
- How many times the action was replayed.

Then narrow the conservative checks that account for the most unnecessary snapshots.

I would consider introducing explicit continuation state only for mechanics that repeatedly demonstrate expensive replay behavior.

A wholesale conversion of the engine to continuations, an undo log, or a persistent data structure would be a much larger maintenance burden. I do not see evidence yet that it is warranted.

### 5.5. MCTS should have its own performance workstream

`crates/antikythera-agents/src/mcts.rs:76` clones the engine for each iteration, determinizes it, and clones the current decision repeatedly during simulated play.

Some of that work is fundamental to the search approach. Some may not be.

I would profile:

- Engine cloning.
- Decision cloning.
- Determinization.
- Legal-action enumeration.
- Greedy rollout decisions.
- Terminal evaluation.
- Allocation of search nodes and paths.

In particular, a search-specific engine fork might omit history, logs, and other data not needed by search, provided semantic equivalence is tested.

There is also a correctness problem that should be addressed alongside optimization: the documented exposure of an opponent's actual sideboard during determinization.

An important benchmark for the agents is not just games per second, but **playing strength at a fixed wall-clock budget**.

Improving simulation throughput is valuable, but only insofar as it translates into more useful search.

---

## 6. Efficiency of implementing new cards

This is where I think the project has the greatest opportunity to gain development speed in the near term.

### 6.1. Stop rebuilding the world to check one card

The draft-directory approach using `MTG_CARDS_DIR` is already a useful optimization. It avoids recompiling Rust for ordinary card additions.

But there is still considerable unnecessary work when running individual commands.

For example, in `crates/antikythera-cards/src/main.rs:792`, even a gate invocation naming one card:

1. Loads the full card corpus.
2. Checks compilation errors for the full corpus.
3. Filters to the requested card and dependencies.
4. Performs the gate comparison.

`gate::oracle_records()` then reads through the Scryfall card snapshot to find the requested records.

`builtin_pool()` similarly parses and compiles the corpus at startup.

The existing startup figure of 0.70 seconds is not alarming for launching a game application. It is expensive for a process that may be launched hundreds or thousands of times during an authoring wave.

At that historical rate, 1,000 invocations spend almost 12 minutes on initialization alone, before considering additional snapshot loading or actual checks.

#### What I would build

A persistent authoring session or batch process.

```mermaid
graph TD
    A[Start authoring session] --> B[Load Oracle snapshot once]
    B --> C[Index existing cards]
    C --> D[Compile baseline pool]
    D --> E[Accept card drafts]
    E --> F[Parse changed definitions]
    F --> G[Compile affected definitions]
    G --> H[Check Oracle text]
    H --> I[Run relevant scenarios]
    I --> J[Return structured diagnostics]
    J --> E
```

It need not initially be a server. A long-running CLI accepting newline-delimited requests, or a batch command accepting a directory of drafts, would be sufficient.

I would start by caching:

- Oracle records by ID.
- Oracle records by card name.
- Parsed baseline card definitions.
- The baseline compiled pool.
- Token and emblem dependencies.
- Similar-card search indexes.

The repository already has `load_into()` in `antikythera-dsl/src/lib.rs`, which is a useful starting point for investigating incremental addition. Replacement of existing definitions and dependent cards will need more care.

I would retain the full clean compilation as a final acceptance step.

**The interactive authoring loop and the authoritative verification loop do not need to do the same amount of work.**

### 6.2. Make failure modes explicit

There is a potentially dangerous interaction between the lenient authoring mode and the named gate.

With `MTG_CARDS_DIR` set, the DSL loader deliberately skips files that fail to parse.

The gate command filters the resulting corpus by requested name and bases success on the statuses of the rows it receives. I did not see a check that every requested card name actually produced a row.

That means an absent, misspelled, or skipped requested card can potentially result in a successful exit without a `Match` for that card.

This is particularly important for automated authors relying on process exit status.

I would require:

- Every requested card produces exactly one appropriate result.
- A missing requested card is an explicit failure.
- A malformed draft cannot be silently replaced by an older baseline definition.
- Results include the source path of the definition that was checked.
- Machine-readable output distinguishes parse failure, compile failure, mismatch, and absence.

The leniency for unrelated drafts can remain.

### 6.3. Track provenance for automatically authored cards

The template-authoring system is an excellent idea, but it creates a form of inherited technical debt.

A template with a subtly wrong meaning can produce many cards that match Oracle text incorrectly in the same way.

The known-issues list already identifies this risk.

I would maintain generated provenance information such as:

```text
Card: Example Card
Authoring method: Template
Source template: destroy-target-variant-17
Derived from: Existing Card
Mechanics: Target, Destroy, Conditional
Validation:
  Oracle: Match
  Scenario: Pass
  Interaction tests: 4/6
```

This doesn't need to be embedded in every `.card` file. It could be a generated index.

Then, when a semantic error is found:

1. Identify the underlying template or primitive.
2. Find all structurally related cards.
3. Revalidate those cards.
4. Identify additional regressions automatically.

The key advantage is that **finding one bug becomes a means of finding and fixing an entire family of bugs**.

### 6.4. Rank implementation work by more than card count

The existing census and coverage-wave approach already moves in this direction. I would formalize it further.

For every missing primitive, estimate:

- Number of additional cards enabled.
- Number of existing cards corrected.
- Number of affected formats.
- Frequency of competitive play.
- Number of existing workarounds eliminated.
- Implementation complexity.
- Expected runtime cost.
- Risk of introducing incorrect broadly shared behavior.

For example, fixing a common targeting primitive that affects 200 existing cards and unlocks five new ones may be more valuable than implementing 25 obscure new cards.

This is particularly important as Modern coverage approaches 100%. The remaining cards will disproportionately involve unique or structurally difficult mechanics.

The project should not allow the last few percentage points of availability to dictate an unhealthy architecture for the rest of the engine.

### 6.5. Improve structured diagnostics for automated contributors

The agent-assisted authoring workflow is sufficiently prominent that I would treat it as an official client of the engine.

Provide a structured validation interface capable of explaining:

- What the parser expected.
- Which constructs are unsupported.
- Why compilation rejected the definition.
- What a selector refers to.
- Which Oracle clause differs.
- Which existing mechanic is closest.
- Which scenarios are relevant.
- Whether the card depends on a known limitation.

A carefully designed machine-readable explanation will often save more development time than a further small improvement in the card generator.

The ideal is for contributors—human or automated—to spend their time reasoning about Magic, not reconstructing the internal behavior of the authoring tools.

---

## 7. Replay and information boundaries

There are two additional areas I would address before treating the interfaces as stable.

### 7.1. Replay needs stronger versioning and divergence detection

`crates/antikythera-core/src/record.rs` records deck names, configuration, a seed, action indices, and an engine version.

This works well for deterministic replay against the same implementation.

However, `ENGINE_VERSION` is currently the Cargo package version, and replay applies the recorded choice indices without verifying that the meaning or ordering of the choices has remained the same.

A new legal option inserted earlier in the list could cause an old recording to replay a different action without immediately producing an out-of-range error.

I would add:

- An explicit record format version.
- An engine implementation identifier.
- A card corpus identifier.
- Optional decision fingerprints.
- Verification of the final recorded result and turn count.
- A clear distinction between compatible replay and best-effort replay.

This is particularly important for a public benchmark whose historical games should remain interpretable.

It also provides an excellent regression-testing mechanism: replay a representative corpus of historical records against a new engine and identify the first divergence.

Some divergences will be legitimate rules fixes. Those can be adjudicated explicitly.

### 7.2. Centralize the player-information model

One recurring category of known issues involves a disparity between:

- What the rules say a player can know.
- What a player view exposes.
- What the Python observation contains.
- What an agent reads directly.
- What a determinized search state preserves.

I would try to establish a single authoritative model of visibility and player knowledge, especially for:

- Revealed cards.
- Hidden zones.
- Sideboards.
- Looking at cards.
- Controlling another player.
- Previously known information.
- Choices made during resolution.

The greedy agent, Python encoder, MCP client, and MCTS determinizer need not have identical representations, but they should derive their information permissions from the same rules.

This is not just a correctness issue. It is essential to the credibility of agent comparisons, training results, and benchmarks.

---

## 8. Documentation and project organization

The repository actually has a great deal of good documentation. The issue is that different kinds of documentation have accumulated together.

`design.md` is 3,640 lines long and contains a mixture of:

- Current architecture.
- Original design intentions.
- Historical decisions.
- Benchmark results.
- Milestone plans.
- Implementation reports.
- Outstanding questions.
- Coverage-wave records.

This is valuable history, but it makes it harder for someone to discover the present architecture.

Similarly, `KNOWN-ISSUES.md` and `docs/coverage-backlog.md` together contain over 4,000 lines.

I would gradually reorganize toward something like:

```text
docs/
  architecture/
    overview.md
    game-state.md
    decisions.md
    casting.md
    effects.md
    layers.md
    card-compiler.md
    information.md
  development/
    adding-a-card.md
    adding-a-mechanic.md
    testing.md
    performance.md
  decisions/
    ...
  history/
    milestones.md
    coverage-waves.md
  v1-requirements.md
```

I would keep the historical content rather than deleting it.

The most useful new document would probably be **"Adding a mechanic."** It should explain the lifecycle of a mechanic, the invariants that must be maintained, and how to establish that the mechanic behaves correctly.

The best version of this document would get shorter over time as the architecture eliminates manual coordination requirements.

I would also generate the volatile statistics in `README.md` automatically. Its last update in this checkout was the December 10 coverage wave, and the corpus has clearly continued to grow since then.

---

## 9. What I would *not* do

There are several superficially attractive architectural changes I would avoid.

### I would not rewrite the engine around an ECS

The game has many interacting components, but that does not mean an entity-component-system architecture would simplify Magic's semantics.

The current flat, clonable state and shared definitions are a good fit for simulation and search.

### I would not introduce one Rust class or implementation per card

That would make some individual cards easier to implement and make the whole system much harder to reason about.

### I would not replace all enum dispatch with dynamic dispatch

The existing closed representations provide exhaustiveness, opportunities for static analysis, and good performance characteristics.

The problem is how those representations are maintained, not their existence.

### I would not implement a general-purpose incremental layer system yet

First improve instrumentation, dependency summaries, and conservative invalidation.

### I would not optimize primarily for the mono-red benchmark

It is a useful regression sentinel, not a complete measure of engine performance.

### I would not undertake a large, simultaneous architectural rewrite

The existing card corpus and scenario suite are enormously valuable assets. Use them to enable small, independently validated refactors.

---

## 10. Recommended engineering roadmap

Track implementation in the [engineering roadmap checklist](../engineering-roadmap.md).

Given the 1.0 and 1.1 objectives in `docs/v1-requirements.md`, I would distinguish between improvements that should happen before release and larger architectural work that can proceed incrementally.

I would start **documentation and small, behavior-preserving refactors in Phase 1**, alongside the safety net. I would want a contributor to be able to trace one mechanic from card text to a passing scenario before 1.0. I would not make reorganizing every large file a release requirement.

### Phase 1: Strengthen the safety net and document the current architecture

These are relatively isolated changes with high expected value.

| Task | Effort | Value |
|---|---|---|
| Enforce the Oracle gate in CI | Small | Very high |
| Fail named gates on missing cards | Small | High |
| Make fuzz scripts fail reliably | Small | High |
| Enforce skipped-scenario issue references | Small–medium | High |
| Generate card/scenario coverage statistics | Medium | Very high |
| Verify flag and enum-table invariants automatically | Medium | High |
| Add a fixed complex-board benchmark suite | Medium | High |
| Avoid retaining unnecessary simulation records | Small–medium | High |
| Publish an architecture overview and an “Adding a mechanic” walkthrough | Medium | Very high |
| Generate the volatile `README.md` figures from the coverage report | Small | High |

For the walkthrough, pick one existing counter effect. Link to the actual parser, AST, formatter, Oracle renderer, compiler, runtime definition, execution code, and scenario. Explain which flags and nested-effect checks apply, whether decompilation is supported, and what each test proves. Record the manual steps now, while they are still visible.

Then use that same effect for the first extraction from `apply_effect_now`. Cover the current behavior with a focused scenario, move the handler into `resolution/effects/counters.rs`, and leave dispatch in place. Review the move separately from any rules fixes. That gives the next extraction a tested example to follow.

### Phase 2: Improve development throughput and split the busiest modules

| Task | Effort | Value |
|---|---|---|
| Persistent or batched authoring validation | Medium | Very high |
| Cached Oracle and similar-card indexes | Medium | High |
| Mechanic-to-card and scenario dependency index | Medium–large | Very high |
| Bounded parallel scenario execution | Small–medium | High |
| Structured authoring diagnostics | Medium | High |
| Template provenance and related-card revalidation | Medium | High |

#### Split by responsibility, one boundary at a time

I would prioritize the files that repeatedly change together (§2). The first two rows are where I would budget dedicated refactoring time. I would tackle the others as work reaches those areas.

| Area | First split | What should stay together |
|---|---|---|
| `engine/casting.rs` | Continue extracting effect families into `resolution/`. Then separate permission checks, cost computation, payment, and targeting alongside the existing `ways` and `grants` modules. | Keep announcement order visible in one place. A payment helper should not independently decide whether a cast is permitted. |
| DSL `parse.rs` and `render.rs` | Extract counter-effect parsing and Oracle wording into corresponding family modules. Follow the same naming in `format.rs` and `compile.rs` where it helps navigation. | Keep grammar precedence in the parser and shared English conventions in the renderer. Don't duplicate either in each family. |
| Core `card.rs` and DSL `ast.rs` | Group target specifications, costs, and effect conditions with their respective helpers in each crate. | Keep the source and runtime types distinct. Preserve exhaustive matches and existing public import paths. |
| Core `state.rs` | Move stack records, pending decisions, and player state into focused modules. | Keep `GameState` as the clonable aggregate. Moving type definitions need not change storage or serialization. |

For each move, compare the relevant outputs before and after: canonical DSL and Oracle text for the compiler pipeline; legal actions, decision order, and final state for engine changes. Run the full applicable gates before merging. If an extraction requires making a large set of private helpers public, reconsider the boundary.

#### Make current documentation easy to find

Start with a short index linked from `README.md`. Point it at the architecture overview, the mechanic walkthrough, and separate guides for adding a card, testing, and benchmarking. Then migrate `design.md` a topic at a time using the layout in §8:

- Put current behavior and invariants in `docs/architecture/`. Start with casting versus resolution and the card compiler, since those boundaries are changing first.
- Preserve decision rationale in `docs/decisions/` and dated implementation reports, benchmark results, and coverage waves in `docs/history/`. Leave links from the old locations.
- Distinguish correctness defects in `KNOWN-ISSUES.md` from missing coverage in `docs/coverage-backlog.md`. Cross-link related entries and preserve identifiers referenced by skipped scenarios.

A useful acceptance test: ask a contributor to locate the handler, explain its invariants, and run the relevant checks using only the index and linked guides. Fix any step that still requires searching milestone reports.

### Phase 3: Reduce architectural change coupling

| Task | Effort | Value |
|---|---|---|
| Define the shared resolution context needed by the extracted effect handlers | Medium | High |
| Specify and test the supported subset of `decompile.rs` | Medium | High |
| Centralize nested-effect traversal | Medium | Very high |
| Unify casting proposal validation | Large | Very high |
| Generate repetitive DSL transformations for one mechanic family | Medium–large | Very high |
| Consolidate static dependency and capability analysis | Large | Very high |
| Strengthen replay compatibility checks | Medium | High |

The earlier file splits make the code easier to find. This phase should reduce how much of it has to change. Pilot the generated transformations on the same counter family, then compare the next similar mechanic with the Phase 1 walkthrough. Count independent definitions and manual edits across compiler stages, even if the files have been renamed. If the checklist is just as long, the split improved navigation but did not reduce coupling.

I would update the walkthrough and the relevant architecture page in the same change that removes a step or moves responsibility. Do this alongside feature development rather than as a project-wide freeze.

A useful rule would be that every new significant mechanic should either fit an existing abstraction or leave its part of the architecture slightly better organized.

### Phase 4: Improve complex-board performance

Once the verification infrastructure is strong enough:

1. Implement cached-versus-uncached characteristic verification.
2. Reduce unnecessary layer invalidation.
3. Profile and reduce unnecessary state snapshots.
4. Optimize mass token creation and board-scaling behavior.
5. Profile MCTS-specific cloning and allocation costs.
6. Reassess the remaining priority-enumeration hotspots.

---

## 11. The strategic question

The repository appears to have spent much of its recent history optimizing for **cards implemented per development wave**.

That has been remarkably successful. Getting this far in Standard and Modern coverage with a functioning general-purpose rules engine is a substantial accomplishment.

But I think the optimal development strategy is changing.

Earlier in the project, implementing a new primitive might unlock hundreds of cards. There was a strong incentive to maximize breadth rapidly.

Now, an additional primitive may unlock only a handful of cards while adding permanent complexity to:

- The parser
- The formatter
- The compiler
- The renderer
- The runtime
- The static analyses
- The test infrastructure
- Every future contributor's understanding of the system

At this stage, I would start explicitly tracking four measures of engineering progress:

1. **Verified card coverage**, not just available card coverage.
2. **Cost of implementing a new mechanic**, including the number of independent subsystems changed.
3. **Cost of validating a change**, including compilation and scenario execution.
4. **Runtime cost of realistic games**, not just simple games.

If I were allocating development effort over the next few waves, I would roughly aim for:

| Work | Allocation |
|---|---:|
| Remaining card and mechanic implementation | 40% |
| Correctness and regression detection | 25% |
| Architecture and authoring infrastructure | 25% |
| Runtime performance | 10% |

That is a suggested allocation, not a measured optimum. I would adjust it based on release requirements and the importance of the remaining uncovered cards.

---

## Bottom line

I would characterize the project as **a good architecture whose implementation has grown faster than its internal abstractions**.

The fundamental decisions—Rust, a closed card language, immutable definitions, a resumable decision engine, deterministic simulations, Oracle round trips, and scenario-based verification—are all decisions I would make again.

The main risks are now:

- Too much coordinated manual work to implement a mechanic.
- Too many opportunities for the different representations of a mechanic to disagree.
- Insufficient visibility into which card behaviors have actually been verified.
- Verification processes that rely on development discipline rather than automated enforcement.
- Performance costs that grow disproportionately with board complexity.

The encouraging thing is that these problems are closely related. A better structured representation of card behavior would make it easier to generate DSL transformations, analyze dependencies, select relevant tests, identify affected cards, enforce invariants, and optimize runtime behavior.

**If I had to choose one overarching architectural investment, it would be to make the engine's understanding of what a card or effect does more explicit, more centralized, and more machine-analyzable.** That would improve maintainability, implementation speed, correctness, and performance simultaneously.
