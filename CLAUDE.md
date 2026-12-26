# Agent instructions

## Two cargo jobs at most

Release builds (thin LTO, one codegen unit) and some test binaries take
several GB each; concurrent cargo jobs have frozen this shared machine.

- Run at most two `cargo` build/check/clippy/test/run jobs across this repo,
  its worktrees and subagents. Check `pgrep -a cargo` first; if two are
  running, wait for one to finish.
- If you started a build in the background, wait for it; don't relaunch it.
- Iterate with `cargo check` or debug builds; use `--release` only when you
  need the release binaries.
- `aky scenario` and the scenario corpus test run 8 files at once (fewer
  with `--jobs N` or `AKY_JOBS=N`): don't run the full suite beside a build.
- Don't raise the `jobs` / `RUST_TEST_THREADS` limits in `.cargo/config.toml`.
- CI tests the debug profile, whose assertions `iter` and `--release` builds
  leave out: a change is not verified until a debug run of
  `cargo test -p antikythera-scenario --test cache_equivalence` (or CI
  itself) has passed.
