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
| 1 | Syntax tree | [`ast/counters.rs`](../../crates/antikythera-dsl/src/ast/counters.rs), the `counter_effects!` table | `kind`, `count`, `to`, each with how the compiler carries it over. `RemoveAllWorded` is the same effect in other words |
| 2 | Parser | [`parse.rs`](../../crates/antikythera-dsl/src/parse.rs), `verb_first`, which calls `remove_counters` in [`parse/counters.rs`](../../crates/antikythera-dsl/src/parse/counters.rs) | `verb_first` picks the verb `remove`, after `remove ... from combat`. `remove_counters` reads the rest, after the longer forms that begin the same way (`remove up to ...`) |
| 3 | Formatter | `counter_effect` in [`format/counters.rs`](../../crates/antikythera-dsl/src/format/counters.rs) | Writes what the parser reads |
| 4 | Oracle text | `clause` in [`render/counters.rs`](../../crates/antikythera-dsl/src/render/counters.rs) | "remove two time counters from ..." |
| 5 | Engine definition | [`card.rs`](../../crates/antikythera-core/src/card.rs), `enum Effect` | The same three fields; `REMOVE_ALL` stands for "all" |
| 6 | Compiler | Nothing to write: `CounterEffect::lower`, which the table generates | Copies the fields and resolves the recipient. `RemoveAllWorded` is lowered by hand in [`compile/counters.rs`](../../crates/antikythera-dsl/src/compile/counters.rs), to the same engine effect |
| 7 | Dispatch | [`casting.rs`](../../crates/antikythera-core/src/engine/casting.rs), `apply_effect_now` | One line calling the handler |
| 8 | Handler | [`effects/counters.rs`](../../crates/antikythera-core/src/engine/casting/resolution/effects/counters.rs), `remove_counters_effect` | See below |
| 9 | Scenarios | [`remove-counters.scn`](../../scenarios/m5/remove-counters.scn) | One for each branch of the handler |
| 10 | Language docs | [`SYNTAX.md`](../../crates/antikythera-dsl/SYNTAX.md), "Effects" | The new form, with a card that uses it |

## The handler

`remove_counters_effect` decides what to remove from where. The removal itself, and the events it emits, are in `remove_counters` ([`objects.rs`](../../crates/antikythera-core/src/engine/objects.rs)) and `remove_exiled_counters` (`casting.rs`), which other code uses too. Put rules about counters there, and rules about this instruction in the handler.

What it must keep true:

- **Report what happened.** `ctx.did` says whether any counter came off, for "if you do" (CR 608.2c). For "remove all", `ctx.x` is how many, and so is `ctx.trigger_amount` outside a triggered ability.
- **Not only the battlefield.** A suspended card is in exile (CR 702.62b), and so may the ability's own source be.
- **The controller chooses** each counter when no kind is named (CR 122.8), so this can stop to ask. The handler then runs again from the start with the answer.

## The counter family's table

The syntax tree holds a counter effect as `Effect::Counters(CounterEffect)`. `CounterEffect` is written by the `counter_effects!` table in `ast/counters.rs`, which is the only list of the family's members. An entry there is the effect's fields, under one of two headings:

| Heading | For | What the table generates | What you write |
|---|---|---|---|
| `same` | An effect the engine has under the same name with the same fields | The syntax tree's variant, and the engine effect built field for field | A word for each field: `copy`, `clone`, `recipient`, `filter`, or `wording` for a field that only chooses printed words |
| `by_hand` | An effect that becomes something else in the engine: several effects, another effect, a choice first | The syntax tree's variant, and a `ByHand` variant with the fields borrowed | An arm in `compile/counters.rs` |

`RemoveCounters` is under `same`:

```
RemoveCounters {
    kind: CounterKind = copy,
    count: Num = copy,
    to: Recipient = recipient,
}
```

The parser, the formatter and the Oracle wording are still written by hand. A production reads words in an order that is the grammar's precedence, the formatter has to write exactly what that production reads, and the Oracle text has an exception for most effects. None of the three is the definition said again, so the table doesn't try to generate them.

## What the compiler won't remind you of

Adding an entry to the table and a variant to the engine's `Effect` breaks the build until the formatter (3), the Oracle text (4) and the dispatch (7) have it, and for a `by_hand` entry the compiler (6) too. For a `same` entry the build also breaks if the two sides' fields differ. No stage has a list of the family to keep in step, and none can panic on an effect it has no arm for: each matches `CounterEffect` without a catch-all.

An effect outside a family is a variant of `ast.rs`'s `enum Effect`, written out in `format.rs`, `render.rs` and `compile.rs`: the build breaks in those three and the dispatch.

Everything else compiles without it and goes wrong quietly.

| Place | Needed when | If missed |
|---|---|---|
| `verb_first` (`parse.rs`) | Always. The order of its arms is the grammar's precedence, so the arm goes there even when the production is in a family's module such as `parse/counters.rs` | No card can use the effect |
| `Effect::asks` (`card.rs`) | It can ask a player something | Debug assertion: "mid-event decision without a snapshot". `RemoveCounters` is listed for two kinds: `Any`, where the player chooses, and `Time`, where the last one off offers a cast |
| `Effect::names_granter` (`card.rs`) | It can act on the permanent that granted the ability | The reference to the granting permanent isn't recognized |
| `Effect::held` ([`card/nested.rs`](../../crates/antikythera-core/src/card/nested.rs)) | It contains other effects | `cargo test -p antikythera-dsl --test nested_effects` fails: it compares `held` with the type's structure for every variant. Until it is fixed, every check that uses `with_nested` or `all_effects` misses what is inside |
| `nums_of` (`render.rs`) | It has an amount that can be X or a count | "where X is ..." is left out of the Oracle text; the gate catches it |
| `clause_of` (`render.rs`) | Neighbouring wording depends on it | Wrong Oracle text; the gate catches it |
| "You may" check (`Effect::YouMay` in `casting.rs`) | It can be impossible to do | The player is offered something that can't be done |
| `score_target` ([`greedy.rs`](../../crates/antikythera-agents/src/greedy.rs)) | It helps or harms its target | The greedy agent picks poor targets |
| Special cases in `replace.rs` | It can follow "prevent that damage" | Follow-ups count wrongly. `RemoveCounters` has two such cases |

`RemoveCounters` needs no flag of its own. If an effect does need one, `cargo test -p antikythera-core --test tables` checks that its bit is free.

## Checking it

Run these one at a time; two cargo builds at once can exhaust the machine's memory.

```
cargo build --profile iter -p antikythera-cli -p antikythera-cards
target/iter/aky-cards gate "Fury Charm"
target/iter/aky scenario scenarios/m5/remove-counters.scn
target/iter/aky scenario $(target/iter/aky-cards mechanics CounterEffect::RemoveCounters --files --scenarios scenarios)
target/iter/aky scenario scenarios
cargo test -p antikythera-core -p antikythera-dsl
cargo clippy --workspace --all-targets -- -D warnings
```

| Check | What it proves here |
|---|---|
| Gate on a card | Stages 1, 2 and 4 agree with the printed text |
| `corpus.rs` in `antikythera-dsl` | Stages 2 and 3 are inverses, and stage 6 gives the same result for both |
| `nested_effects.rs` in `antikythera-dsl` | Every effect inside another is reached by `Effect::visit` |
| The focused scenarios | Stages 6, 7 and 8, branch by branch |
| The whole corpus | Nothing else changed |

A passing scenario only helps if it can fail. Break each branch of the handler once and check that its scenario notices. For `RemoveCounters`, 10 of 11 such breaks were caught. The other changes `ctx.did` after removing a counter from a card in exile, which no current card reads.

## The manual edits

Phase 3 of the roadmap set out to reduce this work. The first column is the baseline recorded on 2026-12-23, before it; the second is what an effect like `RemoveCounters` takes now (2026-12-24).

| Stage | Before | Now |
|---|---|---|
| 1. Syntax tree | A variant in `ast.rs` | An entry in the table in `ast/counters.rs` |
| 2. Parser | An arm in `verb_first` (`parse.rs`) and a production in `parse/counters.rs` | The same two |
| 3. Formatter | A line in the family's list in `format.rs` and an arm in `format/counters.rs` | The arm |
| 4. Oracle text | A line in the family's list in `render.rs` and an arm in `render/counters.rs` | The arm |
| 5. Engine definition | A variant in `card.rs` | The same |
| 6. Compiler | A line in the family's list in `compile.rs` and an arm in `compile/counters.rs` copying each field | Nothing: a word beside each field in the table. An arm in `compile/counters.rs` only for a `by_hand` effect |
| 7. Dispatch | A line in `casting.rs` | The same |
| 8. Handler | A function in the handler's module | The same |

| | Before | Now |
|---|---|---|
| Independent edits, stages 1 to 8 | 12 | 8, or 9 for a `by_hand` effect |
| Files edited by hand, without scenarios and docs | 11: `ast.rs`, `parse.rs`, `format.rs`, `render.rs`, `compile.rs`, `card.rs`, `casting.rs`, and the family's module under each of the four stages, plus the handler's module. The baseline recorded 7: it left out the four family modules | 7: `ast/counters.rs`, `parse.rs`, `parse/counters.rs`, `format/counters.rs`, `render/counters.rs`, `card.rs`, `casting.rs`, plus the handler's module |
| Hand-kept lists of the family's members | 3, each sending to a module that panicked for a member without an arm | 0 |
| Edits the compiler forces | 4 | 4: the formatter, the Oracle text, the engine's variant (the table names it) and the dispatch. 5 for a `by_hand` effect |
| Edits it doesn't mention | The two enum variants, the parser, the handler, and up to 8 of the places above | The table entry, the parser, the handler, and up to 7 of the places above |
| Stages that only copy the same fields | 1: the compiler | 0 |
| Flags | 0 | 0 |
| Checks for a missed nested effect | None | `nested_effects.rs`, for every variant |

What didn't change: the parser, the formatter, the Oracle text, the handler and the scenarios are each still written once by hand, and the engine's `Effect` variant is still a second definition of the fields. The table only checks that second definition against the first.
