# The card compiler

How a card file becomes something the engine can play, and how it is checked against the printed card. The language is described in [`SYNTAX.md`](../../crates/antikythera-dsl/SYNTAX.md); the compiler is the crate [`antikythera-dsl`](../../crates/antikythera-dsl/src/lib.rs).

```
card "Lightning Bolt" {
  oracle_id 4457ed35-7c10-48c8-9776-456485fdf070
  cost {R}
  type Instant
  spell: deal 3 damage to any target
}
```

The file has no Oracle text. `render` writes that from the statements, as "Lightning Bolt deals 3 damage to any target.", and the gate compares it with Scryfall's.

## Stages

| Stage | File | Takes | Gives |
|---|---|---|---|
| Lex | [`lex.rs`](../../crates/antikythera-dsl/src/lex.rs) | Text | Tokens. A statement ends with its line |
| Parse | [`parse.rs`](../../crates/antikythera-dsl/src/parse.rs), `parse` | Tokens | `ast::Card`s, or a `ParseError` with its line |
| Compile | [`compile.rs`](../../crates/antikythera-dsl/src/compile.rs), `compile_all` | Every card's tree | `CardDef`s in a `CardPool` |
| Format | [`format.rs`](../../crates/antikythera-dsl/src/format.rs), `format` | A tree | Card file text |
| Render | [`render.rs`](../../crates/antikythera-dsl/src/render.rs), `oracle_text` | A tree | Oracle text |

Each of these files is one large module. A family of effects that has been split out is in a module of the same name under each stage, so it can be followed from one to the next:

| Family | Parse | Compile | Format | Render |
|---|---|---|---|---|
| Counters | [`parse/counters.rs`](../../crates/antikythera-dsl/src/parse/counters.rs) | [`compile/counters.rs`](../../crates/antikythera-dsl/src/compile/counters.rs) | [`format/counters.rs`](../../crates/antikythera-dsl/src/format/counters.rs) | [`render/counters.rs`](../../crates/antikythera-dsl/src/render/counters.rs) |

The counter family is also defined in one place, [`ast/counters.rs`](../../crates/antikythera-dsl/src/ast/counters.rs). A table there lists each effect's fields and how the compiler carries each over. A macro writes the syntax tree's `CounterEffect` from it, and the engine effect for every member the engine has under the same name with the same fields. `compile/counters.rs` holds only the members that become something else. The parser, the formatter and the Oracle text are written by hand, and each matches `CounterEffect` without a catch-all, so a new member stops the build until they have it.

The parser's order of alternatives stays in `parse.rs` (`verb_first`, `clause`): an arm there checks the words and calls the family's production. Wording shared by every effect, such as number words, plurals and the names of counters, stays in `render.rs`.

Only compiling leads to the engine. Formatting and rendering work from the tree, so a mistake in the compiler shows up in neither. Scenarios have to catch that.

### Two kinds of definition

| | `ast` (this crate) | `card` ([`antikythera-core`](../../crates/antikythera-core/src/card.rs)) |
|---|---|---|
| Says | What the card says | What the engine does |
| Refers to tokens and types by | Name | Id in the pool |
| Keeps wording and sentences | Yes, to print them | No |

The dependency goes one way: the compiler knows the engine's types, and the engine doesn't know the compiler.

### Compiling

- **Order.** `compile_order` puts tokens before the cards that create them, then emblems, then cards. A name that isn't defined is an error.
- **Faces.** Each face of a multi-face card is a definition of its own, added before the card.
- **Keywords.** The engine implements most keywords itself. The rest are expanded from text in the card language (`KEYWORD_EXPANSIONS`).
- **Refusals.** Statements that parse but mean nothing are errors, not ignored. Tests such as [`refusals16.rs`](../../crates/antikythera-dsl/tests/refusals16.rs) hold these.
- **Whole-tree checks.** A check that asks whether a tree mentions something anywhere (a `Granter`, a second target) uses the visitor in [`walk.rs`](../../crates/antikythera-dsl/src/walk.rs), which reads the tree's structure. Don't search a tree's debug print.
- **Effects inside effects.** A check of every effect of a compiled ability uses `AbilityDef::all_effects` or `Effect::with_nested`, both built on `Effect::held` in [`card/nested.rs`](../../crates/antikythera-core/src/card/nested.rs), the one list of which engine effects hold others. Don't match on effects to find the ones inside them. [`tests/nested_effects.rs`](../../crates/antikythera-dsl/tests/nested_effects.rs) checks that list against the types' structure.
- **Flags.** `CardPool` stores each filter, condition and ability once, and works out facts the engine asks for often, such as whether an ability can ask a question. [Static analysis](static-analysis.md) lists them. Set a pool-wide flag in `CardPool::caps_of`, not from the compiler: `CardPool::audit` works the flags out again from the finished pool and a test compares.

## Loading

[`build.rs`](../../crates/antikythera-dsl/build.rs) puts every file in `cards/` into the binary. `builtin_pool` parses and compiles them all when a program starts. That takes about 0.9 s when eight or more cores are free, 1.6 s on one, and 540 to 570 MB at its peak ([how it was measured](../history/performance-log.md)).

| Step | On one core | Shared among cores |
|---|---|---|
| Parse every file | 0.55 s | Yes. No file depends on another |
| Print each card's Oracle text | 0.3 s | Yes, ahead of compiling it |
| Compile | 0.6 s | No. Each definition, ability and filter is numbered as it is added to the pool |
| Free the syntax tree and the pool | 0.07 s | No |

A fifth of the time on one core is the kernel's, handing out half a gigabyte a page at a time.

[`cores.rs`](../../crates/antikythera-dsl/src/cores.rs) shares the first two among up to eight threads and gives the results in the cards' order, so the pool is the same however many there were. A process held to one core (`taskset -c 3`, as the benchmark suite's `load` is) does everything in turn.

What keeps it at that:

- **Phrases.** The printer puts each ability's text through long chains of checks for a phrase. Write them with [`text::Text`](../../crates/antikythera-dsl/src/text.rs) (`has`, `at`, `cut`, `sub`), not `contains`, `find`, `split_once` or `replace`: with a phrase to look for, each of those first builds a searcher, and that set-up was a seventh of the load.
- **Printing once.** `render::remember` keeps each of a card's ability texts while the card is compiled, and starts from what another thread printed (`print_ahead`). Both rely on `ability_text` and `oracle_text` depending on nothing but the card, the ability and the other definitions.
- **Size.** A `Card` is about 1 KB because the parts few cards have (extra and alternative costs, casting conditions) are boxed. Box a large new field that most cards leave empty. An `Ability` is still 2.3 KB and an `Effect` 1.4 KB, much of it filters (640 bytes each) held inline.

`aky-cards pool-digest` hashes the compiled pool, to show that a change here leaves every definition alone ([Testing](../development/testing.md#the-pool-digest)).

`MTG_CARDS_DIR=drafts:cards` reads directories at run time instead, so card changes need no rebuild. The first directory with a card wins. A file that fails to parse or compile is skipped with a message.

A card's file is `cards/<first character>/<name>.card`, with the name in lower case and anything but letters and digits turned into `-`. Tokens are in `cards/tokens/`.

## The Oracle gate

`aky-cards gate` ([`gate.rs`](../../crates/antikythera-cards/src/gate.rs)) renders each card and compares it with the Scryfall snapshot. Reminder text and the layout of keyword lines are ignored; everything else must match, including cost, types, power and toughness.

| Result | Meaning |
|---|---|
| Match | Same text |
| Allowed | Differs, and the file says why with `oracle_mismatch` |
| Mismatch, header mismatch | Differs |
| Compile error | Doesn't compile |
| Skipped | A token or emblem, or has no `oracle_id` |
| Not in snapshot | The snapshot has no such card |

## What must stay true

- `parse(format(card))` compiles to the same definition as `card`. [`tests/corpus.rs`](../../crates/antikythera-dsl/tests/corpus.rs) checks every card.
- A form the engine can't carry out must not compile.
- Two wordings of one effect are two `ast` forms and one engine effect.

To add to the language, see [Adding a mechanic](../development/adding-a-mechanic.md). To add a card, see [Adding a card](../development/adding-a-card.md).
