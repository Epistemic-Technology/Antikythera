# Coverage wave process notes

Lessons from past waves that `scripts/coverage/README.md` does not
already hold.

## Launching and budget

- Start as early as the points left need. A build agent takes one to
  two hours, so points left with an hour to go can only be spent on
  agents that do not build. One wave started 65 minutes before the
  weekly reset and lost about 10 of 26 points.
- Budget about 0.8 points of the week for each Opus build agent, all
  in (310 to 565k tokens). A Sonnet batch of 40 cards takes 185 to
  275k tokens.
- The limit on builds (`CLAUDE.md`) does not bound card agents, scenario
  testers or auditors, which build nothing. Their limit is memory: each gate process holds about 640 MB,
  and about fifty at once filled the swap. The frozen binaries sit
  behind a wrapper that runs at most twelve at a time; keep it.
- Give every helper or batch agent its own scratch directory, and back
  up the lists as soon as they exist. Two partition agents wrote
  scripts of the same name into one directory and one deleted the
  other's lists while agents were starting; batches sharing `agents/`
  overwrote each other's helpers and one appended junk to another's
  report. The session scratchpad is shared too: agents that used it
  overwrote each other's files.
- Tell each agent to create its own worktree and give its absolute path
  in the prompt. One agent inherited the lead's directory instead.
- Run one bug agent at a time and start it early. Three engine faults
  were each fixed twice by bug-fixing agents working in parallel.
- Do not share the main checkout's `target/` with a scratch worktree.
  A build script left pointing at a deleted worktree embeds an empty
  card pool until `cargo clean -p antikythera-dsl`.
- Seven build agents share two build slots (a two-lock wrapper that also
  waits while free memory is under 9 GB). Even so, agents waited 20 to 25
  minutes for a build, so the release build is the bottleneck: have
  agents iterate on the `iter` profile (`cargo build --profile iter`,
  10 s after a core change against 389 s) and build release once, at
  the end. On 2026-12-25 about a dozen agents shared the two slots
  (`xcargo` for cargo, `xrun` for the full gate and corpus, in the
  wave's state directory), and the lock, not usage, set the pace. Have
  agents batch all their edits before building, and fold the branches
  that are ready into one integration run.
- Known-issue agents split by section work well in parallel with card
  agents. Two of them still fixed the same fault under different
  function names; give each a list of entries, not a section, when two
  sections touch the same code.
- Tell agents not to set a relative `MTG_CARDS_DIR` for `cargo test`:
  it breaks crate tests and hung the MCP play test.
- Grep for a flag bit before assigning it in a prompt. A free-bit list
  kept by hand went stale and a taken `DefFlags` bit was handed out as
  free.

## Agent kinds and what each yields

- Sonnet batches on never-tried cards: 31% to 40% accepted for Modern
  (11 to 21 of 40 a batch), 47% for the Arena pool, 31% for Legacy.
  About a fifth of the cards tried come back as wording near-misses,
  which become the wording agents' lists.
- Opus card agents retrying 30 open cards each against forms added
  since: 0 to 4 cards an agent (1.7 on average). They do not pay in
  cards. Their value is the reports, which partition the rest of the
  wave: in one wave 82 accepted, 48 wrong-meaning or engine faults,
  271 wording near-misses and 1,066 notes naming the missing rule.
- Wording agents: 21 to 47 cards on a first pass, 15 to 27 on a second
  pass over what the first left. Give each a long list. Agents with 90
  lines and about 70 minutes reached about 50 lines and added 11 cards
  each, because every renderer change costs a release rebuild and a
  full gate (about 2.5 minutes); card batches added about 13 cards
  each for the same tokens.
- Feature or rule-group agents: 15 to 51 cards on a first pass, 10 to
  25 on a second pass.
- A bug agent fed the batches' reports added 45 cards in one wave.
- An accepted card whose report has an `ENGINE BUG:` line is a card
  that misbehaves. Give those lines to a bug-fix agent in the same
  wave. One such agent fixed the engine behind 14 accepted cards whose
  agents had dropped a scenario.
- Deep audits are the cheapest way to find engine faults. An auditor
  takes 40 played cards, checks Oracle text and rulings against the
  scenarios and builds nothing; 63 such lists found about 115 engine
  faults. The code locations they report come from reading, and several
  were wrong: the fix agent must verify each before changing it.
- Four rounds of twelve auditors on 2026-12-25 wrote about 10,500
  passing scenarios on about 2,000 cards and found roughly 100 distinct
  engine or runner faults, with no build. Yield rose when they were told
  to test interactions the rules imply but no ruling states: the source
  gone, doubled, the cost increased, copied, two instances.
- Audit new cards after they land. One audit found 12 faults in 114 new
  cards that had all passed the gate and their own scenarios.
- An auditor's reading of a rule can be wrong as well as its code
  location. The fix agent checks the rule and the ruling before it
  changes the engine.
- Audit scenarios can assert a fault as correct. Every assertion must
  follow the Oracle text or a ruling quoted beside it. A fix agent may
  correct a scenario whose setup or result contradicts a rule, in a
  commit of its own that cites the rule.
- A row that replaces the rendered text with the printed text hides
  faults from the gate: about one in fourteen did, and one hid a
  regression. The three tables (`wording.rs`, `printed.rs`,
  `render/phrases.rs`) are closed to new rows.
- Partition agents come first when every card has been tried once: one
  for the `RENDER:` near-misses by kind of difference (about twelve
  lists for 700 lines), one for the other reports by missing rule (ten
  to fifteen groups for 2,000).
- A new set's cards come in groups by mechanic, unlike a format's
  tail, so one round does most of it. Refresh the snapshot (`aky-cards
  ingest`, then `aky-cards legality`), run the gate (an old card's
  Oracle text may have changed), run `author --write` for every format
  (130 of one set's 294 cards), then partition what is left by
  mechanic: six Opus agents took 156 of 162 cards in one round (22 to
  32 each).
- When a wrong-meaning card is fixed, rerun `aky-cards author` for the
  cards written from the same rendered line, including those with
  other colors, types, subtypes, keywords or counter kinds. The
  template author copies statements from corpus cards whose line
  matches, so the wrong form has spread.

## Merging

- Merge each branch as it reports (build, gate, scenarios; about
  twelve minutes). Conflicts then stay at a hunk or two: a
  syntax-table row, a field added to the same struct, an arm added to
  the same match.
- Build before committing a merge. A merge that is textually clean can
  still fail to compile, and agents twice branched from a tip that did
  not build.
- Start new agents from a marker that moves only after a merge has
  built, gated and passed the scenarios. With the marker no agent
  started from a broken tip, though four merges did not build as first
  committed.
- Expect a clean merge not to build when one branch adds a field to
  every triggered ability, delayed trigger or replacement while
  another adds a new one of those, or when two branches define a
  variant of the same name.
- Expect a merge to change another branch's cards. Two branches will
  read the same phrase differently, or a bug fix will refuse a form
  that a wording branch has meanwhile made work. Narrow the rule or
  rename the form.
- Feature groups all append to `card/procedures.rs` and
  `effects/procedures.rs`, so their branches always conflict there. The
  lead merges them one after another, taking both sides.
- Run the combined checks before every landing, even when both branches
  passed alone. Two groups can add the same form, or a parser branch
  that shadows another's. Both happened on 2026-12-25: a "during any
  upkeep" timing added twice, and "you create one or more" swallowing
  "... tokens for the first time each turn".
- Check the counts by hand after merging branches that add a turn
  event, keyword or named counter kind. Three branches each added one
  event and each set `TurnEvent::COUNT` to the same value, which merges
  cleanly and is wrong. `crates/antikythera-core/tests/tables.rs` now
  checks that one; derive a new count, or add it there.
- A branch that changes a shared signature or walk breaks the others
  silently: a new effect that nests effects must be added to the
  shared nested-effects walk, and a new life cost must go through
  `GameState::pay_life`. Tell agents which shared functions changed
  earlier in the wave.
- Build and run the debug CLI on the merged tree every few merges, not
  only at the end. The parser's debug frames once outgrew the main
  thread's stack on the merged tree while every agent's debug run had
  passed on its smaller branch.
- In scenarios, name a token by its description, not its bare name. A
  bare name picks the first definition in file order, so a new token
  named like an old one changes what four earlier scenarios set up.

- A merge can bring back a `KNOWN-ISSUES.md` entry that a fix deleted.
  Three came back on 2026-12-25. After the last merge, look for titles
  that a commit removed and the file still has.

## Final verification

- CI tests the debug profile, whose assertions `iter` and release builds
  leave out. The debug run of `cargo test -p antikythera-scenario --test
  cache_equivalence` is part of every build agent's finish checks, not
  only the lead's. CI also tests the whole workspace: run the simulator
  crate's tests (`antikythera-sim`) too.
- A verify script must stop when its build fails or times out waiting
  for a slot. The old binaries are still there, and every later check
  passes on them.
- A scenario can pass without testing anything when the runner ignores
  part of its script. Unused answers, unoffered modifiers and
  out-of-order `illegal` lines all did, and several such faults were
  fixed on 2026-12-25. `kicked`, `gift` or `sacrificing` on a legal cast
  that doesn't offer it is still ignored (`SYNTAX.md` of the scenario
  crate): assert something only the modifier could cause.
- Run `aky-cards report --readme` with a binary built in the tree whose
  README it should change: it reads the scenarios from, and writes the
  README to, the checkout it was compiled in, not the current directory.
- Faults the debug sweep finds are often older than the wave. The
  random decks change with the card pool, so each wave's sweep reaches
  games no earlier sweep played. Fix them anyway and add a scenario
  for each.
- Most sweep faults have been stale caches: a rule that reads state
  without bumping or looking through a wrapper. Three of three in one
  wave.
- A sweep pair that does not finish in debug is not always a loop.
  Check for token doubling before hunting one; a release build of the
  same pair finishes.
- Recount the `KNOWN-ISSUES.md` table from the entries after every
  merge; hand-merged counts drifted by one. Recompute the backlog's
  table the same way: after one push it listed 101 cards that had
  files and 25 entries with no card left.
- Gate each merge commit on the merged tree's build. Two branches that
  each build can fail together (one added a parameter, the other a
  call).

## Performance checks

- Measure merge by merge in instructions, not games per second:
  `perf stat -e instructions:u` of `--games N+1` less `--games 1`, on
  the mono-red mirror (2,000 games, seed 11) and on the frozen random
  decks `perf/r3.deck` v `perf/r4.deck` (100 games, seed 5). Wall-clock
  A/B at load 20 or more means nothing on this machine.
- Take games-per-second figures only on a quiet machine, pinned, best
  of five. A reading under load said 2,352 against 2,500 where the
  quiet reading was 2,656 against 2,684.
- A card-only merge moves the mirror by under 1k instructions a game,
  and random games by about 10k from codegen and pool jitter. Look at
  any merge that moves more.
- Without a perf agent a wave costs about 2% on the mirror, spread
  thin. Almost all of a wave's cost is usually in one or two merges.
- The usual causes: a check added to a path every object or every
  advance takes (a comparison called out of line per object judged, a
  per-object check on creation), a hot function grown too big to
  inline, and anything that makes more actions snapshot the state.
  `may_need_mid_decision` reads global counts, so one card can make
  every action snapshot; check the snapshot count after adding a
  condition there.
- A flag on `CardPool` is true in every game once one card has the
  ability. Two such flags (a non-mana attack cost, a mana ability used
  from the hand) cost 18% on the mirror in one push: one armed a
  snapshot at every attack, the other sent every failed payability
  check through the ability planner. Gate hot paths on a count of
  cards in the game, kept in `new_object`, and say so in agent briefs.
- A flat instruction count with a slower binary means cache misses and
  branch mispredicts from hot functions carrying rarely used code, or
  a bigger start-up heap. Callgrind will not show it.
- Check that the wins lines and fuzz output are identical to main for
  every perf commit.
