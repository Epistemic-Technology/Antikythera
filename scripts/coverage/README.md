# Coverage waves

How card coverage is raised (design.md §11, M5). The acceptance bar never
moves: a card counts only when the gate says `Match` and its scenarios
pass. Everything here is about reaching that at less cost.

## Files

- `feature-brief.md`: the brief for a feature agent (one rules feature,
  in its own worktree, on a branch).
- `card-brief.md`: the brief for a card agent (a list of card names,
  written against frozen binaries; no Rust changes).
- `census/`: scripts that bucket uncovered cards by the feature they are
  missing. Set `CENSUS_ROOT` to a scratch directory and run `build.py`
  from `$CENSUS_ROOT/census/work`. The inputs (`pauper-oracle.tsv`,
  `uncovered-oracle.tsv`, `backlog.tsv` in the root; `meta.json`,
  `kwcov.json`, `subtypes.json`, `corpus.json`, `newly_covered.json` in
  `census/work`) are rebuilt per census from the snapshot and `aky-cards author --verbose`; the scripts were written for Pauper and still name
  it. Not yet done: one census over the union of the target pools with a
  count per format.

- `auto-wave.sh`, `auto-wave-prompt.md`: the unattended Thursday wave.
  A systemd user timer (`coverage-wave.timer`, every hour on Thursday,
  America/New_York) runs `auto-wave.sh run`, which reads the weekly
  usage meter and starts the wave at the first firing close enough to
  the reset to spend everything left (about two points an hour with one
  build agent at a time and non-building agents beside it; between 5
  and 17 hours ahead). The headless lead
  runs in the worktree `.claude/worktrees/auto-wave` on a branch
  `wave-auto-<date>` and is told to use the budget up: Opus feature,
  wording and bug agents merged as they report, and Sonnet batches
  where never-tried cards exist. It never touches main or pushes. The
  report and logs are in `~/.local/state/coverage-wave/`.
  `auto-wave.sh plan` shows what a run would do now.

## One wave

1. **Templates first.** Run `aky-cards author --format <f> --write` for
   every target format (pauper, standard, modern). It needs no model, and
   each new primitive makes more cards expressible in all pools. On
   2026-11-20 a dry run found 16 Pauper, 196 Standard, and 1,421 Modern
   cards waiting. These cards pass the Oracle round trip but have no
   scenarios.
2. **Census over all target pools.** Rank buckets by cards unlocked
   across Pauper, Standard, and Modern together, not by one format.
   Standard's buckets are several times fatter than Pauper's tail, and
   most of them count for Modern too.
3. **Partition before launching.** Assign each primitive to exactly one
   agent. Where two buckets need the same primitive, land it first (or
   give both buckets to one agent). Put the full assignment list in every
   agent's instructions so nobody builds a second version.
4. **Launch with an explicit model per agent.** Subagents inherit the
   session model unless told otherwise. Feature agents run on Opus; card
   agents run on Sonnet. Two matched trials: on 2026-11-20 (40 Standard
   cards each) Opus accepted 18 for 192k tokens and Sonnet 11 for 200k;
   on 2026-11-22 (two batches each, a random split of 138 never-tried
   Standard cards) Opus accepted 26 of 70 for 415k and Sonnet 24 of 68
   for 374k, with scenarios of similar depth. A Sonnet token costs about
   half an Opus token. Tell each agent which `Co-Authored-By` line to
   use. About six feature agents is enough: launch one for cards only
   when the lists show about 30 or more it could unlock.
5. **Merge all branches, then verify once.** Merge each branch on main
   in turn with a release build, the gate and the scenario corpus
   (about two minutes); run clippy, `cargo test --workspace --release`
   and the debug-build scenarios once, after the last merge. Feature
   agents do not edit `KNOWN-ISSUES.md` (see `feature-brief.md`): fold
   their notes files in after merging. Run the random-deck fuzz and the
   bench once per wave, with no agents running. Run the fuzz with a
   debug build as well (`cargo build -p antikythera-cli`, then
   `scripts/fuzz-random.sh target/debug/aky 150`): only a debug build
   checks the characteristics cache against a fresh pass, the board
   counts against the battlefield, and re-entry into the layer pass.
6. **Card batches.** `wave-lists.py` builds them from never-tried cards
   of one format, leaving out cards a feature agent owns and cards whose
   Oracle text names a feature known to be missing. Stop batches for a
   format when yield falls below about 15% (Pauper reached 14.5% in the
   sixth wave, at three times the tokens per card of any other source):
   that means the engine, not the authoring, is the limit. That figure
   was for retries: the 253 Pauper cards no batch had tried still
   yielded 23% in the eighth wave, so check for never-tried cards
   before stopping a format. Retry batches (`RETRY` in `wave-lists.py`)
   of cards with old reports did not pay: 7 of 72 Pauper cards right
   after the eighth wave's merges, and 22 of 360 Standard cards in the
   ninth (6%, about 80k Sonnet tokens a card). What is left in a format
   at that point needs a rule of its own per card or small group; give
   those cards to feature agents. The template
   author is the cheapest source of all; give one feature agent the
   template author itself every wave.
7. **Clean up.** Delete `target/` in finished worktrees before the next
   wave, and kill wait loops finished agents left behind (`until !
   pgrep -f "<command>"` matches its own shell and never ends).
8. **Keep `KNOWN-ISSUES.md` and `docs/coverage-backlog.md` current.**
   `KNOWN-ISSUES.md` is the open-issue list, ordered by how much an
   issue matters in play. Read it when partitioning (its sections 1 and
   2, wrong behaviour in accepted cards, go to an agent before new
   features do). After merging, delete the entries the agents' notes
   list as fixed and add the engine bugs and wrong-meaning forms the
   notes and reports name, each in the section and rules area it
   belongs to, without saying which wave found it. Missing features go
   in `docs/coverage-backlog.md`, the card under the feature it waits
   for; delete from it the cards that now have files. Lessons about
   running a wave go in `process-notes.md` here.

## When a format's tail is one rule a card (thirteenth wave)

The skip ranking goes flat near the end of a format (after the twelfth
wave no reason blocked more than five Standard cards). What worked for
Standard at 82.6%: join the uncovered cards with their latest report
line (name, author's skip, what the card agent found missing), read
all of it, and group the cards by the kind of rule they lack (counts,
conditions on "it", filters that compare, dig forms, costs and mana,
players, ...). Twenty agents from such a partition added 341 Standard
cards where seventeen from the leftovers list had added 43. Each agent
still leaves more than half its list, with reasons.

- Give every agent the joined list and tell it the notes may be stale.
- Assign flag bits in the prompt (`DefFlags` is a u64, `marks` a u16).
- Name shared forms in the assignment list, not only areas: two pairs
  of agents built the same form, and two cards were written twice.
- A build tree is 8 to 10 GB: start as many agents as the disk holds
  and the rest as finished ones delete `target/`.
- Agents run `cargo test` in debug; the lead's runs must too (a debug
  assertion failed every agent's run for a fault the release runs
  never saw).
- `wordmerge.sh <file>` merges a conflicted file word by word: the
  long table lines of `SYNTAX.md` conflict in almost every merge and
  resolve cleanly that way.
- No perf agent ran and throughput fell (`process-notes.md`): run
  one every wave, or at least bench merge by merge.

## Card batches first for a format nobody has tried (fifteenth wave)

Before partitioning a format for feature agents, count how many of its
uncovered cards have a report line. Modern had 5,770 uncovered cards
and 513 reports: 32 Sonnet batches of 40 never-tried cards accepted
31% (10 to 19 a batch) at about a third of a feature agent's cost a
card, and their reports are the partition for what follows.

- At most 20 agents run at once: queue the rest and start one as each
  finishes.
- A fifth of the cards come back as `RENDER:` near-misses and a few
  percent as `MEANING:`. Start wording agents (about 55 lines each)
  and one bug-fix agent on those lines as soon as the first twenty
  batches are in; they yielded 25 to 34 cards each.
- Integration: build, gate, scenarios and `cargo test` on the main
  checkout before committing. Expect leftovers: scenario files for
  rejected cards, a card that no longer gates, a card that fails the
  format round trip (list them all at once with a throwaway test, not
  one failure a run), a file name that breaks the slug rule (accents
  are kept).
- The template agent, working in a worktree, writes some of the same
  cards: keep the main checkout's file at the merge.

## Batches and feature agents in one wave (sixteenth wave)

32 batches (1,280 never-tried Modern cards, 400 accepted) ran beside
eight Opus agents assigned from the previous wave's missing-rule list,
with four wording agents and a bug-fix agent started as reports came
in. Modern went from 77.1% to 80.7%.

- Slots: start the long Opus agents first, fill the rest of the twenty
  with batches, and give a freed slot to a wording agent as soon as
  twelve batches have reported (about 40 `RENDER:` lines an agent).
  The bug-fix agent starts when twenty are in; append later `MEANING:`
  lines to its file, but expect it not to reach them.
- Count the notes-folding agent in the budget: it is one more Opus
  agent every wave.
- Two wording agents will build the same form under two names (this
  wave: "legendary in addition to its other types", "fewer than N
  counters"). After merging the second, grep the AST for a twin and
  keep one; the gate shows it as a mismatch only when the two print
  differently.
- A branch's renderer rule is checked against the corpus the branch
  saw. The batch cards are not in it, so run the gate after every
  merge: three merges this wave changed the wording of batch cards or
  of another branch's cards, each fixed by narrowing the rule (by card
  type, by a filter having subtypes, by the keyword qualities the rule
  was written for).
- Before committing the batch cards: gate, scenarios, `cargo test`,
  and a throwaway test that lists every slug and round-trip failure at
  once. Four files were misnamed and four cards held (two wrong
  meanings found by re-running a scenario after fixing the card's
  line to the form the agent's report named, two round trips).
- The sweep is where batch cards meet debug assertions: card agents
  use release binaries, so a card whose rule needs a snapshot or a
  cache bump (a static making permanents legendary, a count of
  untapped permanents) passes everything until a debug game plays it.
  Seven of 400 pairs failed after the merges, five faults, all on
  cards or combinations no branch had touched. Trace each to its game
  (`trace.rs`), reproduce in a scenario, fix, and rerun the whole
  verification.

## Twenty builders are too many for this machine (eighteenth wave)

Eighteen feature agents, a bug-fix agent and a profiling agent ran at
once on 408 open Standard cards split by kind of rule, and added 282.
The partition worked; the scale did not.

- The machine has 28 GB. Twenty worktrees building and running debug
  test binaries (one held 9.3 GB) brought the kernel's OOM killer,
  which took the lead's process twice (`journalctl -k | grep -i
  "killed process"`). Six at once did the same on 2026-12-17. Since
  then the rule is `CLAUDE.md`'s: one cargo job at a time across the
  repo, its worktrees and every agent. Run one build agent at a time;
  agents that only run the frozen binaries may run beside it.
- A killed lead stops every agent. Their worktrees survive, and
  `SendMessage` to an agent's id resumes it from its transcript, but
  nine of twenty had committed nothing after hours of work: tell
  agents to commit after every card group, not at the end.
- Resume few at a time, and for wrap-up only (commit what works, write
  the notes, stop): a resumed agent re-reads its whole transcript.
- Agents do not run the debug `cargo test` (the lead runs it once
  after the merges), but they must run `cargo test --release -p
  antikythera-dsl`: with no test run at all, twelve cards failed the format
  round trip after the merges. A throwaway test that formats and
  parses every card and prints each failure lists them in one run.
- The stale notes on the lists cost little: agents told to try each
  card before believing its note found the three forms the transform
  list was built around already in the language.
- Many cards are left only because they need another agent's feature
  from the same wave. After the merges those are the cheapest cards
  there are: retry them before partitioning again.
- Same-form twins again (five pairs). Naming forms in the assignment
  list did not prevent it where two lists each held a card needing
  the form; the merge finds them as duplicate fields or a gate
  mismatch.

## Quick cross-pool backlog (no census inputs needed)

    for f in pauper standard modern; do
      aky-cards author --format $f --verbose > $DIR/skips-$f.txt 2>&1
    done
    python3 scripts/coverage/rank-skips.py $DIR    # backlog-ranked.tsv
    python3 scripts/coverage/wave-lists.py $DIR $REPORTS   # lists/, batches/
    python3 scripts/coverage/wave-prompts.py $DIR 8       # prompt-<agent>.txt

`rank-skips.py` ranks the template author's skip reasons by cards
blocked across the three pools. The author reports only the first
reason per card, so a count is an upper bound on what one feature
unlocks. `wave-lists.py <dir> <reports-dir>` holds the assignment of
skip reasons and report patterns to agents (edit the tables at its top
per wave) and writes one card list per agent and the card batches.
`wave-prompts.py <dir> <suffix>` writes the feature agents' prompts.

## Caches for the authoring tools

`aky-cards` keeps three indexes in `<data-dir>/cache` (git-ignored;
`--cache-dir` or `AKY_CARDS_CACHE_DIR` moves it), each named by the hash
of what it was built from, so one built from other inputs is never read:

- the Oracle index: the snapshot's records by `oracle_id` and by name,
  and the rulings, named by the SHA-256 of the bulk file. The gate and
  `model-author` read the records they want from it and no longer
  inflate the snapshot. The first run after a new snapshot builds it
  (about a second).
- the similar-card index behind `model-author --prompt-only`: the words
  of each card's rendered text. The file is named by the hash of the
  binary and of the token and emblem files, and holds each card file's
  words under the hash of its text, so a new card costs one file. A
  prompt pack takes 0.6 s where it took 10.
- the mechanics index behind `aky-cards mechanics` and
  `revalidate --mechanic`: the cards using each variant of the syntax
  tree and the scenarios naming them, named by the hash of the card
  files, the scenario files and the binary.

`--no-cache` (any command), or `AKY_CARDS_NO_CACHE=1`, reads everything
as before; the outputs are the same either way.

## Results for a program (`--json`)

`aky-cards gate --json` prints the report as one JSON object: `ok` (the
exit status), `counts` by kind, and `results`: one entry for each
requested card, then one for every other card that isn't a match, then
the compile errors naming nothing that was read. An entry has `name`,
`kind`, `ok`, `source` (the file that was checked) and, by kind,
`message`, `line` (of a parse error), `rendered`, `oracle` and
`first_difference` (the first line at which the two texts part). The
kinds are fixed words:

- `match`, `allowed` (differs, and the card says why);
- `mismatch`, `header_mismatch`, `compile_error`, `not_in_snapshot`;
- `parse_error`: the file declaring the card doesn't parse. This is the
  card's result, not the verdict on an older definition of the same
  name;
- `absent`: no file defines the card;
- `not_checked`: a token, an emblem, or a card with no `oracle_id`;
- `unresolved_definition`: a compile error naming nothing that was read.

## Checking a few cards quickly (`check`)

`aky-cards gate "Name"` reads and compiles every card file to check one
(four seconds, and ten beside a wave). `aky-cards check` runs the gate's
comparison on the cards asked for, parsing and compiling only them and
the tokens and emblems: 0.3 s with `MTG_CARDS_DIR`, 0.14 s on the
built-in files. The full `gate` stays the check of record.

- Targets are card names, or paths of card files ending in `.card` (a
  draft anywhere: its cards are checked from that file whatever else
  defines them). `--all` checks every card and prints what `gate`
  prints. `MTG_CARDS_DIR` is honoured as `gate` honours it.
- A requested card with no `oracle_id` fails (`NO ID`), under `gate`
  too: nothing was compared.
- `--diff` and `--json` are `gate`'s; `--similar N` adds to each failing
  card's JSON entry the `similar` corpus cards (by Oracle text).
- `check --serve` keeps the card files in memory and answers requests
  from standard input, one JSON object a line (`{"names": ["A"],
  "paths": ["drafts/b.card"], "text": "card ...", "all": false,
  "similar": 3}`, every field optional), each with one line holding the
  `--json` report, or `{"ok": false, "error": "..."}`. It reads again
  only the files that changed since the last request, and keeps the
  Oracle index and the parsed tokens: 35 ms a request on the built-in
  files, 0.15 s with `MTG_CARDS_DIR` (it looks at every file's time and
  size).

## Template provenance

`aky-cards author --write` records what each card it writes was written
with in `data/provenance/` (committed): `template-authored.tsv` has a row
a card (the ids of the author's sentence rules that wrote part of it, how
many of its lines came from the corpus index, and the corpus cards those
statements were taken from), `templates.tsv` each rule id's pattern. An
id ending in `?` wrote something while the card was authored that the
file doesn't hold word for word. Only the sentence rules and the corpus
index are recorded: a line written by the author's other code (keyword
lines, digs, trigger heads) names no rule.

- `aky-cards provenance` lists the rules by cards written;
  `aky-cards provenance "Name"...` shows cards' rows.
- `aky-cards provenance --backfill` rebuilds the index from the corpus:
  each card the author writes today exactly as its file reads gets a
  `template-reproducible` row (the author sees the card itself in the
  corpus, so a line of its own that no rule covers counts as a corpus
  line, not as another card's). Rows recorded at writing (`template`)
  are kept. Run it after a wave's merges (two minutes).

## Revalidating a template's cards

`aky-cards revalidate` reruns the checks on the cards related to a
template when it changes or is found wrong.

- Choose the cards with `--template <id or part of the pattern>`,
  `--derived-from "Card"`, `--statement <regex>` (every card a line of
  whose file matches, however it was authored), `--mechanic <mechanic>`
  (every card whose definition uses it, as `aky-cards mechanics` finds
  them: `Effect::Dig`, `Dig`, `first strike`) or by name; `--list` only
  lists them.
- It gates them as `check` does, then writes each template-authored one
  again with the author as it is now, against the corpus without the
  chosen cards: `CHANGED` when the author writes another file,
  `UNAUTHORED` when it writes none (the rule no longer covers the card,
  or a line of it is known only from the chosen cards).
- `--scenarios scenarios` also runs the scenario files naming a chosen
  card, eight files at a time (`--jobs N` or `AKY_JOBS`, as
  `aky scenario`).
- It fails on a gate or scenario failure; a changed file is reported,
  not failed. `--diff` shows the texts, `--json` prints it all.

## Updating the availability figures

After a wave is merged, run `aky-cards report --readme`: it runs every
scenario and rewrites the generated parts of the main README. Run
`aky-cards sets` first when a new set is out. `aky-cards report --cards
FILE` lists each card with what the scenarios show about it; `none` marks
the cards no scenario uses.
