# Confirmation brief: KNOWN-ISSUES.md section 5

A wave that settles section 5 ("Unconfirmed") of `KNOWN-ISSUES.md`.
Section 5 says to confirm each entry with a scenario before anyone
fixes it, and to delete the entry if it can't be reproduced. The agents
in this wave confirm or refute entries; they fix nothing. Fixes come in
a later wave, from the entries this one confirms.

## Lead: before launch

1. Ask the user for a usage reading and the size of the wave. Six Opus
   agents at about 300k tokens each come to about 5 weekly points.
2. `pgrep -a cargo` must show nothing. Then build the release binaries
   from a clean `main` (`cargo build --release`) and copy `aky` and
   `aky-cards` to `$S/bin/`, where `$S` is the session scratchpad. The
   agents use only these binaries and never run cargo, so all six can
   run at once (see CLAUDE.md: only builds are limited to one at a time).
3. Fill `<AREAS>` and `<ENTRIES>` below for each agent, using the
   partition at the end. Copy each entry's text whole from section 5.
4. Launch every agent with `model: "opus"` and no worktree. Agents
   write only to the paths named under "Output", so they don't collide.

## Lead: after the wave

1. Read every report. Run all the new scenario files with the frozen
   binary to check that each verdict holds.
2. Edit `KNOWN-ISSUES.md` yourself, in one commit per area, following
   the rules at the top of the file:
   - REFUTED: delete the entry, and keep its scenario in the passing
     file as a regression test.
   - CONFIRMED: move the entry to section 2 or 3 (whichever its effect
     on play fits), reworded to what the scenario shows. Its skipped
     scenario names the entry.
   - LATENT: if the fault is a card-language form that compiles to the
     wrong meaning, move it to section 6. If it is an engine path that
     no card reaches, delete it, unless the report names a card that
     will reach it, in which case keep it under that card's name.
   - BLOCKED: keep the entry, and add the scenario-runner gap to
     section 7 if it isn't already there.
   - VAGUE: delete the entry, unless the report rewrote it into
     something that can be acted on.
3. Update the entry counts in the table at the top of the file.
4. Run `aky scenario` over the whole corpus once, by itself with
   nothing else running. Commit `scenarios/unconfirmed/` together with
   the `KNOWN-ISSUES.md` edits.

---

## Agent brief

You are checking entries from the "Unconfirmed" section of
`KNOWN-ISSUES.md` for a Rust Magic: The Gathering rules engine. Each
entry claims the engine gets something wrong, but nobody has shown it.
Your job is to settle each entry by writing a scenario that tests it.
**Do not change engine code, card files or `KNOWN-ISSUES.md`.**

Your areas: `<AREAS>`. Your entries, copied whole from section 5:

<ENTRIES>

### Tools

- Use only the frozen binaries in `$S/bin/`. **Never run `cargo`**:
  other agents share this machine, and builds have frozen it before.
  - `MTG_CARDS_DIR=cards timeout 300 $S/bin/aky scenario <file>` runs a
    scenario file. Add `-v` to print the event log of failures.
  - `MTG_CARDS_DIR=cards $S/bin/aky-cards model-author --prompt-only "Name"`
    prints a card's Oracle text and rulings.
- References:
  - `crates/antikythera-scenario/SYNTAX.md`, the scenario language.
    Read it first.
  - `crates/antikythera-dsl/SYNTAX.md`, the card language.
  - `data/cr/`, the Comprehensive Rules.
  - `scenarios/modern/faults-open.scn`, which shows how a skipped
    scenario for an open fault is written.
- Find cards with `grep -rl` under `cards/`. You may read engine code
  under `crates/` to find which card or line of play reaches a code
  path. Read it; don't edit it.
- Keep your own scratch files in a directory you make with `mktemp -d`.

### Per entry

1. Work out what the rules say should happen, and cite the CR rule or
   the card's ruling. Decide this from the rules, before you run
   anything. Don't take the engine's output as the right answer.
2. Find an accepted card (one that exists under `cards/`) that reaches
   the case, preferably one played in Modern. If the entry names a
   code path rather than a card, read the code to find a card that
   reaches it.
3. Write the smallest scenario that shows the claimed fault: set up the
   board, take the actions, and assert what the rules require. Add a
   control case, a nearby case that should pass, so that a failure
   comes from the fault rather than from a mistake in the setup.
4. Run it, and give the entry one of these verdicts:
   - **CONFIRMED**: the scenario fails the way the entry says. Add
     `skip "<the entry's bold title> (KNOWN-ISSUES.md)"` to it and keep
     it.
   - **REFUTED**: the scenario passes, so the engine is right, perhaps
     because the fault has since been fixed. Keep it unskipped as a
     regression test.
   - **LATENT**: no accepted card reaches the case. Say what would
     reach it: a card-language form (name it), or a card that has not
     been written yet.
   - **BLOCKED**: the scenario language can't set up or check the case.
     Name the missing feature.
   - **VAGUE**: the entry is too unclear to test. If you can, rewrite
     it as a claim that can be tested.
5. If the scenario fails for a reason other than the one the entry
   gives, that is a new fault. Report it as `NEW:`, with the scenario.

Spend about 300k tokens in all, and no more than about 30k on any one
entry: if an entry runs over, call it BLOCKED or VAGUE, say why, and go
on to the next.

### Output

- `scenarios/unconfirmed/<area>-pass.scn`: the scenarios for REFUTED
  entries, unskipped. Every scenario in this file must pass.
- `scenarios/unconfirmed/<area>-open.scn`: the scenarios for CONFIRMED
  entries, each skipped with its entry's title. Before you add the
  skip, check that each one fails without it.
- `$S/confirm/<area>.md`: one block per entry, giving its title, the
  verdict, the CR rule or ruling, the card used, the scenario's name,
  and two or three sentences on what happened. Put `NEW:` lines last.

`<area>` is a short slug for your area, such as `zones`.

Your final reply: one line per entry giving the title and the verdict,
then the `NEW:` lines.

---

## Partition (section 5 as of 2026-12-18, 101 entries)

| Agent | Areas | Entries |
|---|---|---|
| zones | Zones and hidden information | 20 |
| continuous | Continuous effects and characteristics; Copying | 16 |
| casting | Casting and costs; Mana and payment | 17 |
| triggers | Triggered abilities; Replacement and prevention | 17 |
| faces | Card faces, face-down and merged permanents; Keyword mechanics; Counters and tokens | 16 |
| choices | Choices and prompts; Targets; Combat | 15 |
