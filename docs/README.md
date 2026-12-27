# Documentation

New to the code? Read the [architecture overview](architecture/overview.md), then the guide for what you want to do.

## Guides

| To | Read |
|---|---|
| Install a release or build from source | [Installing](install.md) |
| Know what you can build on | [What 1.0 keeps stable](stability.md) |
| Add a card | [Adding a card](development/adding-a-card.md) |
| Teach the engine a new effect | [Adding a mechanic](development/adding-a-mechanic.md) |
| Find the code that carries out an effect | [Effect families](architecture/casting-and-resolution.md#effect-families) |
| Run or write tests, or settle a skipped one | [Testing](development/testing.md) |
| Check that a change didn't slow the engine | [Benchmarking](development/benchmarking.md) |
| Write a card file | [Card language](../crates/antikythera-dsl/SYNTAX.md) |
| Write a scenario | [Scenario language](../crates/antikythera-scenario/SYNTAX.md) |
| Rate a language model | [BENCHMARK.md](../BENCHMARK.md) |
| Use the engine from Python | [Python README](../crates/antikythera-py/README.md) |
| Raise card coverage with agents | [Coverage waves](../scripts/coverage/README.md) |

## How it works

| Page | Covers |
|---|---|
| [Overview](architecture/overview.md) | The crates, the main files, and what each check shows |
| [Card compiler](architecture/card-compiler.md) | From card file to engine definition, and the Oracle gate |
| [Casting and resolution](architecture/casting-and-resolution.md) | From an option at priority to its effects |
| [Events](architecture/events.md) | Replacement effects, triggers, state-based actions |
| [Game state](architecture/game-state.md) | Objects, characteristics and the cache |
| [Static analysis](architecture/static-analysis.md) | Facts worked out about cards before a game: every flag, where it is set, and its default |
| [Decisions](architecture/decisions.md) | What players are asked, hidden information, game records |
| [Interfaces](architecture/interfaces.md) | Command line, Python, MCP, review |
| [Card data](architecture/card-data.md) | Scryfall and MTGJSON files |

## Decisions

Why it was built this way:

- [Engine architecture](decisions/engine-architecture.md)
- [Card language and coverage](decisions/card-language.md)
- [The interface to players](decisions/player-interface.md)
- [Payment by hand](decisions/payment-by-hand.md)
- [Loops](decisions/loops.md)
- [Matches](decisions/matches.md)
- [Performance](decisions/performance.md)
- [Releases](decisions/release.md)

## Status and plans

| Page | Holds |
|---|---|
| [Known issues](../KNOWN-ISSUES.md) | Defects: what the engine, card language, cards and tools get wrong |
| [Coverage backlog](coverage-backlog.md) | Missing coverage: cards not written yet, and what they need |
| [1.0 requirements](v1-requirements.md) | What the release must have |
| [Engineering roadmap](engineering-roadmap.md) | Work on the code itself |
| [Design](../design.md) | Purpose, principles, milestones, open questions |
| [Learning agent](learning-agent-plan.md), [17lands evaluation](17lands-state-evaluation.md) | Proposals |

## History

Records of their dates, not descriptions of the code now:

- [Milestones M0 to M4](history/milestones.md) and [coverage waves](history/coverage-waves.md)
- [Performance log](history/performance-log.md) and [benchmark baseline, 2026-12-23](history/benchmarks/2026-12-23-baseline.md)
- [Card authoring and verification](history/authoring-pipeline.md) and [interfaces](history/interfaces.md), as they were built
- [Design as first written](history/original-design.md)
- [Repository review, 2026-12-23](history/repository-review-2026-12-23.md)
- [What adding one counter effect took, 2026-12-24](history/mechanic-cost-2026-12-24.md), against the Phase 1 baseline
- [Triage of known issues, 2026-12-18](history/known-issues-triage-2026-12-18.md)
