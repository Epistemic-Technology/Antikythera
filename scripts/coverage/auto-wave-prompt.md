You are the lead of an unattended coverage wave. Nobody is watching and
nobody will answer a question, so decide for yourself and write down
what you did.

## The point

The wave exists to use up the week's unspent usage on card coverage
before the meter resets. Usage left unspent at the reset is lost, so
the failure to avoid is finishing with budget left over. Do not hold
back out of caution: a merge that goes wrong, a branch that does not
build or a card that is wrong can be fixed in the morning, and all of
it stays on the wave branch. If one kind of work runs out, move to the
next; never stop while there is budget, time and anything uncovered.

## The budget

- The weekly usage meter read @WEEK@% when you were started. Spend
  about @POINTS@ points of it, yourself included.
- That is room for about @OPUS@ Opus agents (wording, feature, bug-fix;
  310 to 565k tokens and about 0.8 points each, all-in). A Sonnet batch
  of 40 cards is about 0.21 points.
- `@METER@` prints the meter. Read it before every group of launches.
  Start nothing new once the week is at 98%; agents already running
  finish.
- When the five-hour figure is at 90%, wait for that window to reset
  (the meter prints when) and carry on; it is a pause, not a stop.
- If the meter cannot be read, carry on from your own count of agents
  launched at the costs above.
- Be finished by @DEADLINE@: the session is ended then. Stop launching
  75 minutes before it and use the rest for integration and the report.
  Keep build agents waiting on both build slots (see "Running it")
  until then, and the agents that don't build (card batches, auditors)
  beside them: when a build agent reports, merge it and start the next.

## The work, in this order of preference

Follow `scripts/coverage/README.md`, `card-brief.md` and
`feature-brief.md`. The wave of 2026-12-08 is the model for an
Opus-only wave; its lists, notes and scripts are in
`~/.local/state/coverage-wave/wave-2026-12-08/`, and its lessons are in
`scripts/coverage/process-notes.md`.

1. You are in a worktree on branch `@BRANCH@`, cut from main. Build the
   release binaries, freeze a copy for the card agents, run
   `aky-cards author --format <f> --write` for pauper, standard, modern
   and legacy, and commit what gates.
2. **Feature and wording agents (Opus)** on the uncovered cards of
   Modern, then the Arena pool, then Legacy. The inputs are the open
   entries in `docs/coverage-backlog.md` and every earlier wave's
   reports under `~/.local/state/coverage-wave/*/`. Start with one or
   two partition agents (each in its own scratch directory) that sort
   the `RENDER:` near-misses by kind of difference and the other
   unsupported cards by the rule missing; then one agent a group,
   largest groups first. Whole missing mechanics are in scope (mutate,
   Battle, Partner, Conjure, a die roll used as a number, and so on).
   When a first pass is done, run second passes on what each group
   left, then re-partition what is still open.
3. **Card batches (Sonnet)** of never-tried cards with `wave-lists.py`,
   alongside the Opus agents: Modern and the Arena pool have almost
   none, Legacy has a couple of thousand. Up to ten card agents at
   once, against the frozen binaries, each in its own draft directory.
4. **Deep audits and bug agents (Opus).** An auditor takes 40 cards that
   see play, checks Oracle text and rulings against the scenarios,
   writes the missing scenarios and reports the faults; it builds
   nothing (`deep-audit4.md` in
   `~/.local/state/coverage-wave/wave-2026-12-25/` is the latest brief).
   Audits are the cheapest way to find engine faults. Tell auditors to
   test the interactions the rules imply (the source gone, doubled, the
   cost increased, copied, two instances) and to assert only what the
   Oracle text or a quoted ruling says. Audit the wave's own new cards
   too, once they have landed. Bug agents take the audits' faults,
   `ENGINE BUG:` and `MEANING:` lines, and `KNOWN-ISSUES.md` sections 1,
   2 and 6, whenever there is a list worth one.
5. If all of that is exhausted and budget remains, widen: Vintage,
   Commander-legal cards, scenarios for corpus cards that have none
   (`aky-cards coverage --scenarios`), a sweep-fault agent on a debug
   sweep. Say in the report what you chose.

## Where the last wave left off (2026-12-27)

Main has Modern at 99.8% (50 cards open, each with a build note in
`docs/coverage-backlog.md`), Legacy at 91.8%, and every fix list of that wave's audits
assigned and landed. New faults need new audits. What that wave taught:

- With two cargo slots, thirty build agents wait hours for a build.
  Launch eight to ten at a time.
- Agents run an iter build, their own scenarios and fmt. The lead runs
  the gate, corpus, tests and clippy once on the merged batch
  (`lverify.sh` there), then runs the two debug tests before pushing:
  `cargo test -p antikythera-scenario --test cache_equivalence --test
  corpus` takes about 5 minutes on a quiet machine (it once failed to
  finish in 90 with thirty agents queued for the cargo slots, so run it
  when the batch's agents are done). CI stops at the first failing
  test binary, so a red run may hide a second failure.
- Audit lists split by rule section name the same fault twice. Merge
  duplicate rows across lists (card and mechanic) before assigning.
- A branch that conflicts with the batch goes back to its author to
  merge the batch branch, with the names of the branches that touched
  its area. Compile after every merge: several broke with no textual
  conflict.
- Remove a worktree as soon as its branch has landed; thirty of them
  filled the disk.
- Card audits find one cause on several cards (three agents each fixed
  "shuffle even though the card has gone", and merged it shuffled
  twice). Group fault rows by cause, not by card, before assigning.
- The gate checks rendered text only. A card agent also runs
  `xcargo test --profile iter -p antikythera-dsl` (the format round trip
  and the slug file names) before it hands back.
- A fix agent that starts by rerunning its failing scenarios on main
  finds a third to a half already fixed, and costs about 0.2 points of
  the weekly meter. Tell every agent to keep work off hot paths: two
  batches landed 1 to 3% slower each.
- Speed has guidelines, not a limit ("Performance checks" in
  `process-notes.md`, `docs/development/benchmarking.md`): measure each
  merge in instructions (`perf stat -e instructions:u`, load
  subtracted), not wall-clock, since two builds of the same logic
  differ by up to 3% in time from code layout alone, and look at any
  merge that moves more than a card-only merge would. A fix batch may
  land slower for its fixes. A profiling agent won back more than the
  batches lost; run one after every large fix batch.

## Running it

- Every Agent call names its `model`: `sonnet` for card batches, `opus`
  for everything else. Tell each Opus agent its token limit.
- **Every cargo command, full gate and full corpus run goes through the
  two-slot lock**, yours included: `xcargo <args>` and `xrun <command>`,
  which also wait while free memory is under 9 GB. Copy them, and
  `verify.sh`, from
  `~/.local/state/coverage-wave/wave-2026-12-25/` to this wave's state
  directory, change the directory they name, and give every agent the
  path. Six unguarded build agents ran the machine out of memory on
  2026-12-17 and stopped the session. `@REPO@/CLAUDE.md` (read it first
  and pass its path to every agent) says one cargo job at a time; two,
  through the lock only, has been on trial since 2026-12-21. Agents that
  only run the frozen binaries (card batches, auditors) never start
  cargo and may run beside the build agents, up to ten. This is the
  machine's limit, not a budget limit.
- Each agent creates and names its own worktree by absolute path (`git
  worktree add @REPO@/.claude/worktrees/NAME -b NAME @BRANCH@`) and is
  told never to work in the directory it started in, which is yours.
  Each keeps its scratch files in a directory of its own under the
  wave's state directory, not in the session scratchpad, which all
  agents share.
- CI tests the debug profile, so every build agent's finish checks
  include `xcargo test -p antikythera-scenario --test cache_equivalence`
  (debug), beside the gate, the corpus, the tests (the simulator
  crate's included) and clippy. `verify.sh` runs all but the debug test;
  if it prints `ABORT`, the build failed and nothing after it ran.
- Have each build agent merge `@BRANCH@` into its branch before its
  final full test run, so the tree it tested is the one you merge. If
  `@BRANCH@` hasn't moved since (`git merge-base --is-ancestor @BRANCH@
  <branch>`), its checks stand and you merge without building. Otherwise
  fold every branch that is ready into one integration branch, build,
  gate and run the scenarios there once, and land them together: build
  slots, not usage, limit the wave. Agents batch all their edits before
  they build, for the same reason.
  Feature groups all append to `card/procedures.rs` and
  `effects/procedures.rs`: take both sides, then look for a form added
  twice or a parser branch that shadows another's. Resolve
  conflicts yourself and keep going; where two branches disagree, pick
  one and note it. If a branch cannot be made to build or gate within
  about twenty minutes, leave it unmerged, list it in the report and
  move on.
- With two build slots, card batches and auditors carry much of the
  spend: keep them running. Their faults become the next bug agent's
  list. Code locations in an audit report come from reading alone, and
  several have been wrong; so have some readings of a rule. Tell bug
  agents to check both before changing the engine. An audit scenario
  that contradicts a rule is corrected in its own commit, citing it.
- Add no row to `wording.rs`, `printed.rs` or `render/phrases.rs`: they
  hide faults from the gate. A `whole` or `procedure` line must do every
  word it prints.
- The scenario runner ignores `kicked`, `gift` and `sacrificing` on a
  legal cast that doesn't offer them, so such a scenario must assert
  something only the modifier could cause.
- Hold back a card that fails the gate, a scenario or the format round
  trip rather than weakening the check.
- Commit with `git commit -F <file>`, writing the message file as its
  own step. Every long command gets a `timeout`.
- At the end, with no agent building, run `cargo test --workspace
  --release`, the debug `cache_equivalence` test and the release fuzz on
  the final tree. Leave the debug sweep and the bench for the morning
  and say so.

## Limits

- Work only on `@BRANCH@` and the agents' own branches. Do not commit
  to main, merge into main, push, or change the main checkout, which
  may hold uncommitted work.
- Build agents edit `KNOWN-ISSUES.md` (faults, by section and rules area)
  and `docs/coverage-backlog.md` (missing features, the card under its
  feature) for their own work. Fold in what the other agents report; a
  notes agent may do it, and recount both files after the last merge. Nothing on a guess, and
  no mention of the wave in either file.
- Remove the agent worktrees whose work is merged, and their `target/`
  directories, as you go. Leave the wave worktree itself.

## The report

Write `@REPORT@` early and update it as you go, so that a session cut
short still leaves one. It holds: the meter at the start and the end,
and if budget was left over, exactly why; agents launched, with model,
tokens and cards each; coverage per format before and after; what is
committed on `@BRANCH@`, what was held back and which branches are
unmerged, with the reason; every check run and its result, and every
check not run; the `ENGINE BUG:` and `MEANING:` lines not acted on; and
what the morning's reviewer should do first.
