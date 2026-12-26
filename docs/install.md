# Installing Antikythera

Release files are on the [releases page](https://github.com/Epistemic-Technology/Antikythera/releases). There are none before 1.0; until then, [build from source](#building-from-source).

## Command-line tools

Download the archive for your system. `<version>` is the release, such as `1.0.0`.

| System | Archive |
|---|---|
| Linux, x86-64 | `antikythera-<version>-x86_64-unknown-linux-gnu.tar.gz` |
| Linux, ARM64 | `antikythera-<version>-aarch64-unknown-linux-gnu.tar.gz` |
| macOS 11 or later, Apple silicon | `antikythera-<version>-aarch64-apple-darwin.tar.gz` |
| macOS 11 or later, Intel | `antikythera-<version>-x86_64-apple-darwin.tar.gz` |
| Windows, x86-64 | `antikythera-<version>-x86_64-pc-windows-msvc.zip` |

The Linux tools need glibc 2.35 or later (Ubuntu 22.04, Debian 12, Fedora 36). On an older system, or one without glibc such as Alpine, build from source.

Unpack it, put the directory on your path, and try it:

```
tar -xzf antikythera-<version>-x86_64-unknown-linux-gnu.tar.gz
export PATH="$PWD/antikythera-<version>-x86_64-unknown-linux-gnu:$PATH"
aky version
aky sim --deck1 mono-red --deck2 mono-green --games 100
```

The archive holds four programs. Every card is built into them, so they need no other files.

| Program | Does |
|---|---|
| `aky` | Simulates, plays and replays games, and checks decks |
| `aky-mcp` | Serves games to language models |
| `aky-review` | Plays back recorded games in a browser |
| `aky-bench` | Rates language models ([BENCHMARK.md](../BENCHMARK.md)) |

A few commands work on the project's own files and need a checkout of the repository: `aky scenario` with no path, and `aky bench-suite`. `aky-bench puzzles` looks for `scenarios/puzzles` in the current directory. The archive includes that directory, so run it from the unpacked one or pass `--dir`.

The programs aren't signed. If macOS refuses to open them, clear the mark it puts on downloads:

```
xattr -dr com.apple.quarantine antikythera-<version>-aarch64-apple-darwin
```

On Windows, `aky-review show` prints the page's address and doesn't open a browser.

### Checking a download

`SHA256SUMS` on the release lists every file's hash. With it in the same directory as your download:

```
sha256sum --check --ignore-missing SHA256SUMS      # Linux
shasum -a 256 --check --ignore-missing SHA256SUMS  # macOS
```

## Python

Python 3.10 or later. Download the wheel for your system from the release and install the file:

```
python -m venv .venv
.venv/bin/pip install ./antikythera-<version>-cp310-abi3-<platform>.whl
.venv/bin/python -c "import antikythera as me; print(me.simulate_batch('mono-red', 'mono-green', games=200))"
```

There are wheels for the systems in the table above; the Linux ones need glibc 2.28 or later. One wheel serves every Python version from 3.10.

**Don't run `pip install antikythera`.** The package of that name on PyPI is a different project.

The [Python README](../crates/antikythera-py/README.md) covers what the package provides.

## Connecting a language model

`aky-mcp` is a Model Context Protocol server. A client that starts servers itself needs the program's full path:

```json
{
  "mcpServers": {
    "antikythera": {
      "command": "/path/to/aky-mcp",
      "args": ["--record-dir", "/path/to/games"]
    }
  }
}
```

In Claude Code:

```
claude mcp add antikythera -- /path/to/aky-mcp --record-dir /path/to/games
```

`--record-dir` is optional. It saves each finished game, and `aky-review show /path/to/games` plays them back. For a client that connects over HTTP, run `aky-mcp --http 127.0.0.1:8765` and give it `http://127.0.0.1:8765/mcp`. The server has no authentication, so keep it on the local address.

## Building from source

You need [rustup](https://rustup.rs), which installs the Rust version the repository names, and a C compiler. Release builds use several GB of memory.

```
git clone https://github.com/Epistemic-Technology/Antikythera
cd Antikythera
cargo build --release -p antikythera-cli -p antikythera-mcp -p antikythera-review -p antikythera-bench
export PATH="$PWD/target/release:$PATH"
```

For Python, from the same directory:

```
python -m venv .venv
.venv/bin/pip install maturin
.venv/bin/maturin develop --release -m crates/antikythera-py/Cargo.toml
```

On Windows, run `git config --global core.autocrlf false` before cloning. The card files are compiled in as they are on disk, and the release is built from files with Unix line endings.

## Upgrading

A game record replays only on the version that made it, so keep the old `aky` if you need to replay old games. [What 1.0 keeps stable](stability.md) says what else can change between versions.
