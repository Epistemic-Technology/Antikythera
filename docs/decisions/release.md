# Releases

Why releases are built and versioned the way they are. How to install one is in [Installing](../install.md), and the promises are in [What 1.0 keeps stable](../stability.md). Decided December 2026; the choices under [For owner review](#for-owner-review) are defaults that no one has confirmed.

## A tag builds a draft

Pushing a version tag runs [`release.yml`](../../.github/workflows/release.yml): it runs CI on the tag, builds and tries out every file, and attaches them to a draft. A person publishes it, because the notes need things the workflow can't write: the snapshot date, the uncovered cards and the known issues accepted.

Started by hand, the same workflow builds and tests everything and makes no release. That is the way to rehearse one.

## Each file is tested as shipped

The archive is unpacked in an empty directory and its tools are run there, since a tool that depends on the checkout works everywhere except on a user's machine. Each wheel is installed and the Python tests run against it.

## Native runners, not cross-compiling

Each platform is built on a machine of its kind, so the result can be run before it ships.

## One version number

Cargo, the Python package and the tag must agree or the workflow stops. Game records carry the Cargo version and replay only on the same one, so two builds that play differently must not share a number.

## One wheel per platform, and no source package

The bindings use Python's stable ABI, so one wheel serves every version from 3.10. A source package would lack the card files, which lie outside the Python crate.

## Records are readable, not replayable

A record replays only on the version that made it. Promising more would mean never fixing a rule that changes the options offered. 1.x promises to read old records, and says plainly that it won't replay them.

## For owner review

1. **Platforms.** The requirements name none. Chosen: Linux and macOS on x86-64 and ARM64, and Windows on x86-64. CI has only ever built on Linux.
2. **Oldest systems.** glibc 2.35 for the tools, glibc 2.28 for the wheels, macOS 11. GitHub retires old runner images; `ubuntu-22.04` and `macos-15-intel` will need replacing first.
3. **Which programs ship.** `aky`, `aky-mcp`, `aky-review` and `aky-bench`. `aky-cards` is left out because it works on a checkout.
4. **PyPI.** Not published there. The name `antikythera` belongs to another project, so publishing needs a different package name.
5. **crates.io.** Not published, and the Rust interfaces are not stable.
6. **Signing.** The macOS and Windows programs are unsigned. Signing needs paid developer accounts.
7. **Licence texts.** Archives and wheels carry the project's MIT `LICENSE` and, in the archives, the README with its Wizards notice. The licences of the Rust libraries built in are not included, and many require it. `cargo about` can generate them.
8. **Version number.** Still 0.1.0. Before tagging, raise it in `Cargo.toml`, `Cargo.lock` and `crates/antikythera-py/pyproject.toml`.
9. **Draft release.** A person must publish it. The alternative is to publish on the tag.
10. **Card and scenario languages.** Promised to be additive through 1.x. This is the strictest promise here: a coverage wave could no longer rename or remove a documented form. The looser choice is to promise only that the release notes list such changes.
11. **Python encoding.** Allowed to change in a minor release, so a trained model may not carry over from 1.0 to 1.1.
12. **MCP structured fields.** Promised stable, including the board view `get_state` returns, which mirrors an internal type (`GameView`).
