# Adding a mechanic

This follows one existing effect, `RemoveCounters`, through every place that handles it. Use it as a checklist for a new effect. Read the [architecture overview](../architecture/overview.md) first if the stages are unfamiliar.

The example is [Fury Charm](../../cards/f/fury-charm.card)'s third mode: "Remove two time counters from target permanent or suspended card."

```
mode: remove 2 time counters from target suspended card or permanent
```

Before starting, check that an existing effect can't already express the card, perhaps with a new filter, count or recipient.

## The stages

Search for the names below; line numbers would go stale.

| # | Stage | Where | For `RemoveCounters` |
|---|---|---|---|
| 1 | Syntax tree | [`ast.rs`](../../crates/antikythera-dsl/src/ast.rs), `enum Effect` | `kind`, `count`, `to`. `RemoveAllWorded` is the same effect in other words |
| 2 | Parser | [`parse.rs`](../../crates/antikythera-dsl/src/parse.rs), `verb_first`, which calls `remove_counters` in [`parse/counters.rs`](../../crates/antikythera-dsl/src/parse/counters.rs) | `verb_first` picks the verb `remove`, after `remove ... from combat`. `remove_counters` reads the rest, after the longer forms that begin the same way (`remove up to ...`) |
| 3 | Formatter | [`format.rs`](../../crates/antikythera-dsl/src/format.rs), `effect`, which calls `counter_effect` in [`format/counters.rs`](../../crates/antikythera-dsl/src/format/counters.rs) | Writes what the parser reads |
| 4 | Oracle text | [`render.rs`](../../crates/antikythera-dsl/src/render.rs), `clause_inner`, which calls `clause` in [`render/counters.rs`](../../crates/antikythera-dsl/src/render/counters.rs) | "remove two time counters from ..." |
| 5 | Engine definition | [`card.rs`](../../crates/antikythera-core/src/card.rs), `enum Effect` | The same three fields; `REMOVE_ALL` stands for "all" |
| 6 | Compiler | [`compile.rs`](../../crates/antikythera-dsl/src/compile.rs), `effect_match`, which calls `counter_effect` in [`compile/counters.rs`](../../crates/antikythera-dsl/src/compile/counters.rs) | Copies the fields and resolves the recipient. `RemoveAllWorded` compiles to it too |
| 7 | Dispatch | [`casting.rs`](../../crates/antikythera-core/src/engine/casting.rs), `apply_effect_now` | One line calling the handler |
| 8 | Handler | [`effects/counters.rs`](../../crates/antikythera-core/src/engine/casting/resolution/effects/counters.rs), `remove_counters_effect` | See below |
| 9 | Scenarios | [`remove-counters.scn`](../../scenarios/m5/remove-counters.scn) | One for each branch of the handler |
| 10 | Language docs | [`SYNTAX.md`](../../crates/antikythera-dsl/SYNTAX.md), "Effects" | The new form, with a card that uses it |

## The handler

`remove_counters_effect` decides what to remove from where. The removal itself, and the events it emits, are in `remove_counters` ([`objects.rs`](../../crates/antikythera-core/src/engine/objects.rs)) and `remove_exiled_counters` (`casting.rs`), which other code uses too. Put rules about counters there, and rules about this instruction in the handler. A new effect's handler goes in the module of its family; [Casting and resolution](../architecture/casting-and-resolution.md#effect-families) lists them.

Its signature is the context, then the effect's fields:

```rust
pub(in crate::engine::casting) fn remove_counters_effect(&mut self, ctx: &mut EffectCtx, kind: CounterKind, count: Num, to: Recipient)
```

`ctx` is the [resolution context](../architecture/casting-and-resolution.md#the-resolution-context): the source, the controller, the targets, and what earlier instructions did. Take `&EffectCtx` if the handler only reads it, and `&mut EffectCtx` if, like this one, it reports something. If several families need a piece of resolution state that isn't there, add a field to `EffectCtx` and its default to `EffectCtx::new`; no handler's signature changes.

What it must keep true:

- **Report what happened.** `ctx.did` says whether any counter came off, for "if you do" (CR 608.2c). For "remove all", `ctx.x` is how many, and so is `ctx.trigger_amount` outside a triggered ability.
- **Not only the battlefield.** A suspended card is in exile (CR 702.62b), and so may the ability's own source be.
- **The controller chooses** each counter when no kind is named (CR 122.8), so this can stop to ask. The handler then runs again from the start with the answer.

## What the compiler won't remind you of

Adding a variant to both `Effect` enums breaks the build in exactly four places: stages 3, 4, 6 and 7. Everything else compiles without it and goes wrong quietly.

Where a stage sends a family to its own module, the build breaks at the list of the family's effects in the stage's main file. An effect added to that list also needs its arm in the module: without one the build passes and the first card to use the effect panics with "not a counter effect".

| Place | Needed when | If missed |
|---|---|---|
| `verb_first` (`parse.rs`) | Always. The order of its arms is the grammar's precedence, so the arm goes there even when the production is in a family's module such as `parse/counters.rs` | No card can use the effect |
| `Effect::asks` (`card.rs`) | It can ask a player something | Debug assertion: "mid-event decision without a snapshot". `RemoveCounters` is listed for two kinds: `Any`, where the player chooses, and `Time`, where the last one off offers a cast |
| `Effect::names_granter` (`card.rs`) | It can act on the permanent that granted the ability | The reference to the granting permanent isn't recognized |
| `walk` (`card.rs`) | It contains other effects | Every check that uses `with_nested` misses what is inside |
| `nums_of` (`render.rs`) | It has an amount that can be X or a count | "where X is ..." is left out of the Oracle text; the gate catches it |
| `clause_of` (`render.rs`) | Neighbouring wording depends on it | Wrong Oracle text; the gate catches it |
| "You may" check (`you_may_effect` in [`effects/optional.rs`](../../crates/antikythera-core/src/engine/casting/resolution/effects/optional.rs)) | It can be impossible to do | The player is offered something that can't be done |
| `score_target` ([`greedy.rs`](../../crates/antikythera-agents/src/greedy.rs)) | It helps or harms its target | The greedy agent picks poor targets |
| Special cases in `replace.rs` | It can follow "prevent that damage" | Follow-ups count wrongly. `RemoveCounters` has two such cases |

`RemoveCounters` needs no flag of its own. If an effect does need one, `cargo test -p antikythera-core --test tables` checks that its bit is free.

## Checking it

Run these one at a time; two cargo builds at once can exhaust the machine's memory.

```
cargo build --profile iter -p antikythera-cli -p antikythera-cards
target/iter/aky-cards gate "Fury Charm"
target/iter/aky scenario scenarios/m5/remove-counters.scn
target/iter/aky scenario $(target/iter/aky-cards mechanics Effect::RemoveCounters --files --scenarios scenarios)
target/iter/aky scenario scenarios
cargo test -p antikythera-core -p antikythera-dsl
cargo clippy --workspace --all-targets -- -D warnings
```

| Check | What it proves here |
|---|---|
| Gate on a card | Stages 1, 2 and 4 agree with the printed text |
| `corpus.rs` in `antikythera-dsl` | Stages 2 and 3 are inverses, and stage 6 gives the same result for both |
| The focused scenarios | Stages 6, 7 and 8, branch by branch |
| The whole corpus | Nothing else changed |

A passing scenario only helps if it can fail. Break each branch of the handler once and check that its scenario notices. For `RemoveCounters`, 10 of 11 such breaks were caught. The other changes `ctx.did` after removing a counter from a card in exile, which no current card reads.

## Baseline for Phase 3

The roadmap's Phase 3 aims to reduce this work. As of 2026-12-23, an effect like `RemoveCounters` takes:

| | Count |
|---|---|
| Files edited by hand, without scenarios and docs | 7: `ast.rs`, `parse.rs`, `format.rs`, `render.rs`, `compile.rs`, `card.rs`, `casting.rs`, plus the handler's module |
| Edits the compiler forces | 4 |
| Edits it doesn't mention | The two enum variants, the parser, the handler, and up to 8 of the places above |
| Stages that only copy the same three fields | 1: the compiler |
| Flags | 0 |
| Checks for a missed nested effect | None |
