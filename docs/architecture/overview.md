# Architecture overview

How the code works today, for finding your way around. The [documentation index](../README.md) lists pages with more detail on each part. [`docs/decisions`](../README.md#decisions) has the reasoning, [`design.md`](../../design.md) the plans, and [`KNOWN-ISSUES.md`](../../KNOWN-ISSUES.md) what is wrong. To follow one mechanic through every stage, read [Adding a mechanic](../development/adding-a-mechanic.md).

## The two halves

**The card compiler** turns a card file into data the engine can run, and back into English to check it. **The rules engine** plays games with that data and knows nothing about card text.

```
cards/*.card ── parse ──► ast::Card ── compile ──► core CardDef in a CardPool ──► engine
                            │
                            ├── format ──► card file text again
                            └── render ──► Oracle text, compared with Scryfall's
```

## Card compiler (`crates/antikythera-dsl`)

More: [The card compiler](card-compiler.md). The language is described in its [`SYNTAX.md`](../../crates/antikythera-dsl/SYNTAX.md).

| File | Job | Entry point |
|---|---|---|
| [`lib.rs`](../../crates/antikythera-dsl/src/lib.rs) | Embeds `cards/` in the binary and loads it. `MTG_CARDS_DIR` reads files at run time instead | `builtin_pool` |
| [`parse.rs`](../../crates/antikythera-dsl/src/parse.rs) | Card file to syntax tree | `parse` |
| [`ast.rs`](../../crates/antikythera-dsl/src/ast.rs) | The syntax tree, including forms that differ only in wording. Targets are in [`ast/targets.rs`](../../crates/antikythera-dsl/src/ast/targets.rs), costs in [`ast/costs.rs`](../../crates/antikythera-dsl/src/ast/costs.rs) and conditions in [`ast/conditions.rs`](../../crates/antikythera-dsl/src/ast/conditions.rs); `ast` re-exports them | `Card`, `Effect` |
| [`compile.rs`](../../crates/antikythera-dsl/src/compile.rs) | Syntax tree to engine definitions: resolves targets, tokens and references | `compile_all`, `add_card` |
| [`format.rs`](../../crates/antikythera-dsl/src/format.rs) | Syntax tree back to card file text | `format` |
| [`render.rs`](../../crates/antikythera-dsl/src/render.rs) | Syntax tree to Oracle text | `oracle_text` |
| [`walk.rs`](../../crates/antikythera-dsl/src/walk.rs) | Visits every struct, variant and field of a syntax tree or an engine definition. The compiler's whole-tree checks and the mechanic index are visitors | `walk`, `hits`, `mentions` |

`aky-cards pool-digest` prints a hash of the whole compiled pool. A compiler change that should leave every definition alone gives the same hash before and after; `--dump` writes the text to diff when it doesn't.

There are two `Effect` types: `ast::Effect` (what the card says) and `antikythera_core::card::Effect` (what the engine does). Several of the first can compile to one of the second.

## Rules engine (`crates/antikythera-core`)

| File | Job |
|---|---|
| [`card.rs`](../../crates/antikythera-core/src/card.rs) | Definitions: `CardDef`, `AbilityDef`, `Effect`, filters and counts. The flags computed from them are in [`card/analysis.rs`](../../crates/antikythera-core/src/card/analysis.rs). Target specifications are in [`card/targets.rs`](../../crates/antikythera-core/src/card/targets.rs), costs in [`card/costs.rs`](../../crates/antikythera-core/src/card/costs.rs) and conditions in [`card/conditions.rs`](../../crates/antikythera-core/src/card/conditions.rs); `card` re-exports them |
| [`state.rs`](../../crates/antikythera-core/src/state.rs) | `GameState`, objects, `emit` ([more](game-state.md)) |
| [`layers.rs`](../../crates/antikythera-core/src/layers.rs) | Current characteristics (CR 613) |
| [`engine/mod.rs`](../../crates/antikythera-core/src/engine/mod.rs) | `Engine`, the main loop, turn structure |
| [`engine/casting.rs`](../../crates/antikythera-core/src/engine/casting.rs) | Priority actions, casting, paying, resolving; the parts split out of it are in `engine/casting/` ([more](casting-and-resolution.md)) |
| [`engine/replace.rs`](../../crates/antikythera-core/src/engine/replace.rs) | Replacement and prevention (CR 614–616; [more](events.md)) |
| [`engine/triggers.rs`](../../crates/antikythera-core/src/engine/triggers.rs) | Detecting triggered abilities, putting them on the stack, resolving them |
| [`engine/sba.rs`](../../crates/antikythera-core/src/engine/sba.rs) | State-based actions (CR 704) |
| [`engine/objects.rs`](../../crates/antikythera-core/src/engine/objects.rs) | Performing changes: moving objects, counters |

### The loop

`Engine::new` runs until the first decision. The caller picks one of the listed options with `Engine::step`, and the engine runs to the next decision or the end of the game. `GameState::run` is the loop inside; `Flow` records where in the turn it is.

Every option in a `Decision` is legal and nothing else is, so agents never need to know the rules ([more](decisions.md)).

### Decisions in the middle of an event

An effect may need an answer part-way through resolving. The engine doesn't suspend there. It takes a snapshot before the action, runs until the question comes up, rolls back, and returns the question. `step` then replays the whole action with the answer added.

Two consequences for anyone writing a handler:

- It can run several times for one resolution, so it must depend only on the state and the answers.
- Snapshots are taken only when `GameState::may_need_mid_decision` expects a question. `Effect::asks` tells it. An effect that asks and isn't listed there fails a debug assertion ("mid-event decision without a snapshot").

### From effect to event

1. `resolve_top` takes the top of the stack, checks its targets, and builds an `EffectCtx`: the source, controller, targets, X, and what earlier instructions did.
2. `apply_effect` wraps each instruction with what must happen around it, such as grouping simultaneous damage and entering permanents.
3. `apply_effect_now` matches the effect and calls its handler. The handlers are in `engine/casting/resolution/effects/`, one module for each family of effects ([list](casting-and-resolution.md#effect-families)).
4. Changes that can be replaced go through `replace.rs` before they happen.
5. `GameState::emit` records each event, and triggered abilities watching for it trigger.

### Flags

A `CardDef` carries flags computed when it's compiled, so common checks don't walk its abilities; the pool carries flags for "some card here does this". [Static analysis](static-analysis.md) lists them all, where each is set, and what a new effect gets by default. [`tests/tables.rs`](../../crates/antikythera-core/tests/tables.rs) checks that no two flags share a bit and that every effect is classified. It can't tell whether a flag is set for every card that needs it.

## The other crates

| Crate | Job |
|---|---|
| `antikythera-cards` | [Scryfall data](card-data.md), the Oracle gate, authoring tools, reports (`aky-cards`) |
| `antikythera-scenario` | The scenario language and runner ([`SYNTAX.md`](../../crates/antikythera-scenario/SYNTAX.md)) |
| `antikythera-match` | [Best-of-N matches](interfaces.md#matches) with sideboards |
| `antikythera-agents` | Random, greedy and search agents |
| `antikythera-sim` | Batches of games |
| `antikythera-formats` | Deck lists and legality |
| `antikythera-cli` | `aky` |
| `antikythera-mcp`, `antikythera-py`, `antikythera-review`, `antikythera-bench` | [Interfaces](interfaces.md): MCP server, Python, game review, model benchmark |

## What checks what

| Check | Shows | Doesn't show |
|---|---|---|
| Oracle gate (`aky-cards gate`) | The card file says what the printed card says | That the engine does it |
| `antikythera-dsl/tests/corpus.rs` | Formatting and re-parsing a card changes nothing | That it means the right thing |
| Scenarios (`aky scenario`) | The engine does the right thing in that situation | Other situations |
| Fuzzing (`scripts/fuzz*.sh`) | Games finish without a panic | That the rules are followed |
| `antikythera-core/tests/tables.rs` | Flags and tables are consistent | That each is used where needed |
| `scripts/bench-suite.sh` | Speed against another binary | |

`aky-cards report` lists which cards a scenario has exercised.

`aky-cards mechanics CounterEffect::RemoveCounters` lists the cards that use a mechanic (an enum variant of the syntax tree, a DSL keyword such as `first strike`, or a type such as `Trigger`) and the scenarios that name those cards. `--card NAME` lists a card's mechanics instead, `--json` prints either as JSON, and `--files` prints only the scenario files, to run just those:

```
target/iter/aky scenario $(target/iter/aky-cards mechanics CounterEffect::RemoveCounters --files --scenarios scenarios)
```

The index is read off the parsed cards ([`mechanics.rs`](../../crates/antikythera-cards/src/mechanics.rs), `mechanics::Index`) and kept in `data/cache` (with the other [authoring caches](../../scripts/coverage/README.md#caches-for-the-authoring-tools)) until a card file, a scenario file or the binary changes.
