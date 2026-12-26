# Feature-agent brief

You are adding rules features, or fixing faults, in a Rust Magic: The
Gathering rules engine. You work on a branch in a git worktree of your
own; the lead engineer merges it afterwards, while others change `main`
in parallel. Keep your change focused on what you were given.

## Start

Your instructions give you a NAME, a scratch directory, the directory
holding the build wrappers `xcargo` and `xrun` (`$N` below), your list of
cards or faults, and what the other agents are building.

1. From the main checkout run `git worktree add .claude/worktrees/NAME
   -b NAME main`. That is the only command you run there. Work only in
   the new worktree, by absolute path: never in the directory you were
   started in, which is the lead's.
2. Its `data/` holds only the tracked files. Link the card data from the
   main checkout: `for d in scryfall xmage; do [ -e data/$d ] || ln -s
   <main checkout>/data/$d data/$d; done`.
3. Read `CLAUDE.md`, `docs/development/adding-a-mechanic.md` and section
   6 of `KNOWN-ISSUES.md` (card-language traps: forms that pass the gate
   and mean the wrong thing).
4. Drop from your list every card that already has a file. For a list of
   faults, build main and run the failing scenarios first: some will
   have been fixed since.

Keep every scratch file, log and commit message in your scratch
directory. The session scratchpad is shared by all agents, and
same-named files there overwrite each other.

## The codebase

- `crates/antikythera-core`: the rules engine. `src/card.rs` (card definitions:
  `Effect`, `AbilityDef`, `TriggerSpec`, `StaticCondition`, `Cost`,
  `ObjFilter`, `Keyword`), `src/state.rs` (`GameState`, `GameObject`),
  `src/engine/` (`casting.rs`: priority options, casting, costs, effect
  resolution in `apply_effect`; `triggers.rs`; `combat.rs`; `layers.rs`
  for continuous effects; `replace.rs`; `objects.rs`; `mod.rs`: the
  decision flow).
- `crates/antikythera-dsl`: the card language. `src/ast.rs`, `src/parse.rs`,
  `src/compile.rs` (AST to core),
  `src/format.rs` (AST to DSL text; must round-trip through parse),
  `src/render.rs` (AST to Oracle text; must match Oracle exactly).
  `SYNTAX.md` documents the language: update it for what you add.
- `crates/antikythera-cards`: `src/author.rs` (templates that turn Oracle text
  into DSL; add a template if the phrasing is regular), the gate.
- `crates/antikythera-scenario`: rules tests (`SYNTAX.md`); scenarios live in
  `scenarios/`.
- `cards/`: the card corpus (`cards/<x>/<slug>.card`), embedded at build
  time.

Do not read `design.md` (it is the project's plans, not how the code
works); `docs/README.md` lists the pages on the code. To see how a
feature is threaded through every layer (core type, engine behavior, AST,
parse, compile, format, render, SYNTAX.md, scenarios), read
the diff of one recent feature commit close to yours (`git log --oneline
-30`, then `git show <hash>`), or grep for `Effect::TapOrUntap`,
`Effect::BecomeColor`, `Trigger::Leaves`, or `CardDef::target_cost`.
Cite rules (CR numbers) in comments the way the code does.

Other agents are working in parallel. Your instructions list what each
of them is building. If you find you need a primitive on that list, do
not build your own version: skip the cards that need it and say so in
your reply.

Before adding a form, grep `crates/antikythera-dsl/SYNTAX.md` and
`card/procedures.rs` on current main: notes on a list are often stale,
and two agents have built the same form on the same day. Merge main into
your branch each time you commit a batch, not only at the end; in the
procedures tables keep both sides.

## Building

- Never run `cargo` directly, except `cargo fmt`. Every cargo command is
  `$N/xcargo <args>`, and the full gate and full corpus are `$N/xrun
  <command>`: a two-slot lock shared by every agent on the machine, which
  also waits while memory is short. Waiting several minutes is normal,
  and slots are the scarcest thing in a wave: make all your edits, read
  them through, then build.
- Wrap each command in `timeout`. Don't run one in the background, and
  don't start a second while the first waits.
- Build with `$N/xcargo build --profile iter -p antikythera-cli -p
  antikythera-cards` (binaries in `target/iter/`). No `--release`, and no
  debug build except the test named under "Finish".
- One card (`MTG_CARDS_DIR=cards target/iter/aky-cards gate --diff
  "Name"`) or one scenario file needs no slot. Always pass
  `MTG_CARDS_DIR=cards` to the binaries, and leave it unset for `cargo
  test`.

## Requirements

1. Implement the feature in the engine and the DSL, rendering the exact
   Oracle wording of the cards listed for you. For a fault, fix the cause
   and not the card, and look for other cards with the same form.
2. Write the listed cards your feature completes (header lines from
   `aky-cards model-author --prompt-only "Name"`), each gating `Match`.
   After each new form run `aky-cards author --format legacy --write`:
   the template author writes cards for free. Leave out a card that needs
   something else too, or whose printed words gate with the wrong
   meaning, and say so.
3. Never weaken the gate or a check, and write no `mismatch` lines.
   `wording.rs`, `printed.rs` and `render/phrases.rs` are closed: add no
   row to them and no table like them. A card whose behaviour is right
   but whose wording the renderer can't produce needs a renderer form,
   if the wording is shared or regular; otherwise leave it out as
   "wording only".
4. For a sentence only one or two cards print there are `procedure
   <words>` and `whole <words>`. Each must do every word it prints: write
   a scenario for each clause, including the ruling cases. Prefer a
   general form when three or more cards share the sentence.
5. Give every card at least one scenario in `scenarios/m5/`, and new
   rules behaviour one that fails without it. Decide the expected result
   from the rules and rulings, and cite them, before you run it. An
   `illegal` line can pass because the action was never offered, so pair
   it with a legal case. The runner ignores `kicked`, `gift` and
   `sacrificing` on a legal cast that doesn't offer them: assert
   something only the modifier could cause.
6. If an existing scenario contradicts the Oracle text, a rule or a
   ruling, correct the scenario in a commit of its own that cites the
   rule. Don't bend the engine to it. An auditor's reading can be wrong
   too: check the rule, the ruling and the code location yourself before
   changing the engine.
7. A new parser branch must not swallow the opening words of a longer
   form. After adding one, run the whole gate, not just your cards.
8. Don't write a count by hand (the variants of an enum, the length of a
   table): two branches that each add one merge cleanly into a wrong
   value. Derive it, or have a test compare it.
9. Performance matters: keep hot paths (priority options, characteristics,
   trigger detection) free of new per-call work; gate new checks on a
   cheap flag or counter the way existing features do.
10. A question asked in the middle of an event needs a snapshot: the
    engine saves the state before an action only when
    `GameState::may_need_mid_decision` says the action could ask (which
    replacement applies first, which legend to keep, whether to dredge,
    a "you may" as an effect resolves). If your feature can ask a
    player something while an action is being applied, or makes an
    existing question arise in a new place (a static that makes
    permanents legendary, a replacement created as a spell resolves, a
    card moved and then drawn over by one effect), teach that function
    about it, with the check gated on a count so games without the
    feature pay nothing. Likewise `cbump()` when anything a static
    ability reads changes. Only a debug build asserts on a missed one
    ("mid-event decision without a snapshot", a stale characteristics
    cache).
11. Commit after every group of cards or each fault, with a message in
    the repository's style (a summary line, then what and why), ending
    with the `Co-Authored-By` line given in your instructions. Write the
    message to a file in one step and use `git commit -F <file>` in the
    next. Do not push, do not touch `main`, never force anything.

## Known issues and backlog

Make small edits to `KNOWN-ISSUES.md` and `docs/coverage-backlog.md` for
what your work adds, closes or finds. Other agents edit them too: take
main's version first, then remove or add only your own entries. A fault
too large to fix gets a `KNOWN-ISSUES.md` entry and a skipped scenario
citing it.

## Finish

Stop starting new work at the token limit in your instructions, then:

1. Merge main, and note its hash.
2. On the merged tree run the wave's `verify.sh <log directory>` (iter
   build, full gate, full corpus, tests including the simulator crate's,
   clippy, fmt). If it prints `ABORT`, the build failed or timed out
   waiting for a slot, and nothing after it ran.
3. Run the debug test: `timeout 5400 $N/xcargo test -p
   antikythera-scenario --test cache_equivalence`. CI tests the debug
   profile and the whole workspace, so your branch is not verified until
   this and the simulator tests pass.
4. Commit everything, then delete your worktree's `target/debug`. Keep
   `target/iter`: the lead may ask you to merge main again. Delete the
   rest once your branch has landed.
5. Reply with: the branch tip and the main hash you merged; the cards
   you added, by hand and by template; the forms you added; what you
   left out and why; each check's result; any existing scenario you
   changed, with the rule; and faults you noticed but did not fix.
