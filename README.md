# Antikythera

Antikythera is a high-performance Magic: The Gathering rules engine
written in Rust. Play or simulate two-player games from the command line,
run agents through Python, or let language models play through the Model
Context Protocol (MCP).

- **25,506 cards available** in the engine.
- **26,779 rules-test scenarios** pass, including tests converted from
  [XMage](https://github.com/magefree/mage).
- **About 3,800 games per second per core** with random agents on simple
  boards; boards heavy with continuous effects and triggers run slower.
- Built-in agents: random, greedy, and
  [Information Set Monte Carlo Tree Search](https://eprints.whiterose.ac.uk/id/eprint/75048/)
  (IS-MCTS), a search method for games with hidden information. IS-MCTS
  beats greedy 62% to 38%.

See [KNOWN-ISSUES.md](KNOWN-ISSUES.md) for known rules inaccuracies and
[design.md](design.md) for the architecture and roadmap.

## Card availability

The figures below show how many cards are available to play, based on
format legality and set membership in a Scryfall snapshot (2026-12-01).
Availability does not mean every interaction involving a card is correct;
see the rules-test results above and the known issues.

### By format

Share of cards legal in each format that are available in the engine:

| Format | Cards available | |
|---|---:|---:|
| Standard | 5,460 of 5,460 | 100% |
| Pauper | 10,740 of 10,987 | 97.8% |
| Pioneer | 14,840 of 15,378 | 96.5% |
| Modern | 22,028 of 23,010 | 95.7% |
| Historic | 14,542 of 16,359 | 88.9% |
| Timeless | 14,596 of 16,443 | 88.8% |
| Legacy | 25,478 of 32,425 | 78.6% |
| Vintage | 25,505 of 32,495 | 78.5% |

Alchemy's digital-only mechanics, Un-sets, and Conspiracy's draft
mechanics are not goals.

### By set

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
| March of the Machine: The Aftermath | MAT | 2023-05 | 39 of 50 | 78.0% |
| March of the Machine | MOM | 2023-04 | 266 of 296 | 89.9% |
| Phyrexia: All Will Be One | ONE | 2023-02 | 251 of 271 | 92.6% |
| The Brothers' War | BRO | 2022-11 | 260 of 280 | 92.9% |
| Dominaria United | DMU | 2022-09 | 256 of 271 | 94.5% |
| Streets of New Capenna | SNC | 2022-04 | 242 of 266 | 91.0% |
| Kamigawa: Neon Dynasty | NEO | 2022-02 | 265 of 287 | 92.3% |
| Innistrad: Crimson Vow | VOW | 2021-11 | 256 of 272 | 94.1% |
| Innistrad: Midnight Hunt | MID | 2021-09 | 252 of 272 | 92.6% |
| Adventures in the Forgotten Realms | AFR | 2021-07 | 238 of 266 | 89.5% |
| Strixhaven: School of Mages | STX | 2021-04 | 251 of 280 | 89.6% |
| Kaldheim | KHM | 2021-02 | 277 of 305 | 90.8% |
| Zendikar Rising | ZNR | 2020-09 | 254 of 270 | 94.1% |
| Core Set 2021 | M21 | 2020-07 | 279 of 285 | 97.9% |
| Ikoria: Lair of Behemoths | IKO | 2020-04 | 240 of 265 | 90.6% |
| Theros Beyond Death | THB | 2020-01 | 261 of 273 | 95.6% |
| Throne of Eldraine | ELD | 2019-10 | 272 of 285 | 95.4% |
| Core Set 2020 | M20 | 2019-07 | 321 of 329 | 97.6% |
| War of the Spark | WAR | 2019-05 | 244 of 265 | 92.1% |
| Ravnica Allegiance | RNA | 2019-01 | 260 of 268 | 97.0% |
| Guilds of Ravnica | GRN | 2018-10 | 259 of 268 | 96.6% |
| Core Set 2019 | M19 | 2018-07 | 292 of 299 | 97.7% |
| Dominaria | DOM | 2018-04 | 257 of 265 | 97.0% |
| Rivals of Ixalan | RIX | 2018-01 | 198 of 205 | 96.6% |
| Ixalan | XLN | 2017-09 | 267 of 274 | 97.4% |
| Hour of Devastation | HOU | 2017-07 | 190 of 199 | 95.5% |
| Amonkhet | AKH | 2017-04 | 261 of 272 | 96.0% |
| Aether Revolt | AER | 2017-01 | 188 of 194 | 96.9% |
| Kaladesh | KLD | 2016-09 | 257 of 264 | 97.3% |
| Eldritch Moon | EMN | 2016-07 | 197 of 208 | 94.7% |
| Shadows over Innistrad | SOI | 2016-04 | 275 of 287 | 95.8% |
| Oath of the Gatewatch | OGW | 2016-01 | 180 of 183 | 98.4% |
| Battle for Zendikar | BFZ | 2015-10 | 252 of 254 | 99.2% |
| Magic Origins | ORI | 2015-07 | 266 of 273 | 97.4% |
| Dragons of Tarkir | DTK | 2015-03 | 251 of 254 | 98.8% |
| Fate Reforged | FRF | 2015-01 | 176 of 180 | 97.8% |
| Khans of Tarkir | KTK | 2014-09 | 247 of 254 | 97.2% |
| Magic 2015 | M15 | 2014-07 | 264 of 269 | 98.1% |
| Journey into Nyx | JOU | 2014-05 | 159 of 165 | 96.4% |
| Born of the Gods | BNG | 2014-02 | 159 of 165 | 96.4% |
| Theros | THS | 2013-09 | 229 of 234 | 97.9% |
| Magic 2014 | M14 | 2013-07 | 227 of 234 | 97.0% |
| Dragon's Maze | DGM | 2013-05 | 144 of 156 | 92.3% |
| Gatecrash | GTC | 2013-02 | 241 of 249 | 96.8% |
| Return to Ravnica | RTR | 2012-10 | 247 of 254 | 97.2% |
| Magic 2013 | M13 | 2012-07 | 229 of 234 | 97.9% |
| Avacyn Restored | AVR | 2012-05 | 224 of 234 | 95.7% |
| Dark Ascension | DKA | 2012-02 | 151 of 158 | 95.6% |
| Innistrad | ISD | 2011-09 | 246 of 254 | 96.9% |
| Magic 2012 | M12 | 2011-07 | 227 of 234 | 97.0% |
| New Phyrexia | NPH | 2011-05 | 159 of 170 | 93.5% |
| Mirrodin Besieged | MBS | 2011-02 | 148 of 150 | 98.7% |
| Scars of Mirrodin | SOM | 2010-10 | 226 of 234 | 96.6% |
| Magic 2011 | M11 | 2010-07 | 227 of 234 | 97.0% |
| Rise of the Eldrazi | ROE | 2010-04 | 228 of 233 | 97.9% |
| Worldwake | WWK | 2010-02 | 139 of 145 | 95.9% |
| Zendikar | ZEN | 2009-10 | 233 of 234 | 99.6% |
| Magic 2010 | M10 | 2009-07 | 228 of 234 | 97.4% |
| Alara Reborn | ARB | 2009-04 | 141 of 145 | 97.2% |
| Conflux | CON | 2009-02 | 142 of 145 | 97.9% |
| Shards of Alara | ALA | 2008-10 | 229 of 234 | 97.9% |
| Eventide | EVE | 2008-07 | 175 of 180 | 97.2% |
| Shadowmoor | SHM | 2008-05 | 273 of 286 | 95.5% |
| Morningtide | MOR | 2008-02 | 143 of 150 | 95.3% |
| Lorwyn | LRW | 2007-10 | 276 of 286 | 96.5% |
| Tenth Edition | 10E | 2007-07 | 360 of 368 | 97.8% |
| Future Sight | FUT | 2007-05 | 160 of 180 | 88.9% |
| Planar Chaos | PLC | 2007-02 | 151 of 165 | 91.5% |
| Time Spiral | TSP | 2006-10 | 263 of 286 | 92.0% |
| Time Spiral Timeshifted | TSB | 2006-10 | 110 of 121 | 90.9% |
| Coldsnap | CSP | 2006-07 | 137 of 155 | 88.4% |
| Dissension | DIS | 2006-05 | 165 of 180 | 91.7% |
| Guildpact | GPT | 2006-02 | 161 of 165 | 97.6% |
| Ravnica: City of Guilds | RAV | 2005-10 | 269 of 291 | 92.4% |
| Ninth Edition | 9ED | 2005-07 | 338 of 344 | 98.3% |
| Saviors of Kamigawa | SOK | 2005-06 | 156 of 165 | 94.5% |
| Betrayers of Kamigawa | BOK | 2005-02 | 151 of 165 | 91.5% |
| Champions of Kamigawa | CHK | 2004-10 | 271 of 291 | 93.1% |
| Fifth Dawn | 5DN | 2004-06 | 158 of 165 | 95.8% |
| Darksteel | DST | 2004-02 | 150 of 165 | 90.9% |
| Mirrodin | MRD | 2003-10 | 268 of 291 | 92.1% |
| Eighth Edition | 8ED | 2003-07 | 336 of 342 | 98.2% |
| Scourge | SCG | 2003-05 | 84 of 143 | 58.7% |
| Legions | LGN | 2003-02 | 83 of 145 | 57.2% |
| Onslaught | ONS | 2002-10 | 195 of 335 | 58.2% |
| Judgment | JUD | 2002-05 | 75 of 143 | 52.4% |
| Torment | TOR | 2002-02 | 85 of 143 | 59.4% |
| Odyssey | ODY | 2001-10 | 205 of 335 | 61.2% |
| Apocalypse | APC | 2001-06 | 90 of 143 | 62.9% |
| Seventh Edition | 7ED | 2001-04 | 283 of 335 | 84.5% |
| Planeshift | PLS | 2001-02 | 87 of 143 | 60.8% |
| Invasion | INV | 2000-10 | 199 of 335 | 59.4% |
| Prophecy | PCY | 2000-06 | 70 of 143 | 49.0% |
| Nemesis | NEM | 2000-02 | 81 of 143 | 56.6% |
| Mercadian Masques | MMQ | 1999-10 | 197 of 335 | 58.8% |
| Urza's Destiny | UDS | 1999-06 | 100 of 143 | 69.9% |
| Classic Sixth Edition | 6ED | 1999-04 | 256 of 335 | 76.4% |
| Urza's Legacy | ULG | 1999-02 | 97 of 143 | 67.8% |
| Urza's Saga | USG | 1998-10 | 200 of 335 | 59.7% |
| Exodus | EXO | 1998-06 | 79 of 143 | 55.2% |
| Stronghold | STH | 1998-03 | 91 of 143 | 63.6% |
| Tempest | TMP | 1997-10 | 201 of 335 | 60.0% |
| Weatherlight | WTH | 1997-06 | 92 of 167 | 55.1% |
| Fifth Edition | 5ED | 1997-03 | 312 of 434 | 71.9% |
| Visions | VIS | 1997-02 | 86 of 167 | 51.5% |
| Mirage | MIR | 1996-10 | 170 of 335 | 50.7% |
| Alliances | ALL | 1996-06 | 59 of 144 | 41.0% |
| Homelands | HML | 1995-10 | 64 of 115 | 55.7% |
| Ice Age | ICE | 1995-06 | 192 of 373 | 51.5% |
| Fourth Edition | 4ED | 1995-04 | 263 of 368 | 71.5% |
| Fallen Empires | FEM | 1994-11 | 49 of 102 | 48.0% |
| The Dark | DRK | 1994-08 | 74 of 119 | 62.2% |
| Summer Magic / Edgar | SUM | 1994-06 | 205 of 296 | 69.3% |
| Legends | LEG | 1994-06 | 141 of 310 | 45.5% |
| Revised Edition | 3ED | 1994-04 | 205 of 296 | 69.3% |
| Antiquities | ATQ | 1994-03 | 50 of 85 | 58.8% |
| Arabian Nights | ARN | 1993-12 | 35 of 78 | 44.9% |
| Unlimited Edition | 2ED | 1993-12 | 201 of 292 | 68.8% |
| Limited Edition Beta | LEB | 1993-10 | 201 of 292 | 68.8% |
| Limited Edition Alpha | LEA | 1993-08 | 199 of 290 | 68.6% |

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
