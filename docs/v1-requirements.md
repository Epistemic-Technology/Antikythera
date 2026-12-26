# Release requirements

Target: 1.0 in January 2027 (December 2026 if it can be managed). 1.1 in
February 2027, in time to simulate Pro Tour Nauctis (Detroit, 26 to 28
February 2027: Nauctis booster draft and Modern Constructed).

Coverage figures are measured against a Scryfall snapshot named in the
release notes. A card is *covered* when it is in the corpus and passes the
Oracle-text gate.

## 1.0

### Card coverage

- [ ] 100% of Standard-legal cards (done at the 2026-12-01 snapshot; hold it
      at the release snapshot)
- [ ] Modern: 100% is the aim. The release goes out at 98% or better, with
      every uncovered card listed by name in the release notes.

### Gameplay

- [x] Deck validation for Standard, Pioneer, Modern, Legacy, Vintage, Pauper,
      Historic and Timeless (`aky deck-check`)
- [ ] Two-player games: a fuzz run over every covered card finishes with no
      panics and no unfinished games
- [ ] Matches: best of three and best of five with sideboards, sideboarding
      between games as a decision, play/draw chosen by the loser of the
      previous game, drawn games, and a cap that ends a game that would not
      end
- [ ] Loop shortcuts (CR 732): the engine detects a loop within a turn. A
      loop no player chose anything in is a draw. In an optional loop the
      player driving it names a number of repetitions, up to 1,000, and the
      engine carries them out; each opponent may accept or name a smaller
      number after which they get priority. A loop whose outcome isn't
      predictable (unknown draws, shuffles, coin flips) is not offered as a
      shortcut

### Correctness

- [ ] No known issue affects normal two-player Modern play. This is a
      judgement made when triaging KNOWN-ISSUES.md, by asking of each open
      entry: is this likely to come up in a real competitive match? Entries
      where the answer is yes are fixed; the rest are named in the release
      notes
- [ ] Every scenario passes. No skipped scenario without a KNOWN-ISSUES.md
      entry that names it.
- [ ] Every applicable XMage test is converted and either passes or is
      adjudicated against the Comprehensive Rules. A test is applicable
      unless it names an uncovered card, exercises XMage's own internals
      (its AI, its test framework, cards built in Java for the test), or is
      multiplayer. A test the converter cannot translate is still
      applicable.
- [ ] A recorded game replays to the same result from its record; the record
      format carries a version

### Interfaces

- [ ] MCP: a model plays a complete match, including sideboarding
- [x] Language models through OpenRouter in `aky-bench`
- [ ] Python: the PettingZoo environment and batch simulation (both work;
      the CI job that tests them has not run yet)
- [ ] TypeSafe's Jev as a player in `aky-bench`, through TypeSafe's own
      API, rated against the built-in agents with cost and latency per game
      recorded. How decisions are put to it is open (design.md §12,
      question 14).
- [x] Built-in agents: random, greedy, IS-MCTS
- [ ] Web review UI: record and play back any game or match

### Release

- [ ] Throughput no lower than 3,500 games per second per core on the
      mono-red mirror
- [ ] Statement of what 1.0 keeps stable: the card language, the scenario
      syntax, the MCP tools, the record format (drafted in
      [stability.md](stability.md); the owner has yet to approve it, and
      matches and loop shortcuts will add decisions, MCP tools and a record
      type to it)
- [ ] Licensing footing settled (design.md §12, question 13)
- [ ] Install and usage documentation; release binaries (written:
      [install.md](install.md) and `.github/workflows/release.yml`. The
      workflow has never run, so no binary or wheel has been built by it.
      Choices to confirm: [Releases](decisions/release.md#for-owner-review))

## 1.1: Pro Tour Nauctis

The event, from the competitor fact sheet: 16 Swiss rounds over two days,
each day three rounds of booster draft then five of Modern; 12 match points
after round 8 to play day two; top 8 single elimination in Modern, best of
five, with the first two games played without sideboarding. One Modern deck
for the whole event, and Modern decklists are open.

Dates: Nauctis releases 5 February 2027; decklists are due 24 February;
play starts 26 February. Card text usually appears in Scryfall during
preview season, before release, so authoring starts from previews and is
checked again against the release snapshot. Everything below that does not
depend on Nauctis is finished and tested on existing sets first.

### Card coverage

- [ ] Every card in Nauctis: The Sunken Realm
- [ ] 100% of Modern at the event's legality date, including Nauctis

### Limited

- [ ] Printing-level set data: rarities and booster contents
- [ ] Seeded booster generation
- [ ] Booster draft with up to eight players, and a pick decision for agents
- [ ] Draft deck validation: built from the drafted pool plus basic lands, at
      least 40 cards
- [ ] Sealed pool generation and deck validation

### Events

- [ ] Tournaments as data: Swiss rounds, a cut on match points, single
      elimination, each stage with its own format
- [ ] Pairings, byes, drops, and tiebreakers (match points, opponents'
      match-win percentage, game-win percentage, opponents' game-win
      percentage)
- [ ] Draft pods formed from standings
- [ ] Early advancement to the top 8 at a set number of match wins
- [ ] Top 8 seeded from the Swiss; the higher seed chooses play or draw in
      game one
- [ ] Open decklists: a player can see the opponent's list between games
- [ ] An event is seeded, saves its state after every match, and resumes
- [ ] A field of Modern decks to enter

### Interfaces

- [ ] MCP: draft, sealed, and deck building
- [ ] Web review UI: play back a draft and browse an event's standings and
      matches

## Not in 1.0 or 1.1

- Arena card pool (about 570 cards beyond Modern's backlog, mostly recent
  Commander products)
- Alchemy and other digital-only cards, Un-sets, Conspiracy draft mechanics
- Multiplayer and Commander
- The public benchmark site
