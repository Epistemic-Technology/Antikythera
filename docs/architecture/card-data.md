# Card data

Building and playing need no downloaded data: the card files in `cards/` hold everything the engine uses. Scryfall data is only for writing and checking cards.

| Data | Where | In git |
|---|---|---|
| Card files | [`cards/`](../../cards), one per card | Yes |
| Which data to use: address, date, checksum | [`data/sources.lock`](../../data/sources.lock) | Yes |
| Scryfall cards and rulings | `data/scryfall/` | No |
| MTGJSON lists of types and keywords | `data/mtgjson/` | Yes, since old versions can't be downloaded again |
| Format legality, from the Scryfall data | [`data/formats/legality.tsv`](../../data/formats/legality.tsv) | Yes |
| Comprehensive Rules, by effective date | [`data/cr/`](../../data/cr) | Yes |
| XMage's tests | `data/xmage/` | No; the [converted tests](../development/testing.md#xmages-tests) are |

| Command | Does |
|---|---|
| `aky-cards ingest` | Downloads the newest data and updates the lock file |
| `aky-cards ingest --locked` | Downloads exactly what the lock file names. CI uses this |
| `aky-cards verify` | Checks the files against the lock file |
| `aky-cards legality` | Rewrites the legality table |
| `aky-cards stats` | Counts the cards in each format |

The code is in [`crates/antikythera-cards`](../../crates/antikythera-cards/src/lib.rs).
