# Evaluating win probabilities from 17lands games

Status: proposal, 2026-12-23. Reconstruction references are to
`reconstruct-17lands` at `bff01ebc6`, especially `design.md` §9.7 and
`crates/antikythera-reconstruct/`. The benchmark described here is not built.

## Recommendation

**Choose the positions before attempting reconstruction. Keep every chosen
position in the denominator, including failures.** Aim for a faithful view of
100% of those positions. A legal replay of the entire game is useful evidence,
not a condition for asking who was ahead on turn six.

Start the benchmark now using the recorded observations. Develop a second,
richer version using Antikythera on the same positions. Compare the two to
measure what reconstruction buys us. Until we know which positions are missing
and how much they could change the result, report comparisons on reconstructed
positions as conditional on reconstruction success, not as rankings across all
games.

The first engineering deliverable should be a **coverage and fidelity report**,
not another increase in the search budget.

## 1. What the agent is predicting

At the end of a turn, given the history available to the recording player up to
that point, what probability does the agent assign to that player winning?
The label is the recorded result. We need neither an engine verdict nor an
expert estimate of the true probability of an individual position.

Use the recording player's perspective for the primary task. Include the format,
play/draw, their registered game deck and current hand, their private observations,
and the public state and history. Do not supply the opponent's private cards.
A separate spectator task can omit both players' private information. Keep the
perspectives distinct when reporting results.

This estimates outcomes under the continuation play of the sampled humans,
including mistakes and concessions. It is not the chance of winning under
optimal play. A forced win that most people miss illustrates the difference.
A later agent that chooses actions by comparing predicted successor states
will need separate evaluation: accuracy on positions humans reached does not
establish accuracy on counterfactual positions the agent chooses.

## 2. Why game completion is the wrong denominator

The branch reports the following pilot on the first 500 Foundations Traditional
Sealed games. These are development results, not a held-out estimate.

| Pilot measure | Result | What it establishes |
| --- | ---: | --- |
| Games counted complete | 361/500 (72.2%) | A line accepted by the current search |
| Turns fitted | 7,424/8,517 (87.2%) | How far the accepted lines reach |
| Games with a replayable record | 498/500 (99.6%) | At least a prefix plays again |

None of these measures the fraction of benchmark inputs faithfully recovered.
Of the 361 completions, 53 stop at the start of a presumed concession turn.
`Search::game_over` checks turn and winner rather than all terminal observations.
`reconstruct` can retry without parts of the strict checks. A record that plays
again verifies reproducibility of its choices, including library arrangements
and placeholder substitutions, not that those choices were historical facts.

A failure on turn 12 need not disqualify a sound turn-six view. Conversely, a
complete replay may have guessed a material fact on turn six, such as which
creature an Aura enchanted. Track **how much of the history fits** separately
from **how much of the player-visible position is established**.

## 3. Sampling and selection bias

Even if every turn were equally difficult and independent, a 98% per-turn
success rate would give 82% whole-game coverage after ten turns and 55% after
thirty. In practice, interactions that make search hard may also reward better
evaluation: combat tricks, recursion, counters, multiple blockers and repeated
card selection. This is a hypothesis to measure, not a finding of the pilot.

Keeping prefixes helps, but a difficult combat can still remove every position
in the subsequent race. The omitted positions might change which agent wins,
not just the absolute scores.

### Freeze a sample from the source

1. Define the population by dataset release, set, event and data-quality rules.
   Start with games with a known binary outcome and at least one completed,
   nonterminal checkpoint. Exclude the terminal row under a consistent source
   rule rather than guessing whether the last snapshot precedes concession.
   Count exclusions and flag source truncation. The public files cap turn
   columns at 30 per player; do not claim coverage beyond what was observed.
2. For the primary sample, draw games uniformly, then draw one eligible checkpoint
   uniformly within each game with a fixed seed. This gives each game equal
   weight. A uniform draw over all turns answers a different question and gives
   long games more weight. Report a longitudinal sample separately if wanted.
3. Freeze a second challenge sample using source-visible criteria such as
   multi-blocker combat, instant-speed interaction, a large board, or low life
   with a hand advantage. Define the thresholds before seeing agent results.
   Do not pool its scores with the representative sample.
4. Keep all positions from a game together. Group by match and, where possible,
   draft or event entry so the same deck and adjacent games do not cross
   training, development and test partitions. Reserve untouched games for
   validation. Treat the first 500 Sealed games as development data.
5. Save a versioned manifest: source version, game key, checkpoint, perspective,
   split, sampling rule, weight and stratum. Keep keys and outcomes outside the
   agent input. Never replace a failed position with an easier one.

### Measure the missing positions

For each sampled checkpoint, record raw availability, fitted prefix length,
first failure, strict or relaxed checks, terminal handling, reconstruction
method, unresolved facts, and whether the input meets the declared fidelity
standard. Pin the engine, card pool, adapter, search settings and projection
versions. Keep per-position results so a change can show losses as well as gains.

Report counts, coverage and uncertainty by turn, board size, colors and deck
composition, spells on the opponent's turn, blockers, deaths, ability counts,
card movement, life and hand differentials, play/draw and format. Derive strata
from the source, not only from successful engine states. Use eventual outcome,
game length and concession status for retrospective audits, never as features.
Compare within turn bands so a length effect is not mistaken for a combat effect.

Train simple predictors using only source observations. On held-out games,
compare their scores on recovered and missing positions. More importantly,
compare the **gap between predictors** on the two subsets. If a history-aware
model beats a material model mainly on the missing subset, a reconstructed-only
benchmark may hide the skill we care about. This diagnoses risk; it cannot
prove how an untested agent would have performed there.

Stratification or inverse-probability weighting can be sensitivity checks. They
cannot recover a class with zero coverage or correct for unmeasured interactions
that affect both reconstruction and evaluation.

## 4. Two inputs, one outcome

**Observed history:** project the source through the sampled checkpoint only.
Give the agent the recorded battlefield, hands or hand sizes as appropriate,
life, plays, combat, draws and other available events. Preserve unknowns and
unordered lists. Do not invent ordering, targets or untapped lands. Document the
snapshot boundary: the pilot observes hands before cleanup, not after the next
draw. Test the exporter at that boundary.

**Reconstructed history:** enrich the same view with supported facts such as
attachments, counters, tapped status, graveyards, exile and derived creature
characteristics. Keep card references, rules information and prompt budget
comparable between representations. Do not quietly mix raw and reconstructed
inputs into a single score.

Run three comparisons:

- Raw observations on the whole eligible sample: the broadest test.
- Raw observations on the reconstructed subset versus the missing subset:
  the selection audit.
- Raw versus reconstructed inputs on **identical positions**: the benefit or
  harm of the extra information, conditional on coverage.

On matched positions, also compare current state alone against state plus
history. This isolates the value of history from the value of a better state
representation. Run each query independently, without previous answers or
later positions from the same game in context.

### Prevent leakage from retrospective inference

The solver can use later evidence to recover an earlier visible fact. The
agent cannot see the later evidence. Build an allowlisted player-view exporter,
not a serialized engine state with selected fields removed. Exclude future
library order, private opponent identities, future actions, winner, total length,
search metadata, internal IDs and placeholder layout. Publicly revealed cards
are different from cards known only to the reconstructor.

For example, the solver's `wanted()` may leave an Island untapped because it
knows a blue instant is cast next turn. If that payment was forced by all legal
explanations, it recovers something the player could see. If it was only a
preferred payment, showing the Island as certainly untapped can encode a future
spell. The same issue applies to inferred discard identities and targets.

Track provenance per visible fact: directly recorded, logically implied under
stated assumptions, inferred by search, or unknown. Agreement among a bounded
set of explored lines is not proof of uniqueness. Mask unsupported details or
express alternatives rather than presenting a preferred guess as fact. Keep
confidence and solver diagnostics out of the prompt; even which facts are
masked can carry information if determined using future evidence.

Test that replacing the suffix or outcome leaves the raw prefix projection
unchanged. For enriched inputs, compare prefix-only and retrospective versions,
audit changed facts, and use synthetic ground truth to measure whether the
changes restore visible facts or introduce artifacts. Keep a prefix-only track
if retrospective inference cannot be validated.

## 5. Scoring and deciding when coverage is enough

Use mean **Brier loss**, `(p - y)^2`, as the primary score, where `p` is the
predicted win probability and `y` is zero or one. Lower is better. Report log
loss with a declared clipping rule, calibration plots with bin counts, and
discrimination alongside it. A single loss after an 85% prediction is not
evidence that the forecast was wrong. Evaluate many positions.

Start with a training-partition population prior, then a material model, a
card-aware model and a history-aware model. Report paired score differences on
the same positions, with uncertainty estimated by resampling independent game
or match groups, not individual turns from one game. Keep the test split out
of fitting and calibration.

Brier loss also bounds how much missing positions could change a ranking. Let
`c` be the covered fraction of the intended sample weight and `d` the mean
loss of B minus that of A on covered positions. Positive `d` favors A. Each
missing difference lies between −1 and 1, so the full-sample difference lies in:

```text
[c × d − (1 − c), c × d + (1 − c)]
```

For an observed advantage of 0.010, at 75% coverage B needs an average
advantage greater than 0.030 on missing positions to reverse the ranking. At
99.5% coverage even the worst case cannot reverse it. These are bounds for a
fixed sample and a defined target representation, not confidence intervals or
protection against inaccurate reconstructions. Report sampling uncertainty
separately. If a plausible reversal remains, qualify the ranking.

## 6. Reconstruction work in priority order

Keep Antikythera as the authority on legal transitions. Keep the current fast
search as the first pass. Do not reimplement Magic in a constraint solver.

1. **Make failures diagnosable.** Generate complete engine games, project them
   into 17lands-style observations, then reconstruct. Test clean projection and
   known recording quirks separately. Compare the original player view at each
   checkpoint with the reconstructed view. Track the first point at which the
   known line was omitted, merged, rejected or starved of budget. Losing that
   line is diagnostic, not necessarily failure if an equivalent view survives.
   Synthetic games test search and projection, not whether the real adapter's
   assumptions are correct.
2. **Separate ranking from exclusion.** Record which alternatives were dropped
   by `payments()`, `distinct()`, combat caps, fixed scry/surveil or trigger
   order, and hidden-card placements. Reopen alternatives implicated by a
   failure rather than trying every payment at every cast. Compare rescues,
   regressions, visible-state errors and CPU cost on a fixed development set.
3. **Use observations earlier.** Compare engine events against outstanding
   casts, attacks, combat damage, deaths and mana expenditure as soon as their
   recording semantics permit. Classify each field as hard, conditional or
   ranking evidence. For example, in the first 500 games of each file, listed
   attackers differed from the combined blocked and unblocked multisets on
   141/3,509 attacking turns in Sealed and 137/3,631 in Draft. Investigate why
   before enforcing equality. Relax a specific suspect observation and record
   it, rather than discarding unrelated checks.
4. **Revisit consequential earlier choices.** Preserve alternatives that
   differ in attachments, counters, available colors and relevant zone contents.
   A later illegal attack should send the search first to earlier tap effects,
   control changes or attachments, not unrelated trigger orders. Use suspected
   causes for ranking, not unsound pruning. Keep search-state deduplication
   separate from equivalence of agent-visible views.
5. **Defer hidden-card commitments.** Extend the ledger to retain possible
   origins and identities. A creature returned on turn eight could have been
   discarded on turn three or milled on turn five. Let later constraints narrow
   those possibilities before committing. Use local payment and combat matching
   to propose candidates, then verify them with the engine.
6. **Experiment with recovery after a gap.** A board wipe may erase uncertainty
   about an earlier Aura but not graveyards, delayed effects or what the player
   learned. Preserve raw history through the gap and reconstruct only supported
   facts afterward. Label checkpoint-based recovery separately from continuous
   legal replay. A plausible checkpoint does not prove reachability.

## 7. First milestone and release decision

Produce a frozen development manifest, raw player-view exporter, per-position
coverage table, and paired results for the prior, material and history-aware
baselines. Include a short audit of failures and of apparently successful but
ambiguous positions. Use that evidence to select the first search improvement.

For each subsequent revision, publish coverage by stratum, visible-state
fidelity on known games, changes in matched scores, and the missing-position
bounds. Prefer recovering a neglected class of strategically important positions
over a small increase in headline game completion. Keep the raw benchmark
available even if reconstruction approaches 100%: it is the control that tells
us whether the extra machinery improves the evaluation.
