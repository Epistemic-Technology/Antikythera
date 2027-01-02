# What 1.0 keeps stable

This applies from version 1.0.0. Earlier versions promise nothing.

Versions are numbered `major.minor.patch`. For everything listed as stable below:

- A **patch** release (1.0.1) fixes faults.
- A **minor** release (1.1.0) adds things. What worked before still works.
- Only a **major** release (2.0.0) may remove something or change what it means. The release notes list each such change.

One exception applies throughout: something that contradicts the Magic rules or its own documentation is a fault, and any release may fix it. The release notes say so when a fix changes a stable interface.

| Interface | Stable | Not stable |
|---|---|---|
| [Card language](#card-language) | Documented syntax and its meaning | Undocumented forms, the syntax tree |
| [Scenario language](#scenario-language) | Documented syntax and its meaning | Default choices in unscripted decisions |
| [Command line](#command-line) | `aky`, `aky-mcp` and `aky-review` commands, flags and exit status | Printed text, developer commands |
| [MCP tools](#mcp-tools) | Tool names, arguments and structured fields | Wording of the text |
| [Python](#python) | Exported names, arguments and return types | The numeric encoding |
| [Game and match records](#game-records) | Reading 1.x records | Replaying them on another version |

## Game behaviour is not stable

The same seed, decks and agents can play a different game on another version, including a patch release. Rules fixes, card fixes and new decisions change which options are offered and in what order. Agents may also play differently, and speed may change. To repeat an experiment exactly, use the same version.

## Card language

A card file that uses only the syntax in [SYNTAX.md](../crates/antikythera-dsl/SYNTAX.md) keeps compiling, with the same meaning, throughout 1.x. Minor releases add syntax for new cards.

Not covered:

- A form the compiler accepts but SYNTAX.md doesn't describe.
- The [card-language traps](../KNOWN-ISSUES.md#6-card-language-traps) in the known issues, which are faults to fix.
- The Oracle text a file renders to. It follows Wizards' current wording.
- The card files that ship with the engine. They are rewritten as cards get new wording, and are not a place to look for a fixed definition.

## Scenario language

A scenario file that uses only the syntax in its [SYNTAX.md](../crates/antikythera-scenario/SYNTAX.md) keeps parsing, with the same meaning, throughout 1.x.

A scenario can still start failing when a rules fix changes what the engine does, or when a new decision appears that it doesn't answer. Script every choice a test depends on; what the runner does with an unscripted one may change.

## Command line

Stable: the commands, flags and flag defaults of `aky`, `aky-mcp` and `aky-review`; an exit status of zero for success and nonzero for failure; the names of the built-in agents (`random`, `greedy`, `mcts`, `mcts:<iterations>`, `first`) and decks; and the deck list format that `file:<path>` and `aky deck-check` read.

Not stable:

- The text the commands print. Read a game record instead of parsing it.
- Which cards are in a `random:<seed>` deck. They are drawn from all available cards, so adding a card changes them. Save the list with `aky deck` to keep one.
- `aky bench`, `aky bench-suite`, `aky legality` and `--verify-cache`, which are for developing the engine.
- `aky-bench` and its results files, and `aky-cards`.
- `aky-review`'s JSON API and its index file. The index can be rebuilt from the records.

## MCP tools

Stable: the tools' names and arguments, and the fields of the structured content that `new_game`, `act`, `sideboard`, `get_decision`, `get_state` and `get_log` return. Minor releases may add tools, optional arguments, fields and kinds of decision, so a client should ignore fields it doesn't know and accept decision kinds it hasn't seen.

A match is played with the same tools, and its structured content has a `match` field that a single game's doesn't. Before the first game of a match `get_state` returns `match` and no board.

Not stable: the wording of text results, descriptions and instructions, and the text of options. Pick an option by the number given in the current decision.

## Python

Stable: the names the `antikythera` package exports, their arguments and return types, the keys of the `simulate_batch` result, and the form of `MtgEnv`'s observations (a dictionary with `observation` and `action_mask`). Minor releases may add names, optional arguments and keys. The oldest supported Python version can rise in a minor release.

Not stable: the numbers inside an observation. `OBS_SIZE`, `OPT_SIZE`, `CARD_FEATURES`, `DECISION_KINDS` and `CHOICE_KINDS`, the meaning of each position, and card ids can change in a minor release, though not in a patch release. Read sizes from the constants, and expect to retrain a model for a new minor release. Look cards up by name.

`antikythera._antikythera` is internal.

## Game records

A record is a JSON file that says which format it is in (`format`, 2 at present) and which engine made it (`engine_version`). Throughout 1.x:

- Every release reads the records of earlier 1.x releases.
- A field keeps its name and meaning. New optional fields may appear, so a reader should ignore those it doesn't know.
- A change that an older reader would misunderstand raises `format`.

**Reading a record is not replaying it.** A record stores the number of each option chosen, and those numbers mean the same thing only to the version that made it. `aky replay` therefore refuses a record from any other version, patch releases included. `--best-effort` replays it anyway and reports the first decision that differs. `aky-review` shows a record from another version only if every decision agrees with the record's trace, unless you ask for it anyway. Python's `from_record_json` doesn't check, so use it with the version that made the record.

A **match record** has a `match_format` (1 at present) instead of `format`, and a complete game record for each game in `games`. The same promises hold for it. Its answers between games are kept in words ("bring in Shatter"), and those words are part of the format.

## The Rust crates

The crates are not published and their interfaces can change in any release. To build on them, pin a commit.
