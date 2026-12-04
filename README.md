# Antikythera

Antikythera is a high-performance Magic: The Gathering rules engine
written in Rust. Play or simulate two-player games from the command line,
run agents through Python, or let language models play through the Model
Context Protocol (MCP).

- **22,468 cards available** in the engine.
- **20,645 rules-test scenarios** pass, including tests converted from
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
| Pauper | 10,627 of 10,987 | 96.7% |
| Pioneer | 13,500 of 15,378 | 87.8% |
| Modern | 19,679 of 23,010 | 85.5% |
| Historic | 12,975 of 16,359 | 79.3% |
| Timeless | 13,012 of 16,443 | 79.1% |
| Legacy | 22,447 of 32,425 | 69.2% |
| Vintage | 22,467 of 32,495 | 69.1% |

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
| Avatar: The Last Airbender | TLA | 2025-11 | 285 of 286 | 99.7% |
| Marvel's Spider-Man | SPM | 2025-09 | 193 of 193 | 100% |
| Through the Omenpaths | OM1 | 2025-09 | 188 of 188 | 100% |
| Edge of Eternities | EOE | 2025-08 | 266 of 266 | 100% |
| Final Fantasy | FIN | 2025-06 | 312 of 312 | 100% |
| Tarkir: Dragonstorm | TDM | 2025-04 | 276 of 276 | 100% |
| Aetherdrift | DFT | 2025-02 | 276 of 276 | 100% |
| Foundations | FDN | 2024-11 | 517 of 517 | 100% |
| Duskmourn: House of Horror | DSK | 2024-09 | 275 of 276 | 99.6% |
| Bloomburrow | BLB | 2024-08 | 279 of 279 | 100% |
| Outlaws of Thunder Junction | OTJ | 2024-04 | 276 of 276 | 100% |
| The Big Score | BIG | 2024-04 | 30 of 30 | 100% |
| Murders at Karlov Manor | MKM | 2024-02 | 278 of 279 | 99.6% |
| The Lost Caverns of Ixalan | LCI | 2023-11 | 290 of 291 | 99.7% |
| Wilds of Eldraine | WOE | 2023-09 | 280 of 281 | 99.6% |
| March of the Machine: The Aftermath | MAT | 2023-05 | 22 of 50 | 44.0% |
| March of the Machine | MOM | 2023-04 | 223 of 296 | 75.3% |
| Phyrexia: All Will Be One | ONE | 2023-02 | 210 of 271 | 77.5% |
| The Brothers' War | BRO | 2022-11 | 235 of 280 | 83.9% |
| Dominaria United | DMU | 2022-09 | 203 of 271 | 74.9% |
| Streets of New Capenna | SNC | 2022-04 | 202 of 266 | 75.9% |
| Kamigawa: Neon Dynasty | NEO | 2022-02 | 215 of 287 | 74.9% |
| Innistrad: Crimson Vow | VOW | 2021-11 | 212 of 272 | 77.9% |
| Innistrad: Midnight Hunt | MID | 2021-09 | 217 of 272 | 79.8% |
| Adventures in the Forgotten Realms | AFR | 2021-07 | 183 of 266 | 68.8% |
| Strixhaven: School of Mages | STX | 2021-04 | 212 of 280 | 75.7% |
| Kaldheim | KHM | 2021-02 | 218 of 305 | 71.5% |
| Zendikar Rising | ZNR | 2020-09 | 212 of 270 | 78.5% |
| Core Set 2021 | M21 | 2020-07 | 251 of 285 | 88.1% |
| Ikoria: Lair of Behemoths | IKO | 2020-04 | 176 of 265 | 66.4% |
| Theros Beyond Death | THB | 2020-01 | 217 of 273 | 79.5% |
| Throne of Eldraine | ELD | 2019-10 | 235 of 285 | 82.5% |
| Core Set 2020 | M20 | 2019-07 | 296 of 329 | 90.0% |
| War of the Spark | WAR | 2019-05 | 205 of 265 | 77.4% |
| Ravnica Allegiance | RNA | 2019-01 | 224 of 268 | 83.6% |
| Guilds of Ravnica | GRN | 2018-10 | 238 of 268 | 88.8% |
| Core Set 2019 | M19 | 2018-07 | 265 of 299 | 88.6% |
| Dominaria | DOM | 2018-04 | 225 of 265 | 84.9% |
| Rivals of Ixalan | RIX | 2018-01 | 174 of 205 | 84.9% |
| Ixalan | XLN | 2017-09 | 257 of 274 | 93.8% |
| Hour of Devastation | HOU | 2017-07 | 170 of 199 | 85.4% |
| Amonkhet | AKH | 2017-04 | 243 of 272 | 89.3% |
| Aether Revolt | AER | 2017-01 | 167 of 194 | 86.1% |
| Kaladesh | KLD | 2016-09 | 235 of 264 | 89.0% |
| Eldritch Moon | EMN | 2016-07 | 178 of 208 | 85.6% |
| Shadows over Innistrad | SOI | 2016-04 | 246 of 287 | 85.7% |
| Oath of the Gatewatch | OGW | 2016-01 | 166 of 183 | 90.7% |
| Battle for Zendikar | BFZ | 2015-10 | 232 of 254 | 91.3% |
| Magic Origins | ORI | 2015-07 | 239 of 273 | 87.5% |
| Dragons of Tarkir | DTK | 2015-03 | 221 of 254 | 87.0% |
| Fate Reforged | FRF | 2015-01 | 148 of 180 | 82.2% |
| Khans of Tarkir | KTK | 2014-09 | 226 of 254 | 89.0% |
| Magic 2015 | M15 | 2014-07 | 241 of 269 | 89.6% |
| Journey into Nyx | JOU | 2014-05 | 144 of 165 | 87.3% |
| Born of the Gods | BNG | 2014-02 | 142 of 165 | 86.1% |
| Theros | THS | 2013-09 | 211 of 234 | 90.2% |
| Magic 2014 | M14 | 2013-07 | 210 of 234 | 89.7% |
| Dragon's Maze | DGM | 2013-05 | 125 of 156 | 80.1% |
| Gatecrash | GTC | 2013-02 | 216 of 249 | 86.7% |
| Return to Ravnica | RTR | 2012-10 | 230 of 254 | 90.6% |
| Magic 2013 | M13 | 2012-07 | 211 of 234 | 90.2% |
| Avacyn Restored | AVR | 2012-05 | 202 of 234 | 86.3% |
| Dark Ascension | DKA | 2012-02 | 137 of 158 | 86.7% |
| Innistrad | ISD | 2011-09 | 222 of 254 | 87.4% |
| Magic 2012 | M12 | 2011-07 | 207 of 234 | 88.5% |
| New Phyrexia | NPH | 2011-05 | 133 of 170 | 78.2% |
| Mirrodin Besieged | MBS | 2011-02 | 139 of 150 | 92.7% |
| Scars of Mirrodin | SOM | 2010-10 | 207 of 234 | 88.5% |
| Magic 2011 | M11 | 2010-07 | 212 of 234 | 90.6% |
| Rise of the Eldrazi | ROE | 2010-04 | 209 of 233 | 89.7% |
| Worldwake | WWK | 2010-02 | 115 of 145 | 79.3% |
| Zendikar | ZEN | 2009-10 | 199 of 234 | 85.0% |
| Magic 2010 | M10 | 2009-07 | 216 of 234 | 92.3% |
| Alara Reborn | ARB | 2009-04 | 120 of 145 | 82.8% |
| Conflux | CON | 2009-02 | 131 of 145 | 90.3% |
| Shards of Alara | ALA | 2008-10 | 212 of 234 | 90.6% |
| Eventide | EVE | 2008-07 | 147 of 180 | 81.7% |
| Shadowmoor | SHM | 2008-05 | 246 of 286 | 86.0% |
| Morningtide | MOR | 2008-02 | 124 of 150 | 82.7% |
| Lorwyn | LRW | 2007-10 | 248 of 286 | 86.7% |
| Tenth Edition | 10E | 2007-07 | 339 of 368 | 92.1% |
| Future Sight | FUT | 2007-05 | 119 of 180 | 66.1% |
| Planar Chaos | PLC | 2007-02 | 125 of 165 | 75.8% |
| Time Spiral | TSP | 2006-10 | 220 of 286 | 76.9% |
| Time Spiral Timeshifted | TSB | 2006-10 | 93 of 121 | 76.9% |
| Coldsnap | CSP | 2006-07 | 117 of 155 | 75.5% |
| Dissension | DIS | 2006-05 | 138 of 180 | 76.7% |
| Guildpact | GPT | 2006-02 | 140 of 165 | 84.8% |
| Ravnica: City of Guilds | RAV | 2005-10 | 238 of 291 | 81.8% |
| Ninth Edition | 9ED | 2005-07 | 318 of 344 | 92.4% |
| Saviors of Kamigawa | SOK | 2005-06 | 132 of 165 | 80.0% |
| Betrayers of Kamigawa | BOK | 2005-02 | 126 of 165 | 76.4% |
| Champions of Kamigawa | CHK | 2004-10 | 242 of 291 | 83.2% |
| Fifth Dawn | 5DN | 2004-06 | 138 of 165 | 83.6% |
| Darksteel | DST | 2004-02 | 129 of 165 | 78.2% |
| Mirrodin | MRD | 2003-10 | 232 of 291 | 79.7% |
| Eighth Edition | 8ED | 2003-07 | 315 of 342 | 92.1% |
| Scourge | SCG | 2003-05 | 76 of 143 | 53.1% |
| Legions | LGN | 2003-02 | 74 of 145 | 51.0% |
| Onslaught | ONS | 2002-10 | 177 of 335 | 52.8% |
| Judgment | JUD | 2002-05 | 66 of 143 | 46.2% |
| Torment | TOR | 2002-02 | 76 of 143 | 53.1% |
| Odyssey | ODY | 2001-10 | 186 of 335 | 55.5% |
| Apocalypse | APC | 2001-06 | 79 of 143 | 55.2% |
| Seventh Edition | 7ED | 2001-04 | 268 of 335 | 80.0% |
| Planeshift | PLS | 2001-02 | 77 of 143 | 53.8% |
| Invasion | INV | 2000-10 | 191 of 335 | 57.0% |
| Prophecy | PCY | 2000-06 | 63 of 143 | 44.1% |
| Nemesis | NEM | 2000-02 | 75 of 143 | 52.4% |
| Mercadian Masques | MMQ | 1999-10 | 177 of 335 | 52.8% |
| Urza's Destiny | UDS | 1999-06 | 88 of 143 | 61.5% |
| Classic Sixth Edition | 6ED | 1999-04 | 247 of 335 | 73.7% |
| Urza's Legacy | ULG | 1999-02 | 86 of 143 | 60.1% |
| Urza's Saga | USG | 1998-10 | 182 of 335 | 54.3% |
| Exodus | EXO | 1998-06 | 76 of 143 | 53.1% |
| Stronghold | STH | 1998-03 | 82 of 143 | 57.3% |
| Tempest | TMP | 1997-10 | 187 of 335 | 55.8% |
| Weatherlight | WTH | 1997-06 | 85 of 167 | 50.9% |
| Fifth Edition | 5ED | 1997-03 | 296 of 434 | 68.2% |
| Visions | VIS | 1997-02 | 77 of 167 | 46.1% |
| Mirage | MIR | 1996-10 | 156 of 335 | 46.6% |
| Alliances | ALL | 1996-06 | 54 of 144 | 37.5% |
| Homelands | HML | 1995-10 | 58 of 115 | 50.4% |
| Ice Age | ICE | 1995-06 | 178 of 373 | 47.7% |
| Fourth Edition | 4ED | 1995-04 | 244 of 368 | 66.3% |
| Fallen Empires | FEM | 1994-11 | 44 of 102 | 43.1% |
| The Dark | DRK | 1994-08 | 70 of 119 | 58.8% |
| Summer Magic / Edgar | SUM | 1994-06 | 194 of 296 | 65.5% |
| Legends | LEG | 1994-06 | 120 of 310 | 38.7% |
| Revised Edition | 3ED | 1994-04 | 194 of 296 | 65.5% |
| Antiquities | ATQ | 1994-03 | 44 of 85 | 51.8% |
| Arabian Nights | ARN | 1993-12 | 35 of 78 | 44.9% |
| Unlimited Edition | 2ED | 1993-12 | 192 of 292 | 65.8% |
| Limited Edition Beta | LEB | 1993-10 | 192 of 292 | 65.8% |
| Limited Edition Alpha | LEA | 1993-08 | 190 of 290 | 65.5% |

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
