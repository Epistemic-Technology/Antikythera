# Adding a card

For a card whose rules the engine already has. If it needs something new, see [Adding a mechanic](adding-a-mechanic.md). How card files work is in [The card compiler](../architecture/card-compiler.md).

A card is finished when the gate says it matches its Oracle text and its scenarios pass. The gate shows that the file *says* the right thing. Only scenarios show that the engine *does* it.

## Setup

```
cargo build --profile iter -p antikythera-cli -p antikythera-cards
target/iter/aky-cards ingest --locked
```

The second downloads the Scryfall snapshot, which the gate needs. It is only needed once, until `data/sources.lock` changes.

Cards are built into the binaries. To avoid rebuilding for every edit, have them read the directory:

```
export MTG_CARDS_DIR=cards
```

## Steps

**1. Try the templates.** They write simple cards without help:

```
target/iter/aky-cards author --verbose "Card Name"
```

This prints the file, or why the templates can't write it. Add `--write` to save it.

**2. Otherwise, get a starting point.**

```
target/iter/aky-cards model-author --prompt-only "Card Name"
```

This prints the exact header lines, the Oracle text, the rulings, and similar cards already written. It doesn't call a model.

**3. Write the file** as `cards/<first character>/<name>.card`, such as [`cards/l/lightning-bolt.card`](../../cards/l/lightning-bolt.card). The language is in [`SYNTAX.md`](../../crates/antikythera-dsl/SYNTAX.md). Searching `cards/` for a card with similar text is often quicker.

If the card makes a token that isn't in `cards/tokens/`, add the token there too.

**4. Run the gate** until it matches:

```
target/iter/aky-cards gate --diff "Card Name"
```

It shows your card's text beside the real one. Don't use `oracle_mismatch` to get past a difference you can't fix: a card that doesn't match isn't finished.

**5. Write scenarios** in `scenarios/agents/<name>.scn`, using the [scenario language](../../crates/antikythera-scenario/SYNTAX.md). One to three is usual: the main ability, any condition or restriction (with an `illegal` line), and a ruling that could go wrong.

```
target/iter/aky scenario -v scenarios/agents/card-name.scn
```

`-v` prints the events of a scenario that fails.

**6. Run the checks** before committing. Unset `MTG_CARDS_DIR` first.

```
cargo test -p antikythera-dsl -p antikythera-cards
```

## When it doesn't work

| Problem | Do |
|---|---|
| The language can't say it | Leave the card out and add it to the [coverage backlog](../coverage-backlog.md) under what it needs |
| It says it, but the wording comes out different | The same, marked *(wording)*, or fix [`render.rs`](../../crates/antikythera-dsl/src/render.rs) |
| The gate matches, but the form means something else | Write it another way. Add the form to section 6 of [`KNOWN-ISSUES.md`](../../KNOWN-ISSUES.md#6-card-language-traps), and the card to the backlog if no other form works |
| The gate matches but the engine is wrong | Add the fault to [`KNOWN-ISSUES.md`](../../KNOWN-ISSUES.md) and give the scenario a [`skip`](testing.md#skipped-scenarios) line naming it |

## Many cards at once

`model-author` without `--prompt-only` has a model write the card and its scenarios, runs both checks, and returns any errors to the model, up to three attempts. It uses the paid API. It only saves accepted cards, and only with `--write`.

Raising coverage with agents is described in [`scripts/coverage/README.md`](../../scripts/coverage/README.md). Afterwards, `aky-cards report --readme` updates the figures in the README.
