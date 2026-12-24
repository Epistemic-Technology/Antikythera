# Interfaces: status notes

Notes on the Python bindings, the MCP server and the review tool as they
were built, moved from `design.md` §9. Section numbers refer to
`design.md`. For how they work now, see
[Interfaces](../architecture/interfaces.md).

## Python (§9.1)

Status 2026-11-17 (M4 slice 1): `crates/antikythera-py` is in, built with
maturin into the repo's `.venv` (`uv venv`; see the crate README). The
thin layer: `Engine(deck_a, deck_b, seed)` over deck names or card
lists, `step`, `options` (described), `observation(player)`,
`option_features(max)`, `action_mask(max)`, `describe(player)` (the
dense text with `#n` labels the MCP server will use too),
`view_json`, `clone`, `determinize(player, seed)` (new in `antikythera-core`:
the opponent's hand is redrawn from hand and library together and
libraries are shuffled, identities kept), `record_json` and
`from_record_json`, `Agent(name)` for the built-in agents, and
`simulate_batch` on rayon with the GIL released (19,300 games/s and
9.4M decisions/s over 16 cores on the effect-free decks). The encoders
live in Rust (`encode.rs`): an observation of 1,890 floats (global
scalars, decision kind, 10 hand slots, 24 battlefield slots, 6 stack
slots, 46 features per card: pool id, mana value, types, P/T, tapped,
sick, damage, combat, controller, colors, keywords) and 37 features per
option (kind, source and target card ids, target player, a count, a
cost). `MtgEnv` is the AEC environment, `Discrete(max_options)` with
the mask; it passes PettingZoo's `api_test`. `opponent="greedy"` plays
seat 1 internally for single-agent training. Throughput with a masked
random policy: 40,000 steps/s in one process and 132,000 steps/s on
16 processes, against the M4 target of 10,000. Option lists longer than
`max_options` (128) are rare (none in 20,000 random-deck decisions;
the engine falls back to incremental declaration for large attack and
block sets) and are counted in `env.overflow`. The chance flag is not
implemented: the engine's only chance node is the opening shuffle.

## MCP server (§9.2)

Status 2026-11-17 (M4 slice 2): `crates/antikythera-mcp` is in, on rmcp 3.11
(spec 2026-07-28), serving stdio by default and streamable HTTP with
`--http <addr>` (axum, endpoint `/mcp`). Games live in a table keyed by
a server-minted `game_id`; the caller takes one seat and a built-in
agent (`greedy` by default, or `random`) plays the other between the
caller's decisions, or `opponent: "none"` gives the caller both seats.
Tools: `new_game`, `get_state` (the §9.2 dense text with `#n` labels,
plus the view as JSON in `structuredContent`), `get_decision`
(numbered options, every one legal; also structured), `act` (a number,
the exact option text, or a phrase that picks exactly one option, such
as a `#n` label, a card name, or "pass"; replies with the events the
seat saw and the next decision), `get_log` (events since a cursor,
with hidden information withheld: an opponent's draw is "a card"),
`card_info`, `legal_summary` (options grouped by kind), `get_record`
(the §4.8 record, for the review tool), `end_game`, `list_games`. The
server sends instructions at initialize telling the model the protocol:
new_game, then act with the numbers from the decision it is handed. An
in-process rmcp client plays a whole game through the tools in the
crate's test; a raw JSON-RPC exchange over the stdio binary is the
smoke test. `.mcp.json` at the repo root registers the server for
Claude Code as `cargo run -q --release -p antikythera-mcp`, so the M4
acceptance game can be played from a fresh Claude Code session in the
repo. Rulings are not served (the snapshot lives in `antikythera-cards`'s data
directory, outside the engine); `card_info` gives Oracle text.

## Game review (§9.4)

Status 2026-11-17 (M4 slice 3): `crates/antikythera-review` is in. The store
is a directory of record files with `index.sqlite` beside them
(rusqlite, bundled): `aky-review import <dir>` indexes `*.json`, and
`serve` indexes its own directory on start, so dropping records in is
enough. `aky sim --record-dir` and `aky-mcp --record-dir` write records
there as games finish (the repo's `.mcp.json` passes `data/games`, so
games Claude Code plays appear in the UI). Snapshots come from
re-simulation (`snapshots(pool, record, redact)`): one per recorded
action plus the final state, each with the decision taken (kind, every
legal option, the chosen index), the events since the previous step
(the shared `antikythera_core::event_text` renderer, which the MCP server uses
too), both players' hands unless `?redact=<seat>`, and the §9.2 text.
A game's snapshots are built on first request and cached. Endpoints:
`/api/games?q=`, `/api/games/{id}`, `/api/games/{id}/steps`. The v1
page (`static/index.html`, served from the binary) has the game list
with a filter, the board per step (both players, battlefield with
tapped, attacking, blocking, and summoning-sick marks, lands
summarized, hands, graveyards, exile, the stack with targets), a
timeline with step, next-decision-by-seat, and next-turn controls and
arrow keys, the decision panel with the chosen option highlighted, and
the events. Deviation from the technology paragraph above: v1 is one
static HTML file with plain JavaScript, no build step, so the binary
has no Node dependency at all; SolidJS and Vite are deferred until the
commentary panel and richer filters need component state. Checked in a
browser (Playwright) against six `aky sim` records.

Status 2026-11-29: the page was rewritten for inspecting real games.
`aky-review show [record file | directory | game id]` serves it and
opens a browser, in the manner of `playwright show-report`: no target
lists the store, a file opens that game directly, and a file or
directory outside the store is indexed in memory so nothing is written
beside it. The index is brought up to date on every list request
(`Store::refresh`, by file modification time), so a game recorded while
the server runs appears without a restart. Re-simulation now returns a
`Replay`: a `kind` (only `game` so far; the page picks its timeline and
board by kind, which is where a draft view goes when drafts have a
record), a table of every card the game names (cost, type line,
power/toughness, Oracle text, other faces), and the steps, whose objects
carry their `#n` label, current power and toughness, counters, keywords,
attachment, targets, and a type line when it differs from the printed
one. The endpoint is `/api/games/{id}/replay`. The page shows each card
as text with its cost, a detail panel with the Oracle text and a
Scryfall link, a timeline of every decision (passes and forced choices
hidden by default), step, action, and turn movement on the arrow and
page keys, the whole turn's events with the current step marked, a
model's recorded reasoning and token counts beside its decision, and
marks for what is new in a zone since the step before. The address
carries the game and step (`#g=<id>&s=<n>`).

Status 2026-12-03: tests, and no redaction. The router is in the library
(`antikythera_review::server::router`) so `tests/review` calls the API without a
socket; the tests cover the replay, the store, and the API over three
sim games, and `replay-shape.txt` lists the replay's field paths, which
the page reads by name. The `redact` option is gone from `replay`, the
`/replay` endpoint, and the page: its test showed a seat's view still
listing every option the other seat had, and a reviewer has no use for a
one-seat view. A replay always holds both hands.
