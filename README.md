# Antikythera

Antikythera is a high-performance Magic: The Gathering rules engine
written in Rust. Play or simulate two-player games from the command line,
run agents through Python, or let language models play through the Model
Context Protocol (MCP).

<!-- generated: summary -->
- **26,130 cards available** in the engine.
- **34,399 rules-test scenarios** pass, including tests converted from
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
| Pauper | 10,776 of 10,987 | 98.1% |
| Pioneer | 15,171 of 15,378 | 98.7% |
| Modern | 22,630 of 23,010 | 98.3% |
| Historic | 14,890 of 16,359 | 91.0% |
| Timeless | 14,951 of 16,443 | 90.9% |
| Legacy | 26,099 of 32,425 | 80.5% |
| Vintage | 26,129 of 32,495 | 80.4% |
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
| Resolved as an instant or sorcery, or an ability was used, triggered or applied | 12,995 | 52.4% |
| On the battlefield only | 2,294 | 9.3% |
| Named only | 163 | 0.7% |
| Not in any scenario | 9,343 | 37.7% |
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
| March of the Machine: The Aftermath | MAT | 2023-05 | 42 of 50 | 84.0% |
| March of the Machine | MOM | 2023-04 | 283 of 296 | 95.6% |
| Phyrexia: All Will Be One | ONE | 2023-02 | 261 of 271 | 96.3% |
| The Brothers' War | BRO | 2022-11 | 274 of 280 | 97.9% |
| Dominaria United | DMU | 2022-09 | 265 of 271 | 97.8% |
| Streets of New Capenna | SNC | 2022-04 | 253 of 266 | 95.1% |
| Kamigawa: Neon Dynasty | NEO | 2022-02 | 275 of 287 | 95.8% |
| Innistrad: Crimson Vow | VOW | 2021-11 | 268 of 272 | 98.5% |
| Innistrad: Midnight Hunt | MID | 2021-09 | 264 of 272 | 97.1% |
| Adventures in the Forgotten Realms | AFR | 2021-07 | 253 of 266 | 95.1% |
| Strixhaven: School of Mages | STX | 2021-04 | 264 of 280 | 94.3% |
| Kaldheim | KHM | 2021-02 | 290 of 305 | 95.1% |
| Zendikar Rising | ZNR | 2020-09 | 267 of 270 | 98.9% |
| Core Set 2021 | M21 | 2020-07 | 283 of 285 | 99.3% |
| Ikoria: Lair of Behemoths | IKO | 2020-04 | 256 of 265 | 96.6% |
| Theros Beyond Death | THB | 2020-01 | 267 of 273 | 97.8% |
| Throne of Eldraine | ELD | 2019-10 | 280 of 285 | 98.2% |
| Core Set 2020 | M20 | 2019-07 | 327 of 329 | 99.4% |
| War of the Spark | WAR | 2019-05 | 257 of 265 | 97.0% |
| Ravnica Allegiance | RNA | 2019-01 | 264 of 268 | 98.5% |
| Guilds of Ravnica | GRN | 2018-10 | 265 of 268 | 98.9% |
| Core Set 2019 | M19 | 2018-07 | 294 of 299 | 98.3% |
| Dominaria | DOM | 2018-04 | 264 of 265 | 99.6% |
| Rivals of Ixalan | RIX | 2018-01 | 201 of 205 | 98.0% |
| Ixalan | XLN | 2017-09 | 272 of 274 | 99.3% |
| Hour of Devastation | HOU | 2017-07 | 197 of 199 | 99.0% |
| Amonkhet | AKH | 2017-04 | 271 of 272 | 99.6% |
| Aether Revolt | AER | 2017-01 | 193 of 194 | 99.5% |
| Kaladesh | KLD | 2016-09 | 263 of 264 | 99.6% |
| Eldritch Moon | EMN | 2016-07 | 205 of 208 | 98.6% |
| Shadows over Innistrad | SOI | 2016-04 | 285 of 287 | 99.3% |
| Oath of the Gatewatch | OGW | 2016-01 | 183 of 183 | 100% |
| Battle for Zendikar | BFZ | 2015-10 | 254 of 254 | 100% |
| Magic Origins | ORI | 2015-07 | 270 of 273 | 98.9% |
| Dragons of Tarkir | DTK | 2015-03 | 254 of 254 | 100% |
| Fate Reforged | FRF | 2015-01 | 179 of 180 | 99.4% |
| Khans of Tarkir | KTK | 2014-09 | 254 of 254 | 100% |
| Magic 2015 | M15 | 2014-07 | 267 of 269 | 99.3% |
| Journey into Nyx | JOU | 2014-05 | 163 of 165 | 98.8% |
| Born of the Gods | BNG | 2014-02 | 163 of 165 | 98.8% |
| Theros | THS | 2013-09 | 232 of 234 | 99.1% |
| Magic 2014 | M14 | 2013-07 | 232 of 234 | 99.1% |
| Dragon's Maze | DGM | 2013-05 | 154 of 156 | 98.7% |
| Gatecrash | GTC | 2013-02 | 247 of 249 | 99.2% |
| Return to Ravnica | RTR | 2012-10 | 251 of 254 | 98.8% |
| Magic 2013 | M13 | 2012-07 | 233 of 234 | 99.6% |
| Avacyn Restored | AVR | 2012-05 | 231 of 234 | 98.7% |
| Dark Ascension | DKA | 2012-02 | 156 of 158 | 98.7% |
| Innistrad | ISD | 2011-09 | 250 of 254 | 98.4% |
| Magic 2012 | M12 | 2011-07 | 232 of 234 | 99.1% |
| New Phyrexia | NPH | 2011-05 | 164 of 170 | 96.5% |
| Mirrodin Besieged | MBS | 2011-02 | 149 of 150 | 99.3% |
| Scars of Mirrodin | SOM | 2010-10 | 234 of 234 | 100% |
| Magic 2011 | M11 | 2010-07 | 231 of 234 | 98.7% |
| Rise of the Eldrazi | ROE | 2010-04 | 231 of 233 | 99.1% |
| Worldwake | WWK | 2010-02 | 144 of 145 | 99.3% |
| Zendikar | ZEN | 2009-10 | 233 of 234 | 99.6% |
| Magic 2010 | M10 | 2009-07 | 230 of 234 | 98.3% |
| Alara Reborn | ARB | 2009-04 | 143 of 145 | 98.6% |
| Conflux | CON | 2009-02 | 144 of 145 | 99.3% |
| Shards of Alara | ALA | 2008-10 | 232 of 234 | 99.1% |
| Eventide | EVE | 2008-07 | 177 of 180 | 98.3% |
| Shadowmoor | SHM | 2008-05 | 283 of 286 | 99.0% |
| Morningtide | MOR | 2008-02 | 147 of 150 | 98.0% |
| Lorwyn | LRW | 2007-10 | 284 of 286 | 99.3% |
| Tenth Edition | 10E | 2007-07 | 364 of 368 | 98.9% |
| Future Sight | FUT | 2007-05 | 171 of 180 | 95.0% |
| Planar Chaos | PLC | 2007-02 | 159 of 165 | 96.4% |
| Time Spiral | TSP | 2006-10 | 278 of 286 | 97.2% |
| Time Spiral Timeshifted | TSB | 2006-10 | 117 of 121 | 96.7% |
| Coldsnap | CSP | 2006-07 | 146 of 155 | 94.2% |
| Dissension | DIS | 2006-05 | 174 of 180 | 96.7% |
| Guildpact | GPT | 2006-02 | 164 of 165 | 99.4% |
| Ravnica: City of Guilds | RAV | 2005-10 | 282 of 291 | 96.9% |
| Ninth Edition | 9ED | 2005-07 | 340 of 344 | 98.8% |
| Saviors of Kamigawa | SOK | 2005-06 | 162 of 165 | 98.2% |
| Betrayers of Kamigawa | BOK | 2005-02 | 160 of 165 | 97.0% |
| Champions of Kamigawa | CHK | 2004-10 | 284 of 291 | 97.6% |
| Fifth Dawn | 5DN | 2004-06 | 161 of 165 | 97.6% |
| Darksteel | DST | 2004-02 | 161 of 165 | 97.6% |
| Mirrodin | MRD | 2003-10 | 279 of 291 | 95.9% |
| Eighth Edition | 8ED | 2003-07 | 339 of 342 | 99.1% |
| Scourge | SCG | 2003-05 | 85 of 143 | 59.4% |
| Legions | LGN | 2003-02 | 83 of 145 | 57.2% |
| Onslaught | ONS | 2002-10 | 196 of 335 | 58.5% |
| Judgment | JUD | 2002-05 | 77 of 143 | 53.8% |
| Torment | TOR | 2002-02 | 85 of 143 | 59.4% |
| Odyssey | ODY | 2001-10 | 207 of 335 | 61.8% |
| Apocalypse | APC | 2001-06 | 91 of 143 | 63.6% |
| Seventh Edition | 7ED | 2001-04 | 285 of 335 | 85.1% |
| Planeshift | PLS | 2001-02 | 87 of 143 | 60.8% |
| Invasion | INV | 2000-10 | 200 of 335 | 59.7% |
| Prophecy | PCY | 2000-06 | 70 of 143 | 49.0% |
| Nemesis | NEM | 2000-02 | 82 of 143 | 57.3% |
| Mercadian Masques | MMQ | 1999-10 | 198 of 335 | 59.1% |
| Urza's Destiny | UDS | 1999-06 | 101 of 143 | 70.6% |
| Classic Sixth Edition | 6ED | 1999-04 | 256 of 335 | 76.4% |
| Urza's Legacy | ULG | 1999-02 | 97 of 143 | 67.8% |
| Urza's Saga | USG | 1998-10 | 201 of 335 | 60.0% |
| Exodus | EXO | 1998-06 | 81 of 143 | 56.6% |
| Stronghold | STH | 1998-03 | 93 of 143 | 65.0% |
| Tempest | TMP | 1997-10 | 201 of 335 | 60.0% |
| Weatherlight | WTH | 1997-06 | 93 of 167 | 55.7% |
| Fifth Edition | 5ED | 1997-03 | 313 of 434 | 72.1% |
| Visions | VIS | 1997-02 | 87 of 167 | 52.1% |
| Mirage | MIR | 1996-10 | 170 of 335 | 50.7% |
| Alliances | ALL | 1996-06 | 59 of 144 | 41.0% |
| Homelands | HML | 1995-10 | 64 of 115 | 55.7% |
| Ice Age | ICE | 1995-06 | 193 of 373 | 51.7% |
| Fourth Edition | 4ED | 1995-04 | 265 of 368 | 72.0% |
| Fallen Empires | FEM | 1994-11 | 49 of 102 | 48.0% |
| The Dark | DRK | 1994-08 | 75 of 119 | 63.0% |
| Summer Magic / Edgar | SUM | 1994-06 | 206 of 296 | 69.6% |
| Legends | LEG | 1994-06 | 141 of 310 | 45.5% |
| Revised Edition | 3ED | 1994-04 | 206 of 296 | 69.6% |
| Antiquities | ATQ | 1994-03 | 50 of 85 | 58.8% |
| Arabian Nights | ARN | 1993-12 | 35 of 78 | 44.9% |
| Unlimited Edition | 2ED | 1993-12 | 203 of 292 | 69.5% |
| Limited Edition Beta | LEB | 1993-10 | 203 of 292 | 69.5% |
| Limited Edition Alpha | LEA | 1993-08 | 201 of 290 | 69.3% |
<!-- end generated -->

## Using the engine

Rust 1.88 or later. From the repository root, build the tools and add them
to your shell's path:

```
cargo build --release --workspace
export PATH="$PWD/target/release:$PATH"
```

**Command line.** Simulate, play, and inspect:

```
aky sim --deck1 mono-red --deck2 mono-green --games 1000
aky sim --agent1 mcts --agent2 greedy --games 100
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
reasoning where recorded):

```
aky sim --games 10 --agent1 greedy --record-dir data/games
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
