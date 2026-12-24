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
| 6a | Facts | [`card/analysis.rs`](../../crates/antikythera-core/src/card/analysis.rs), `Effect::facts` | In the arm of its own: it asks for the kinds `Any` and `Time`, and names the granter when its recipient is `Granter` |
| 7 | Dispatch | [`casting.rs`](../../crates/antikythera-core/src/engine/casting.rs), `apply_effect_now` | One line calling the handler |
| 8 | Handler | [`effects/counters.rs`](../../crates/antikythera-core/src/engine/casting/resolution/effects/counters.rs), `remove_counters_effect` | See below |
| 9 | Scenarios | [`remove-counters.scn`](../../scenarios/m5/remove-counters.scn) | One for each branch of the handler |
| 10 | Language docs | [`SYNTAX.md`](../../crates/antikythera-dsl/SYNTAX.md), "Effects" | The new form, with a card that uses it |

## The handler

`remove_counters_effect` decides what to remove from where. The removal itself, and the events it emits, are in `remove_counters` ([`objects.rs`](../../crates/antikythera-core/src/engine/objects.rs)) and `remove_exiled_counters` (`casting.rs`), which other code uses too. Put rules about counters there, and rules about this instruction in the handler. A new effect's handler goes in the module of its family; [Casting and resolution](../architecture/casting-and-resolution.md#effect-families) lists them.

Don't confuse it with other effects that take counters off, which have handlers of their own in the same file: `RemoveCounterChosen` ("remove a counter", "remove up to three counters") and `RemoveAllCounters` ("remove all counters").

Its signature is the context, then the effect's fields:

```rust
pub(in crate::engine::casting) fn remove_counters_effect(&mut self, ctx: &mut EffectCtx, kind: CounterKind, count: Num, to: Recipient)
```

`ctx` is the [resolution context](../architecture/casting-and-resolution.md#the-resolution-context): the source, the controller, the targets, and what earlier instructions did. Take `&EffectCtx` if the handler only reads it, and `&mut EffectCtx` if, like this one, it reports something. If several families need a piece of resolution state that isn't there, add a field to `EffectCtx` and its default to `EffectCtx::new`; no handler's signature changes.

### Invariants

When the handler is called:

- **The recipients aren't worked out yet.** It asks `recipients`, which leaves out a target that has become illegal. Having no recipient is normal: nothing comes off.
- **`REMOVE_ALL` comes with a kind.** The parser refuses `remove all counters from ...` as this effect; that is `RemoveAllCounters`.
- **There is a snapshot if it might ask.** `Effect::facts` gives `ASKS` for the kind `Any`.

What it does:

- **It takes no more than is there.** Asked for two with one there, it removes one.
- **It looks beyond the battlefield.** It also acts on a suspended card, which is in exile (CR 702.62b), and on the ability's own source if that is in exile. Any other recipient is skipped.
- **The controller chooses** each counter when no kind is named (CR 608.2d), in `remove_counters_chosen`. It asks only when there is more than one kind to choose from. On a card in exile, no kind named means time counters, and nothing is asked.
- **It can run more than once.** A question replays the whole action, so the handler may depend only on the state and the answers.

What it leaves for the next instruction:

| Field | Value |
|---|---|
| `ctx.did` | Whether any counter came off any recipient, for "if you do" (CR 608.2c). Always set |
| `ctx.x` | For "remove all" only: how many came off permanents. Counters taken from a card in exile aren't added in |
| `ctx.trigger_amount` | For "remove all" only: the same number, for "that much", but only if no trigger has set `trigger_obj`, `trigger_player` or `trigger_amount` |

Replacement effects and events:

- **Removing counters can't be replaced.** Putting them on goes through `propose` (`Proposed::AddCounters`); taking them off has no such event.
- **`remove_counters` emits `Event::CountersRemoved`** with the object, the kind and the number, and marks the cache with `cbump`. Counters the player chooses one at a time are one event each.
- **`remove_exiled_counters` emits it only if** a card in the game has an ability that works from exile (`exile_works_cards`).
- **The last counter can matter.** The last defense counter off a Siege queues its trigger (CR 310.12b), and the last time counter off a card exiled with suspend queues the one that lets its owner cast it (CR 702.62a). Both are in the shared functions, not the handler.

A change here can break:

- "If you do", "when you do" and "that much" text after the instruction, which reads the fields above.
- "Prevent that damage and remove a counter": `replace.rs` runs the effect itself, sets `ctx.did` again from its own count, and treats a single removal of a fixed number as one rider for damage dealt at once.
- "You may remove ...": `you_may_effect` decides whether it is possible with a test of its own, which must agree with the handler.
- Costs, loyalty, damage to planeswalkers and battles, and shield and stun counters, if the change is to `remove_counters` and not to the handler.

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

Adding an entry to the table and a variant to the engine's `Effect` breaks the build until the formatter (3), the Oracle text (4), the facts (6a) and the dispatch (7) have it, and for a `by_hand` entry the compiler (6) too. For a `same` entry the build also breaks if the two sides' fields differ. No stage has a list of the family to keep in step, and none can panic on an effect it has no arm for: each matches `CounterEffect` without a catch-all.

An effect outside a family is a variant of `ast.rs`'s `enum Effect`, written out in `format.rs`, `render.rs` and `compile.rs`: the build breaks in those three, the facts and the dispatch.

`Effect::facts` names every effect and has no catch-all, so the build stops there until the new one is put in a group. The groups are the questions the engine asks about every effect ahead of a game: can it ask a player something, does it add mana, does it name the granting permanent or its trigger's batch, may it put an unknown permanent onto the battlefield. "Nothing here" is one of the groups, and choosing it is a decision. [Static analysis](../architecture/static-analysis.md) says what each answer turns on.

Everything else compiles without it and goes wrong quietly.

| Place | Needed when | If missed |
|---|---|---|
| `verb_first` (`parse.rs`) | Always. The order of its arms is the grammar's precedence, so the arm goes there even when the production is in a family's module such as `parse/counters.rs` | No card can use the effect |
| The right group in `Effect::facts` | Always. The build only checks that the effect is in some group | Under "nothing here" when it can ask: debug assertion "mid-event decision without a snapshot". Only debug builds have it, so `target/iter` won't show it. `RemoveCounters` asks for two kinds: `Any`, where the player chooses, and `Time`, where the last one off lets the owner cast the card. A way to add mana under "nothing here" fails `static_analysis.rs`, which goes by the name: call it `AddMana...`; one that names the granter there doesn't compile its card |
| `mana_made_into` and `effect_kinds` ([`ability_mana.rs`](../../crates/antikythera-core/src/engine/ability_mana.rs)) | It adds mana | Payment won't activate the ability itself, and "any type a land could produce" leaves its mana out |
| `Effect::held` ([`card/nested.rs`](../../crates/antikythera-core/src/card/nested.rs)) | It contains other effects | `cargo test -p antikythera-dsl --test nested_effects` fails: it compares `held` with the type's structure for every variant. Until it is fixed, every check that uses `with_nested` or `all_effects` misses what is inside |
| `nums_of` (`render.rs`) | It has an amount that can be X or a count | "where X is ..." is left out of the Oracle text; the gate catches it |
| `clause_of` (`render.rs`) | Neighbouring wording depends on it | Wrong Oracle text; the gate catches it |
| "You may" check (`you_may_effect` in [`effects/optional.rs`](../../crates/antikythera-core/src/engine/casting/resolution/effects/optional.rs)) | It can be impossible to do | The player is offered something that can't be done |
| `score_target` ([`greedy.rs`](../../crates/antikythera-agents/src/greedy.rs)) | It helps or harms its target | The greedy agent picks poor targets |
| Special cases in `replace.rs` | It can follow "prevent that damage" | Follow-ups count wrongly. `RemoveCounters` has two such cases |

`RemoveCounters` needs no flag of its own. If an effect does need one, [Static analysis](../architecture/static-analysis.md#adding-to-it) says where it goes: `cargo test -p antikythera-core --test tables` checks that its bit is free, and `static_analysis.rs` that what the pool stored is what `card/analysis.rs` gives.

## Checking it

Run these one at a time; two cargo builds at once can exhaust the machine's memory ([limits](testing.md#on-a-shared-machine)). The gate needs the Scryfall snapshot ([setup](adding-a-card.md#setup)).

```
cargo build --profile iter -p antikythera-cli -p antikythera-cards
target/iter/aky-cards check --diff "Fury Charm"
target/iter/aky-cards gate
target/iter/aky scenario scenarios/m5/remove-counters.scn
target/iter/aky scenario $(target/iter/aky-cards mechanics CounterEffect::RemoveCounters CounterEffect::RemoveAllWorded --files --scenarios scenarios)
target/iter/aky scenario scenarios
cargo test -p antikythera-core -p antikythera-dsl
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all --check
```

| Check | What it proves here |
|---|---|
| `check` on a card, then the gate on all of them | Stages 1, 2 and 4 agree with the printed text |
| `corpus.rs` in `antikythera-dsl` | Stages 2 and 3 are inverses, and stage 6 gives the same result for both |
| `nested_effects.rs` in `antikythera-dsl` | Every effect inside another is reached by `Effect::visit` |
| `static_analysis.rs` in `antikythera-dsl` | The flags stored for every card are the ones `card/analysis.rs` gives, and a reference to a granter or a batch is known wherever it sits |
| The focused scenarios | Stages 6, 7 and 8, branch by branch |
| The scenarios `mechanics` finds | The cards that use the effect still work. It looks up variants of the syntax tree, so name every form that compiles to the effect |
| The whole corpus | Nothing else changed |

If the handler can ask a question, run its scenarios with a debug build too. Only a debug build checks that `Effect::facts` says so:

```
cargo build -p antikythera-cli
target/debug/aky scenario scenarios/m5/remove-counters.scn
```

For a change to the engine, [fuzz](testing.md#fuzzing) as well.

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
| 6a. Facts | A line in `Effect::asks`, and one in `names_granter`, `names_batch` or `adds_mana`, each only if it applied; nothing reminded you | A place in `Effect::facts`, always: the build stops until it has one |
| 7. Dispatch | A line in `casting.rs` | The same |
| 8. Handler | A function in the handler's module | The same |

| | Before | Now |
|---|---|---|
| Independent edits, stages 1 to 8 | 12, and up to 4 more in the per-effect lists in `card.rs` | 9, or 10 for a `by_hand` effect. One more than before the facts were gathered: an effect with nothing to say now says so |
| Files edited by hand, without scenarios and docs | 11: `ast.rs`, `parse.rs`, `format.rs`, `render.rs`, `compile.rs`, `card.rs`, `casting.rs`, and the family's module under each of the four stages, plus the handler's module. The baseline recorded 7: it left out the four family modules | 8: `ast/counters.rs`, `parse.rs`, `parse/counters.rs`, `format/counters.rs`, `render/counters.rs`, `card.rs`, `card/analysis.rs`, `casting.rs`, plus the handler's module |
| Hand-kept lists of the family's members | 3, each sending to a module that panicked for a member without an arm | 0 |
| Edits the compiler forces | 4 | 5: the formatter, the Oracle text, the engine's variant (the table names it), the facts and the dispatch. 6 for a `by_hand` effect |
| Edits it doesn't mention | The two enum variants, the parser, the handler, and up to 8 of the places above | The table entry, the parser, the handler, and up to 7 of the places above. The four per-effect lists (`asks`, `adds_mana`, `names_granter`, `names_batch`) are now one place the build does mention; which group is right it still can't say |
| Stages that only copy the same fields | 1: the compiler | 0 |
| Flags | 0 | 0 |
| Lists with a default for an effect nobody added | 5 in `card.rs`: `asks`, `adds_mana`, `names_granter`, `names_batch`, and the one in `CardPool::register` for what may enter | 0 for those five. `effect_kinds`, `mana_made_into` and `rest_ok` in `ability_mana.rs` still have one |
| Places a pool-wide or per-card flag is worked out | `CardPool::add` (two stretches), `register`, `DefFlags::of`, `add_room_doors`, and the compiler for one flag | `card/analysis.rs`, with `add_room_doors` and the compiler's one flag as recorded exceptions; `CardPool::audit` and a test compare the stored flags with it |
| Checks for a missed nested effect | None | `nested_effects.rs`, for every variant |

What didn't change: the parser, the formatter, the Oracle text, the handler and the scenarios are each still written once by hand, and the engine's `Effect` variant is still a second definition of the fields. The table only checks that second definition against the first.
