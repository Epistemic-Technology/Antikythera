# Performance

What was learned about keeping the engine fast. The measurements are in the [performance log](../history/performance-log.md); how to measure is in [Benchmarking](../development/benchmarking.md).

- **What a frequent query returns must be plain data.** `Characteristics` first held growable lists, which cost 42% of the speed even with no effects in play. It is now a fixed size and `Copy`.
- **A hot function mustn't contain a slow path, even one that doesn't run.** Merging copy exceptions inside `characteristics` cost 14% on boards without any. It moved into a separate `#[cold]` function.
- **Count, don't search.** Looking through the battlefield for a trigger on every event cost 13%. The state now keeps counts, such as `trigger_sources`, that are checked first.
- **Know what a change affects.** Keying the characteristics cache on `cversion` instead of `version`, so that tapping doesn't empty it, sped up some boards by 80%. Skipping state-based checks when nothing relevant changed, with cheaper lookups, about doubled the speed again on most.
- **Check every shortcut in debug builds.** Cached and skipped results are compared with the full calculation, since a wrong one would otherwise go unnoticed.
- **Keep `GameObject` small.** Eight more bytes cost 4 to 5%. Facts that few objects have are kept in lists beside it.
- **Copy the state only when needed.** Copies took 63% of the time on a board full of replacement effects.
- **Logging can be turned off.** Triggers don't depend on the log, so simulations run without it.
