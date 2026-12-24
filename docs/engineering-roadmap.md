# Engineering roadmap

Track progress here. The [repository review, §10](history/repository-review-2026-12-23.md#10-recommended-engineering-roadmap) explains the priorities and effort estimates. The [1.0 and 1.1 requirements](v1-requirements.md) define release scope.

All phases come before further work toward 1.0 (decided 2026-12-23). Check off each item once verified, linking the change or results where useful.

## Phase 0: Get CI passing

Every later phase relies on CI to catch regressions. The `ci` workflow last passed on 2026-11-18 and `data` on 2026-12-01.

- [x] Fix the Clippy errors that stop `ci` before it reaches the tests.
- [x] Pin the Rust toolchain so a new stable release cannot break CI.
- [x] Commit the MTGJSON files. MTGJSON serves only its latest build, so the pinned hashes could no longer be fetched.
- [x] Confirm `cargo test --workspace` passes on a GitHub runner.
- [x] Confirm the `data` workflow passes.

## Phase 1: Strengthen the safety net and document the current architecture

### Verification and baselines

- [x] Enforce the Oracle round-trip gate in CI. Fail if its required inputs are missing.
- [x] Make named gates fail when a requested card is missing.
- [x] Make fuzz scripts return a failing exit status on detected failures.
- [x] Fail when a new skipped scenario does not reference a known issue, and validate the references that exist.
- [x] Adjudicate the 369 scenarios skipped as `unadjudicated` (of 390 skipped on 2026-12-23, after refreshing the converted XMage tests); none are left on 2026-12-24: fix each, or link it to a known issue.
- [x] Generate a coverage report distinguishing implemented cards from cards exercised by scenarios (`aky-cards report`).
- [x] Generate the changing statistics in `README.md` from the coverage report (`aky-cards report --readme`; the games-per-second figure is still by hand).
- [x] Automatically verify flag and enum-table invariants (`crates/antikythera-core/tests/tables.rs`). Nested-effect traversal is in Phase 3.
- [x] Add a fixed complex-board benchmark suite and record baseline results (`scripts/bench-suite.sh`, [baseline](history/benchmarks/2026-12-23-baseline.md)).
- [x] Avoid retaining simulation records when the caller does not need them.

### Trace and extract one counter effect

- [x] Publish [`docs/architecture/overview.md`](architecture/overview.md) describing the current engine and card compiler.
- [x] Write [`docs/development/adding-a-mechanic.md`](development/adding-a-mechanic.md) around one existing counter effect. Link its parser, AST, formatter, Oracle renderer, compiler, runtime definition, handler, and scenario.
- [x] Record the manual edits, flags, nested-effect checks, and what each test proves. Use this as the Phase 3 baseline.
- [x] Confirm a focused scenario captures the current behavior before moving the handler. Add coverage if needed (`scenarios/m5/remove-counters.scn`).
- [x] Extract the handler from `apply_effect_now` into `resolution/effects/counters.rs` (under `engine/casting/`), leaving dispatch in place. Rerun the scenario and update the walkthrough links.

## Phase 2: Improve development throughput and split the busiest modules

### Authoring and scenario tools

- [x] Support persistent or batched authoring validation so checking one card need not rebuild the full corpus (`aky-cards check`, `check --serve`).
- [x] Cut card loading back from 2.6 s and 1.2 GB. Replace the compiler's searches of debug-printed ability trees. The searches are replaced (`antikythera-dsl/src/walk.rs`), and on 2026-12-24 loading takes 1.57 s on one core, 0.88 s with cores free, and 542 MB. The 0.70 s it once took is not reached: what remains is each ability stored twice, Oracle text printed for every card, and `ast::Filter` (640 bytes) held inline, which need the engine's card types changed or a cache of the compiled pool on disk ([the performance log](history/performance-log.md)).
- [x] Cache Oracle and similar-card indexes (`data/cache`).
- [x] Index the cards and scenarios affected by each mechanic (`aky-cards mechanics`).
- [x] Support bounded parallel scenario execution (`aky scenario --jobs N`, `AKY_JOBS`).
- [x] Provide structured authoring diagnostics (`gate --json`, `check --json`).
- [x] Record template provenance for automatically authored cards (`data/provenance/`, `aky-cards provenance`).
- [x] Use provenance to revalidate related cards when a template changes (`aky-cards revalidate`).

### Module splits

Prioritize casting and the DSL pipeline. Split core types and state as work reaches them. For each extraction, keep rules fixes separate, avoid widening visibility unnecessarily, and run the applicable gates before merging. Compare canonical DSL and Oracle text for compiler changes; compare legal actions, decision order, and final state for engine changes.

#### Casting and resolution

Keep announcement order visible in one place. Build on the existing `ways` and `grants` modules.

- [x] Move the remaining counter handlers into `resolution/effects/counters.rs`.
- [x] Extract other effect families from `apply_effect_now` into `resolution/effects/` one family at a time, leaving a dispatcher.
- [x] Isolate casting permissions from `engine/casting.rs`.
- [x] Separate cost computation from payment.
- [x] Extract payment without duplicating permission checks.
- [x] Isolate target legality checks.

#### DSL pipeline

- [x] Extract counter-effect parsing from `parse.rs`, keeping grammar precedence centralized.
- [x] Extract counter-effect wording from `render.rs`, keeping shared English conventions centralized.
- [x] Align counter-family module names in `format.rs` and `compile.rs` where that makes the transformations easier to trace.

#### Core definitions and state

Keep DSL and runtime types distinct. Preserve exhaustive matches, public import paths, `GameState` cloning, storage, and serialization.

- [x] Group target specifications and their helpers in focused modules in core `card.rs` and DSL `ast.rs`.
- [x] Group costs and their helpers in each crate.
- [x] Group effect conditions and their helpers in each crate.
- [x] Extract stack records from `state.rs`.
- [x] Extract pending decisions from `state.rs`.
- [x] Extract player state from `state.rs`.

### Documentation and project organization

- [x] Link a documentation index from `README.md` and include the overview and mechanic walkthrough.
- [x] Publish and index a guide to adding a card.
- [x] Publish and index a testing guide.
- [x] Publish and index a benchmarking guide.
- [x] Move current casting and resolution responsibilities and invariants from `design.md` into `docs/architecture/`.
- [x] Document the card compiler in `docs/architecture/`, then migrate the remaining current architecture topics incrementally.
- [x] Preserve decision rationale in `docs/decisions/` and link from the original locations.
- [x] Move dated reports, benchmark results, and coverage waves into `docs/history/`, retaining links from the original locations.
- [x] Separate correctness defects in `KNOWN-ISSUES.md` from missing coverage in `docs/coverage-backlog.md`. Cross-link related entries and preserve identifiers used by skipped scenarios.
- [x] Ask a contributor to find the counter handler, explain its invariants, and run the checks using only the index and guides. Fix any gaps they identify.

## Phase 3: Reduce architectural change coupling

Update the walkthrough and architecture pages in the same change that moves a responsibility or removes a manual step.

- [x] Define a shared resolution context based on what the extracted handlers need (`EffectCtx` in `engine/casting/resolution/context.rs`, with `EffectCtx::new`).
- [x] Remove `decompile.rs`. Nothing used it (this replaces specifying and testing its supported subset).
- [x] Centralize nested-effect traversal and test that nested effects are visited (`card/nested.rs`, `antikythera-dsl/tests/nested_effects.rs`).
- [x] Unify casting proposal validation so action enumeration and execution agree on legality. Timing, activation permission and the "can't" rules each have one implementation, and `aky legality` and `aky scenario --legality` check that offers and execution agree. What is not yet shared is listed in [casting and resolution](architecture/casting-and-resolution.md); 43 scenarios hold an offer that can't be finished (two entries in `KNOWN-ISSUES.md`).
- [x] Generate repetitive DSL transformations for the Phase 1 counter family from one definition (`counter_effects!` in `ast/counters.rs`; the parser, formatter and Oracle wording stay by hand).
- [x] Consolidate static dependency and capability analysis. Per-effect facts are one match with no catch-all, and `CardPool::audit` recomputes every stored fact (`card/analysis.rs`; [the inventory](architecture/static-analysis.md) lists what was left, with its defaults).
- [x] Strengthen replay version checks and report where replay diverges (`aky replay --check`). The engine marker is still the crate version; the decision trace is what catches a change in behaviour.
- [x] Compare the next similar mechanic with the Phase 1 baseline. Record whether independent definitions and manual edits across compiler stages decreased, regardless of file names. `RemoveCountersAmong` took 9 edits where the baseline took 12, and the build forces 5 of them where it forced 4; the parser, formatter and Oracle wording are still written by hand ([the record](history/mechanic-cost-2026-12-24.md)).

## Phase 4: Improve complex-board performance

Use the Phase 1 benchmark suite for before-and-after measurements. Verify cache equivalence before changing invalidation rules.

- [x] Compare cached and uncached characteristic calculations automatically. (`aky --verify-cache`; the corpus and seeded games run verified in CI.)
- [x] Reduce unnecessary layer invalidation while preserving equivalent results. (`docs/history/benchmarks/2026-12-24-layer-invalidation.md`; most remaining passes follow changes on the board and would need per-static dependency tracking.)
- [x] Profile state snapshots and remove unnecessary copies. Most copies were never used; the tests that take one now ask what is in play. The unused copies that remain are listed in `docs/history/benchmarks/2026-12-24-snapshots-tokens-mcts.md`.
- [x] Optimize mass token creation and measure scaling as the board grows. Trigger detection looks only at permanents that have a trigger, so creation is linear in the tokens made.
- [x] Profile MCTS-specific cloning and allocation costs. The copy and re-deal are about 2% of a simulation; the playout is the rest.
- [x] Reprofile priority enumeration and rank the remaining hotspots. Five fixes, and the ranked list of what is left, are in `docs/history/benchmarks/2026-12-24-priority-enumeration.md`.
