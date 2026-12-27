//! Human and debugging CLI. See `design.md` §9.3.

mod suite;

use std::path::PathBuf;
use std::sync::Arc;

use antikythera_core::record::GameRecord;
use antikythera_dsl::builtin_pool;
use antikythera_match::{DeckList, DeckRules, MatchConfig};
use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};

mod matches;
mod play;

#[derive(Parser)]
#[command(name = "aky", about = "Antikythera command line")]
struct Cli {
    /// Check every use of the characteristics cache against a fresh layer
    /// pass and stop at the first difference (much slower). The same as
    /// `AKY_VERIFY_CACHE=1`.
    #[arg(long, global = true)]
    verify_cache: bool,
    #[command(subcommand)]
    command: Command,
}

/// Playing matches instead of single games.
#[derive(clap::Args)]
struct MatchArgs {
    /// Play matches, the best of this many games (3 or 5), with
    /// sideboarding between games. `--games` then counts matches.
    #[arg(long, value_name = "N")]
    best_of: Option<u32>,
    /// Games after which a match ends whoever is ahead, drawn games
    /// included (default: two more than `--best-of`).
    #[arg(long, requires = "best_of", value_name = "N")]
    max_games: Option<u32>,
    /// Turns after which a game of a match is a draw.
    #[arg(long, requires = "best_of", value_name = "N", default_value_t = 200)]
    max_turns: u32,
    /// The first game players may sideboard for.
    #[arg(long, requires = "best_of", value_name = "GAME", default_value_t = 2)]
    sideboard_from: u32,
    /// Limited deck sizes: at least 40 cards, a sideboard of any size.
    #[arg(long, requires = "best_of")]
    limited: bool,
}

impl MatchArgs {
    /// The match asked for, or `None` for single games.
    fn config(&self, decks: [DeckList; 2], seed: u64) -> Option<MatchConfig> {
        let mut c = MatchConfig::new(decks, self.best_of?, seed);
        c.max_games = self.max_games.unwrap_or(c.max_games);
        c.limits.max_turns = self.max_turns;
        c.sideboard_from = self.sideboard_from;
        if self.limited {
            c.rules = DeckRules::LIMITED;
        }
        Some(c)
    }
}

#[derive(Subcommand)]
enum Command {
    /// Print the engine version.
    Version,
    /// Play random-agent games between two built-in decks and report.
    Sim {
        #[arg(long, default_value = "mono-red")]
        deck1: String,
        #[arg(long, default_value = "mono-green")]
        deck2: String,
        #[arg(long, default_value_t = 1000)]
        games: usize,
        #[arg(long, default_value_t = 1)]
        seed: u64,
        /// Keep event logs (slower; needed only for debugging).
        #[arg(long)]
        logging: bool,
        /// Agent for player 1: random, greedy, or first.
        #[arg(long, default_value = "random")]
        agent1: String,
        /// Agent for player 2.
        #[arg(long, default_value = "random")]
        agent2: String,
        /// Write each game's record (JSON) into this directory, for
        /// `aky-review`; with `--best-of`, each match's.
        #[arg(long)]
        record_dir: Option<PathBuf>,
        #[command(flatten)]
        matches: MatchArgs,
    },
    /// Play seeded games and check, at every priority decision, that what
    /// is offered and what carrying an action out accepts agree. Fails if
    /// they disagree anywhere.
    Legality {
        #[arg(long, default_value = "mono-red")]
        deck1: String,
        #[arg(long, default_value = "mono-green")]
        deck2: String,
        #[arg(long, default_value_t = 20)]
        games: usize,
        #[arg(long, default_value_t = 1)]
        seed: u64,
        #[arg(long, default_value = "random")]
        agent1: String,
        #[arg(long, default_value = "random")]
        agent2: String,
    },
    /// Play a game in the terminal against a baseline agent.
    Play {
        /// Your deck.
        #[arg(long, default_value = "mono-red")]
        deck: String,
        /// The opponent's deck.
        #[arg(long, default_value = "mono-green")]
        opponent: String,
        /// Opponent agent: greedy, random, or first.
        #[arg(long, default_value = "greedy")]
        agent: String,
        #[arg(long, default_value_t = 1)]
        seed: u64,
        /// Choose which lands to tap, mana abilities to activate and mana
        /// to spend for each of your costs.
        #[arg(long)]
        by_hand: bool,
        /// Write the record (JSON) of the game or match to this file when
        /// it ends or you quit.
        #[arg(long)]
        record: Option<PathBuf>,
        #[command(flatten)]
        matches: MatchArgs,
    },
    /// Re-simulate a game or match record (JSON), check that it is the
    /// recorded one, and print its event log. Fails if the record was made by
    /// another build (format, engine version, cards) or the replay
    /// differs from it, and says where.
    Replay {
        record: PathBuf,
        /// Replay a record made by another build anyway: the recorded
        /// choices may then mean something else.
        #[arg(long)]
        best_effort: bool,
        /// Print the check alone, without the event log.
        #[arg(long)]
        check: bool,
    },
    /// Print a deck list: a built-in deck, or `random` / `random:<seed>`.
    Deck {
        name: String,
        #[arg(long, default_value_t = 1)]
        seed: u64,
    },
    /// List built-in decks.
    Decks,
    /// Check a deck list file against a format's rules, and against what
    /// the engine implements. Fails if the deck is not legal.
    DeckCheck {
        /// The deck list (`4 Lightning Bolt` lines, then `Sideboard`).
        deck: PathBuf,
        /// standard, pioneer, modern, legacy, vintage, pauper, historic,
        /// timeless, or limited.
        #[arg(long)]
        format: String,
        /// For limited: the cards opened or drafted, as a deck list.
        #[arg(long)]
        pool: Option<PathBuf>,
        /// Fail on cards the engine doesn't implement, too.
        #[arg(long)]
        playable: bool,
    },
    /// Run scenario files (or directories of them). Defaults to the
    /// repository corpus.
    Scenario {
        paths: Vec<PathBuf>,
        /// Print the event log of each failing scenario.
        #[arg(long, short)]
        verbose: bool,
        /// Scenario files run at once (default: `AKY_JOBS`, else one per
        /// core up to 8). The output is the same for any number.
        #[arg(long, short)]
        jobs: Option<usize>,
        /// Check every priority decision for legality consistency (see
        /// `aky legality`); a scenario with a disagreement fails.
        #[arg(long)]
        legality: bool,
    },
    /// Run the fixed benchmark workloads (see scripts/bench-suite.sh).
    BenchSuite,
    /// Measure state clone cost on a mid-game state.
    Bench {
        #[arg(long, default_value_t = 200)]
        warmup: u32,
        #[arg(long, default_value_t = 100_000)]
        iterations: u32,
    },
}

#[allow(clippy::too_many_lines)]
fn main() -> Result<()> {
    let cli = Cli::parse();
    if cli.verify_cache {
        antikythera_core::state::set_verify_cache(true);
    }
    match cli.command {
        Command::Version => println!("antikythera {}", antikythera_core::ENGINE_VERSION),
        Command::Decks => {
            for n in antikythera_sim::decks::NAMES {
                println!("{n}");
            }
        }
        Command::DeckCheck {
            deck,
            format,
            pool,
            playable,
        } => deck_check(&deck, &format, pool.as_deref(), playable)?,
        Command::Play {
            deck,
            opponent,
            agent,
            seed,
            record,
            matches,
            by_hand,
        } => play::run(
            &deck,
            &opponent,
            &agent,
            seed,
            record.as_deref(),
            &matches,
            by_hand,
        )?,
        Command::Deck { name, seed } => {
            let pool = builtin_pool();
            let Some(deck) = antikythera_sim::decks::by_name_seeded(&pool, &name, seed) else {
                bail!("unknown deck {name}");
            };
            let mut counts: std::collections::BTreeMap<&str, usize> =
                std::collections::BTreeMap::new();
            for r in &deck {
                *counts.entry(&pool.get(*r).name).or_insert(0) += 1;
            }
            for (n, c) in &counts {
                println!("{c:>2} {n}");
            }
        }
        Command::Sim {
            deck1,
            deck2,
            games,
            seed,
            logging,
            agent1,
            agent2,
            record_dir,
            matches,
        } => {
            let pool = Arc::new(builtin_pool());
            let Some((d1, s1)) = antikythera_sim::decks::with_sideboard_seeded(&pool, &deck1, seed)
            else {
                bail!("unknown deck {deck1}");
            };
            let Some((d2, s2)) =
                antikythera_sim::decks::with_sideboard_seeded(&pool, &deck2, seed + 1)
            else {
                bail!("unknown deck {deck2}");
            };
            for a in [&agent1, &agent2] {
                if antikythera_agents::by_name(a, 0).is_none() {
                    bail!("unknown agent {a} (random, greedy, first)");
                }
            }
            if let Some(dir) = &record_dir {
                std::fs::create_dir_all(dir)
                    .with_context(|| format!("creating {}", dir.display()))?;
            }
            let lists = [(&d1, &s1), (&d2, &s2)].map(|(main, sideboard)| DeckList {
                main: main.clone(),
                sideboard: sideboard.clone(),
            });
            if let Some(mut config) = matches.config(lists, seed) {
                config.logging = logging;
                return matches::sim(
                    &pool,
                    &config,
                    games,
                    [&agent1, &agent2],
                    [&deck1, &deck2],
                    record_dir.as_deref(),
                );
            }
            let (a1, a2, dk1, dk2) = (agent1.clone(), agent2.clone(), deck1.clone(), deck2.clone());
            let save = |s: &antikythera_sim::GameSummary, mut rec: GameRecord| {
                let Some(dir) = &record_dir else { return };
                rec.meta.extend([
                    ("agent_a".to_string(), a1.clone()),
                    ("agent_b".to_string(), a2.clone()),
                    ("deck_a".to_string(), dk1.clone()),
                    ("deck_b".to_string(), dk2.clone()),
                    ("source".to_string(), "aky sim".to_string()),
                ]);
                // What each decision offered, for `aky replay` to compare
                // with: a second, unlogged pass over the game.
                rec.add_trace(&pool);
                if let Ok(text) = serde_json::to_string(&rec) {
                    let _ = std::fs::write(dir.join(format!("sim-{}.json", s.seed)), text);
                }
            };
            // Without a directory no record is built.
            let on_game: Option<&antikythera_sim::OnGame<'_>> =
                record_dir.is_some().then_some(&save);
            let stats = antikythera_sim::batch_with(
                &pool,
                &[d1, d2],
                &[s1, s2],
                games,
                seed,
                logging,
                [&agent1, &agent2],
                on_game,
            );
            println!(
                "{deck1} ({agent1}) vs {deck2} ({agent2}): {} games, seeds {seed}..",
                stats.games
            );
            println!(
                "wins: P1 {}  P2 {}  draws {}  unfinished {}  panics {}",
                stats.wins[0],
                stats.wins[1],
                stats.draws,
                stats.unfinished,
                stats.panics.len()
            );
            println!(
                "mean turns {:.1}, mean decisions {:.0}",
                stats.mean_turns(),
                stats.mean_decisions()
            );
            println!(
                "throughput: {:.0} games/s wall ({} threads), {:.0} games/s per core",
                stats.games_per_second_wall(),
                rayon_threads(),
                stats.games_per_second_cpu()
            );
            println!(
                "decisions: {:.0} per second wall",
                stats.mean_decisions() * stats.games_per_second_wall()
            );
            for (s, m) in stats.panics.iter().take(10) {
                println!("panic (seed {s}): {m}");
            }
            if !stats.panics.is_empty() {
                std::process::exit(1);
            }
        }
        Command::Scenario {
            paths,
            verbose,
            jobs,
            legality,
        } => {
            antikythera_scenario::check_legality(legality);
            run_scenarios(
                paths,
                verbose,
                jobs.unwrap_or_else(antikythera_scenario::default_jobs),
            );
        }
        Command::Legality {
            deck1,
            deck2,
            games,
            seed,
            agent1,
            agent2,
        } => {
            let pool = Arc::new(builtin_pool());
            let Some((d1, s1)) = antikythera_sim::decks::with_sideboard_seeded(&pool, &deck1, seed)
            else {
                bail!("unknown deck {deck1}");
            };
            let Some((d2, s2)) =
                antikythera_sim::decks::with_sideboard_seeded(&pool, &deck2, seed + 1)
            else {
                bail!("unknown deck {deck2}");
            };
            for a in [&agent1, &agent2] {
                if antikythera_agents::by_name(a, 0).is_none() {
                    bail!("unknown agent {a} (random, greedy, first)");
                }
            }
            let (checked, found) = antikythera_sim::legality_batch(
                &pool,
                &[d1, d2],
                &[s1, s2],
                games,
                seed,
                [&agent1, &agent2],
            );
            for f in &found {
                println!(
                    "seed {} decision {}: P{} {:?}: {}",
                    f.seed,
                    f.decision,
                    f.disagreement.player.index() + 1,
                    f.disagreement.kind,
                    f.disagreement.text
                );
            }
            println!(
                "{deck1} ({agent1}) vs {deck2} ({agent2}): {games} games, seeds {seed}.., \
                 {checked} priority decisions checked, {} disagreements",
                found.len()
            );
            if !found.is_empty() {
                std::process::exit(1);
            }
        }
        Command::BenchSuite => {
            suite::run(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))?;
        }
        Command::Bench { warmup, iterations } => {
            let pool = Arc::new(builtin_pool());
            let decks = [
                antikythera_sim::decks::by_name(&pool, "mono-red").unwrap(),
                antikythera_sim::decks::by_name(&pool, "mono-green").unwrap(),
            ];
            let per = antikythera_sim::clone_cost(&pool, &decks, 1, warmup, iterations);
            println!("GameState::clone after {warmup} decisions: {per:?} per clone");
        }
        Command::Replay {
            record,
            best_effort,
            check,
        } => {
            let text = std::fs::read_to_string(&record)
                .with_context(|| format!("reading {}", record.display()))?;
            let pool = Arc::new(builtin_pool());
            let json: serde_json::Value = serde_json::from_str(&text).context("parsing record")?;
            if json.get("match_format").is_some() {
                let rec = serde_json::from_value(json).context("parsing match record")?;
                return matches::replay(&pool, &rec, best_effort, check);
            }
            let rec: GameRecord = serde_json::from_value(json).context("parsing record")?;
            let played = match rec.replay_verified(pool, best_effort) {
                Ok(p) => p,
                Err(e @ antikythera_core::record::ReplayError::Incompatible(_)) => {
                    bail!("{e}\npass --best-effort to replay it anyway")
                }
                Err(e) => return Err(e.into()),
            };
            let state = played.engine.state();
            if !check {
                for (i, e) in state.log.iter().enumerate() {
                    println!("{i:5} {e:?}");
                }
            }
            println!("result: {:?}", state.result);
            print!("{}", played.report());
            if !played.reproduced() {
                std::process::exit(1);
            }
        }
    }
    Ok(())
}

fn run_scenarios(paths: Vec<PathBuf>, verbose: bool, jobs: usize) {
    let pool = Arc::new(builtin_pool());
    let paths = if paths.is_empty() {
        vec![antikythera_scenario::corpus_dir()]
    } else {
        paths
    };
    let mut files = Vec::new();
    for p in paths {
        if p.is_dir() {
            files.extend(antikythera_scenario::find_files(&p));
        } else {
            files.push(p);
        }
    }
    let (mut passed, mut failed, mut skipped) = (0, 0, 0);
    // Each file's lines are printed once it and those before it are done.
    antikythera_scenario::run_files(&pool, &files, jobs, |path, reports| {
        let reports = match reports {
            Ok(r) => r,
            Err(e) => {
                println!("ERROR {e}");
                failed += 1;
                return;
            }
        };
        for r in reports {
            let at = format!("{}:{}", path.display(), r.line);
            if let Some(reason) = &r.skipped {
                skipped += 1;
                println!("skip  {at} \"{}\" ({reason})", r.name);
            } else if let Some(f) = &r.failure {
                failed += 1;
                println!(
                    "FAIL  {at} \"{}\"\n      line {}: {}",
                    r.name, f.line, f.message
                );
                if verbose {
                    for (i, e) in r.log.iter().enumerate() {
                        println!("      {i:4} {e:?}");
                    }
                }
            } else {
                passed += 1;
                println!("ok    {at} \"{}\" ({} decisions)", r.name, r.decisions);
            }
        }
    });
    println!("{passed} passed, {failed} failed, {skipped} skipped");
    if failed > 0 {
        std::process::exit(1);
    }
}

fn rayon_threads() -> usize {
    std::thread::available_parallelism().map_or(1, usize::from)
}

fn read_deck(path: &std::path::Path) -> Result<antikythera_formats::Deck> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    antikythera_formats::Deck::parse(&text).with_context(|| path.display().to_string())
}

fn deck_check(
    path: &std::path::Path,
    format: &str,
    pool: Option<&std::path::Path>,
    playable: bool,
) -> Result<()> {
    use antikythera_formats::{Format, LegalityTable};
    let deck = read_deck(path)?;
    let table = LegalityTable::builtin();
    let rules = if format.eq_ignore_ascii_case("limited") {
        let cards = match pool {
            Some(p) => {
                let d = read_deck(p)?;
                [d.main, d.sideboard].concat()
            }
            // With no pool given, only the deck's size is checked.
            None => [deck.main.clone(), deck.sideboard.clone()].concat(),
        };
        antikythera_formats::check_limited(&deck, &cards, Some(table))
    } else {
        let Some(f) = Format::from_key(format) else {
            bail!("unknown format {format}");
        };
        antikythera_formats::check_constructed(&deck, f, table)
    };
    let engine = antikythera_formats::check_implemented(&deck, &builtin_pool(), Some(table));
    println!(
        "{}: {} main, {} sideboard; {format} as of {}",
        path.display(),
        deck.main_count(),
        deck.sideboard_count(),
        table.snapshot()
    );
    for p in &rules {
        println!("illegal: {p}");
    }
    for p in &engine {
        println!("engine:  {p}");
    }
    if rules.is_empty() {
        println!("legal in {format}");
    }
    if engine.is_empty() {
        println!("playable on the engine");
    }
    if !rules.is_empty() {
        bail!("deck is not legal in {format}");
    }
    if playable && !engine.is_empty() {
        bail!("{} cards are not implemented", engine.len());
    }
    Ok(())
}
