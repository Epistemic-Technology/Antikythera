# Antikythera

Antikythera is a high-performance Magic: The Gathering rules engine
written in Rust. Play or simulate two-player games from the command line,
run agents through Python, or let language models play through the Model
Context Protocol (MCP).

<!-- generated: summary -->
- **29,839 cards available** in the engine.
- **146,861 rules-test scenarios** pass, including tests converted from
  [XMage](https://github.com/magefree/mage).
<!-- end generated -->
- **About 3,800 games per second per core** with random agents on simple
  boards; boards heavy with continuous effects and triggers run slower.
- Built-in agents: random, greedy, and
  [Information Set Monte Carlo Tree Search](https://eprints.whiterose.ac.uk/id/eprint/75048/)
  (IS-MCTS), a search method for games with hidden information. IS-MCTS
  beats greedy 62% to 38%.

See [KNOWN-ISSUES.md](KNOWN-ISSUES.md) for known rules inaccuracies and
the [documentation index](docs/README.md) for how the engine works and how
to add cards, test and benchmark. The
[architecture overview](docs/architecture/overview.md) is a map of the code,
and [Adding a mechanic](docs/development/adding-a-mechanic.md) follows one
effect through it.

## Card availability

The figures below show how many cards are available to play, based on
format legality and set membership in a Scryfall snapshot (2026-12-01).
Availability does not mean every interaction involving a card is correct;
see the rules-test results above and the known issues.

### By format

Share of cards legal in each format that are available in the engine:

<!-- generated: formats -->
| Format | Cards available | |
|---|---:|---:|
| Standard | 5,460 of 5,460 | 100% |
| Pauper | 10,857 of 10,987 | 98.8% |
| Pioneer | 15,377 of 15,378 | 99.9% |
| Modern | 23,010 of 23,010 | 100% |
| Historic | 15,520 of 16,359 | 94.9% |
| Timeless | 15,595 of 16,443 | 94.8% |
| Legacy | 29,807 of 32,425 | 91.9% |
| Vintage | 29,838 of 32,495 | 91.8% |
<!-- end generated -->

Alchemy's digital-only mechanics, Un-sets, and Conspiracy's draft
mechanics are not goals.

### By test evidence

What the passing scenarios show about the cards that have rules text. This
measures use, not correctness: a card that acted in a scenario may have
been there to test another card.

<!-- generated: evidence -->
| Best evidence in a passing scenario | Cards | |
|---|---:|---:|
| Resolved as an instant or sorcery, or an ability was used, triggered or applied | 24,973 | 87.7% |
| On the battlefield only | 3,408 | 12.0% |
| Named only | 61 | 0.2% |
| Not in any scenario | 40 | 0.1% |
<!-- end generated -->

### By set

<!-- generated: sets -->
| Set | Code | Released | Cards available | |
|---|---|---|---:|---:|
| Star Trek | TRK | 2026-11 | 311 of 311 | 100% |
| Reality Fracture | FRA | 2026-10 | 285 of 285 | 100% |
| The Hobbit | HOB | 2026-08 | 193 of 193 | 100% |
| Marvel Super Heroes | MSH | 2026-06 | 281 of 281 | 100% |
| Secrets of Strixhaven | SOS | 2026-04 | 271 of 271 | 100% |
| Teenage Mutant Ninja Turtles | TMT | 2026-03 | 195 of 195 | 100% |
| Lorwyn Eclipsed | ECL | 2026-01 | 273 of 273 | 100% |
| Avatar: The Last Airbender | TLA | 2025-11 | 286 of 286 | 100% |
| Marvel's Spider-Man | SPM | 2025-09 | 193 of 193 | 100% |
| Through the Omenpaths | OM1 | 2025-09 | 188 of 188 | 100% |
| Edge of Eternities | EOE | 2025-08 | 266 of 266 | 100% |
| Final Fantasy | FIN | 2025-06 | 312 of 312 | 100% |
| Tarkir: Dragonstorm | TDM | 2025-04 | 276 of 276 | 100% |
| Aetherdrift | DFT | 2025-02 | 276 of 276 | 100% |
| Foundations | FDN | 2024-11 | 517 of 517 | 100% |
| Duskmourn: House of Horror | DSK | 2024-09 | 276 of 276 | 100% |
| Bloomburrow | BLB | 2024-08 | 279 of 279 | 100% |
| Outlaws of Thunder Junction | OTJ | 2024-04 | 276 of 276 | 100% |
| The Big Score | BIG | 2024-04 | 30 of 30 | 100% |
| Murders at Karlov Manor | MKM | 2024-02 | 279 of 279 | 100% |
| The Lost Caverns of Ixalan | LCI | 2023-11 | 291 of 291 | 100% |
| Wilds of Eldraine | WOE | 2023-09 | 281 of 281 | 100% |
| March of the Machine: The Aftermath | MAT | 2023-05 | 50 of 50 | 100% |
| March of the Machine | MOM | 2023-04 | 296 of 296 | 100% |
| Phyrexia: All Will Be One | ONE | 2023-02 | 271 of 271 | 100% |
| The Brothers' War | BRO | 2022-11 | 280 of 280 | 100% |
| Dominaria United | DMU | 2022-09 | 271 of 271 | 100% |
| Streets of New Capenna | SNC | 2022-04 | 266 of 266 | 100% |
| Kamigawa: Neon Dynasty | NEO | 2022-02 | 287 of 287 | 100% |
| Innistrad: Crimson Vow | VOW | 2021-11 | 272 of 272 | 100% |
| Innistrad: Midnight Hunt | MID | 2021-09 | 272 of 272 | 100% |
| Adventures in the Forgotten Realms | AFR | 2021-07 | 266 of 266 | 100% |
| Strixhaven: School of Mages | STX | 2021-04 | 280 of 280 | 100% |
| Kaldheim | KHM | 2021-02 | 305 of 305 | 100% |
| Zendikar Rising | ZNR | 2020-09 | 270 of 270 | 100% |
| Core Set 2021 | M21 | 2020-07 | 285 of 285 | 100% |
| Ikoria: Lair of Behemoths | IKO | 2020-04 | 263 of 265 | 99.2% |
| Theros Beyond Death | THB | 2020-01 | 273 of 273 | 100% |
| Throne of Eldraine | ELD | 2019-10 | 285 of 285 | 100% |
| Core Set 2020 | M20 | 2019-07 | 329 of 329 | 100% |
| War of the Spark | WAR | 2019-05 | 265 of 265 | 100% |
| Ravnica Allegiance | RNA | 2019-01 | 268 of 268 | 100% |
| Guilds of Ravnica | GRN | 2018-10 | 268 of 268 | 100% |
| Core Set 2019 | M19 | 2018-07 | 299 of 299 | 100% |
| Dominaria | DOM | 2018-04 | 265 of 265 | 100% |
| Rivals of Ixalan | RIX | 2018-01 | 205 of 205 | 100% |
| Ixalan | XLN | 2017-09 | 274 of 274 | 100% |
| Hour of Devastation | HOU | 2017-07 | 199 of 199 | 100% |
| Amonkhet | AKH | 2017-04 | 272 of 272 | 100% |
| Aether Revolt | AER | 2017-01 | 194 of 194 | 100% |
| Kaladesh | KLD | 2016-09 | 264 of 264 | 100% |
| Eldritch Moon | EMN | 2016-07 | 208 of 208 | 100% |
| Shadows over Innistrad | SOI | 2016-04 | 287 of 287 | 100% |
| Oath of the Gatewatch | OGW | 2016-01 | 183 of 183 | 100% |
| Battle for Zendikar | BFZ | 2015-10 | 254 of 254 | 100% |
| Magic Origins | ORI | 2015-07 | 273 of 273 | 100% |
| Dragons of Tarkir | DTK | 2015-03 | 254 of 254 | 100% |
| Fate Reforged | FRF | 2015-01 | 180 of 180 | 100% |
| Khans of Tarkir | KTK | 2014-09 | 254 of 254 | 100% |
| Magic 2015 | M15 | 2014-07 | 269 of 269 | 100% |
| Journey into Nyx | JOU | 2014-05 | 165 of 165 | 100% |
| Born of the Gods | BNG | 2014-02 | 165 of 165 | 100% |
| Theros | THS | 2013-09 | 234 of 234 | 100% |
| Magic 2014 | M14 | 2013-07 | 234 of 234 | 100% |
| Dragon's Maze | DGM | 2013-05 | 156 of 156 | 100% |
| Gatecrash | GTC | 2013-02 | 249 of 249 | 100% |
| Return to Ravnica | RTR | 2012-10 | 254 of 254 | 100% |
| Magic 2013 | M13 | 2012-07 | 234 of 234 | 100% |
| Avacyn Restored | AVR | 2012-05 | 234 of 234 | 100% |
| Dark Ascension | DKA | 2012-02 | 158 of 158 | 100% |
| Innistrad | ISD | 2011-09 | 254 of 254 | 100% |
| Magic 2012 | M12 | 2011-07 | 234 of 234 | 100% |
| New Phyrexia | NPH | 2011-05 | 168 of 170 | 98.8% |
| Mirrodin Besieged | MBS | 2011-02 | 150 of 150 | 100% |
| Scars of Mirrodin | SOM | 2010-10 | 234 of 234 | 100% |
| Magic 2011 | M11 | 2010-07 | 234 of 234 | 100% |
| Rise of the Eldrazi | ROE | 2010-04 | 233 of 233 | 100% |
| Worldwake | WWK | 2010-02 | 145 of 145 | 100% |
| Zendikar | ZEN | 2009-10 | 234 of 234 | 100% |
| Magic 2010 | M10 | 2009-07 | 234 of 234 | 100% |
| Alara Reborn | ARB | 2009-04 | 145 of 145 | 100% |
| Conflux | CON | 2009-02 | 145 of 145 | 100% |
| Shards of Alara | ALA | 2008-10 | 234 of 234 | 100% |
| Eventide | EVE | 2008-07 | 180 of 180 | 100% |
| Shadowmoor | SHM | 2008-05 | 286 of 286 | 100% |
| Morningtide | MOR | 2008-02 | 150 of 150 | 100% |
| Lorwyn | LRW | 2007-10 | 286 of 286 | 100% |
| Tenth Edition | 10E | 2007-07 | 368 of 368 | 100% |
| Future Sight | FUT | 2007-05 | 180 of 180 | 100% |
| Planar Chaos | PLC | 2007-02 | 165 of 165 | 100% |
| Time Spiral | TSP | 2006-10 | 285 of 286 | 99.7% |
| Time Spiral Timeshifted | TSB | 2006-10 | 121 of 121 | 100% |
| Coldsnap | CSP | 2006-07 | 155 of 155 | 100% |
| Dissension | DIS | 2006-05 | 180 of 180 | 100% |
| Guildpact | GPT | 2006-02 | 165 of 165 | 100% |
| Ravnica: City of Guilds | RAV | 2005-10 | 291 of 291 | 100% |
| Ninth Edition | 9ED | 2005-07 | 344 of 344 | 100% |
| Saviors of Kamigawa | SOK | 2005-06 | 165 of 165 | 100% |
| Betrayers of Kamigawa | BOK | 2005-02 | 165 of 165 | 100% |
| Champions of Kamigawa | CHK | 2004-10 | 290 of 291 | 99.7% |
| Fifth Dawn | 5DN | 2004-06 | 165 of 165 | 100% |
| Darksteel | DST | 2004-02 | 163 of 165 | 98.8% |
| Mirrodin | MRD | 2003-10 | 290 of 291 | 99.7% |
| Eighth Edition | 8ED | 2003-07 | 342 of 342 | 100% |
| Scourge | SCG | 2003-05 | 124 of 143 | 86.7% |
| Legions | LGN | 2003-02 | 135 of 145 | 93.1% |
| Onslaught | ONS | 2002-10 | 303 of 335 | 90.4% |
| Judgment | JUD | 2002-05 | 127 of 143 | 88.8% |
| Torment | TOR | 2002-02 | 127 of 143 | 88.8% |
| Odyssey | ODY | 2001-10 | 299 of 335 | 89.3% |
| Apocalypse | APC | 2001-06 | 121 of 143 | 84.6% |
| Seventh Edition | 7ED | 2001-04 | 331 of 335 | 98.8% |
| Planeshift | PLS | 2001-02 | 120 of 143 | 83.9% |
| Invasion | INV | 2000-10 | 294 of 335 | 87.8% |
| Prophecy | PCY | 2000-06 | 123 of 143 | 86.0% |
| Nemesis | NEM | 2000-02 | 132 of 143 | 92.3% |
| Mercadian Masques | MMQ | 1999-10 | 300 of 335 | 89.6% |
| Urza's Destiny | UDS | 1999-06 | 133 of 143 | 93.0% |
| Classic Sixth Edition | 6ED | 1999-04 | 315 of 335 | 94.0% |
| Urza's Legacy | ULG | 1999-02 | 133 of 143 | 93.0% |
| Urza's Saga | USG | 1998-10 | 293 of 335 | 87.5% |
| Exodus | EXO | 1998-06 | 117 of 143 | 81.8% |
| Stronghold | STH | 1998-03 | 126 of 143 | 88.1% |
| Tempest | TMP | 1997-10 | 295 of 335 | 88.1% |
| Weatherlight | WTH | 1997-06 | 146 of 167 | 87.4% |
| Fifth Edition | 5ED | 1997-03 | 387 of 434 | 89.2% |
| Visions | VIS | 1997-02 | 134 of 167 | 80.2% |
| Mirage | MIR | 1996-10 | 270 of 335 | 80.6% |
| Alliances | ALL | 1996-06 | 95 of 144 | 66.0% |
| Homelands | HML | 1995-10 | 102 of 115 | 88.7% |
| Ice Age | ICE | 1995-06 | 294 of 373 | 78.8% |
| Fourth Edition | 4ED | 1995-04 | 325 of 368 | 88.3% |
| Fallen Empires | FEM | 1994-11 | 80 of 102 | 78.4% |
| The Dark | DRK | 1994-08 | 94 of 119 | 79.0% |
| Summer Magic / Edgar | SUM | 1994-06 | 258 of 296 | 87.2% |
| Legends | LEG | 1994-06 | 214 of 310 | 69.0% |
| Revised Edition | 3ED | 1994-04 | 258 of 296 | 87.2% |
| Antiquities | ATQ | 1994-03 | 65 of 85 | 76.5% |
| Arabian Nights | ARN | 1993-12 | 56 of 78 | 71.8% |
| Unlimited Edition | 2ED | 1993-12 | 251 of 292 | 86.0% |
| Limited Edition Beta | LEB | 1993-10 | 251 of 292 | 86.0% |
| Limited Edition Alpha | LEA | 1993-08 | 249 of 290 | 85.9% |
<!-- end generated -->

## Installing

[Installing Antikythera](docs/install.md) covers the release downloads
(Linux, macOS and Windows), the Python wheels, and connecting an MCP
client. There is no release yet, so for now build from source. From the
repository root, with [rustup](https://rustup.rs) installed:

```
cargo build --release --workspace
export PATH="$PWD/target/release:$PATH"
```

[What 1.0 keeps stable](docs/stability.md) says which interfaces you can
build on.

## Using the engine

**Command line.** Simulate, play, and inspect:

```
aky sim --deck1 mono-red --deck2 mono-green --games 1000
aky sim --agent1 mcts --agent2 greedy --games 100
aky sim --best-of 3 --games 100          # matches, with sideboarding
aky sim --deck1 random:7 --deck2 random:8 # random two-color decks
aky play --deck mono-red --opponent mono-green
aky scenario # run the rules-test corpus
```

**Python.** `crates/antikythera-py` provides the engine, batch simulation, and a
PettingZoo environment (see [its README](crates/antikythera-py/README.md)):

```
uv venv && uv pip install maturin pettingzoo gymnasium numpy
.venv/bin/maturin develop --release -m crates/antikythera-py/Cargo.toml
.venv/bin/python -c "import antikythera as me; print(me.simulate_batch('mono-red', 'mono-green', games=200))"
```

**MCP.** `aky-mcp` serves games to language models over stdio or
streamable HTTP. A client starts a game with `new_game` and plays with
`act`; every option offered is legal. `.mcp.json` registers the built
binary for Claude Code in this repo.

```
aky-mcp # stdio
aky-mcp --http 127.0.0.1:8765 # http://127.0.0.1:8765/mcp
```

**Reviewing games.** `aky-review show` serves a playback page for
recorded games (the board, each decision and its options, a model's
reasoning where recorded) and matches (the score, the sideboarding
between games, and each game):

```
aky sim --games 10 --agent1 greedy --record-dir data/games
aky sim --best-of 3 --games 5 --agent1 greedy --record-dir data/games
aky-review show
```

**Benchmarking models.** `aky-bench` plays a language model against the
built-in agents in mirrored pairs and on win-this-turn puzzles, and fits
Elo ratings anchored on the greedy agent; see [BENCHMARK.md](BENCHMARK.md).


## Acknowledgments

Antikythera builds on work by the Magic engine and tooling community:

- [Scryfall](https://scryfall.com/docs/api) and [MTGJSON](https://mtgjson.com)
  provide card data used by the project.
- [XMage](https://github.com/magefree/mage) provides card tests that we
  convert into rules-test scenarios.
- [Forge](https://github.com/Card-Forge/forge) demonstrated that a
  card-by-card scripting approach can scale to a large card pool. Its
  GPL-licensed scripts and code are not used in Antikythera.
- [Argentum Engine](https://github.com/wingedsheep/argentum-engine)'s
  card-text work inspired our approach to checking card definitions.
- [mage-bench](https://github.com/GregorStocks/mage-bench) is prior work
  on benchmarking language models playing Magic.

For a broader survey of related engines and research, see
[design.md](design.md#2-landscape-what-the-research-found).

## Licence

Code, card DSL files, scenario tests, and documentation are MIT licensed;
see [LICENSE](LICENSE). Card names, Oracle text, rulings, and the
Comprehensive Rules are the property of Wizards of the Coast and are not
covered by that licence.

Scryfall data is used under its API terms (this project is free, does not
gate access to card data, and does not repackage or proxy Scryfall's
database). MTGJSON data and the converted XMage tests are MIT licensed;
XMage test copyright belongs to its contributors.

Antikythera is unofficial Fan Content permitted under the Fan Content
Policy. Not approved/endorsed by Wizards. Portions of the materials used
are property of Wizards of the Coast. ©Wizards of the Coast LLC.
