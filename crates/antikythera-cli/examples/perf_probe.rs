//! Measurements the benchmark suite doesn't give
//! (docs/development/benchmarking.md): heap allocations, state copies, and
//! how token creation grows with the board. Output is tab-separated.
//!
//! ```text
//! cargo run --release -p antikythera-cli --example perf_probe -- mcts
//! cargo run --release -p antikythera-cli --example perf_probe -- snapshots random-207.txt random-257.txt 20
//! cargo run --release -p antikythera-cli --example perf_probe -- tokens
//! ```
//!
//! Every allocation is counted, which slows the program a little: compare
//! its times only with its own.

use std::alloc::{GlobalAlloc, Layout, System};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use antikythera_agents::{Agent, GreedyAgent, MctsAgent};
use antikythera_core::card::CardPool;
use antikythera_core::decision::{DecisionKind, StepResult};
use antikythera_core::engine::{Engine, GameConfig};
use antikythera_dsl::builtin_pool;

struct Counting;

static ALLOCATIONS: AtomicU64 = AtomicU64::new(0);
static BYTES: AtomicU64 = AtomicU64::new(0);

// SAFETY: every call is passed to the system allocator unchanged.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        BYTES.fetch_add(layout.size() as u64, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        BYTES.fetch_add(new_size as u64, Ordering::Relaxed);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

fn counts() -> (u64, u64) {
    (
        ALLOCATIONS.load(Ordering::Relaxed),
        BYTES.load(Ordering::Relaxed),
    )
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let pool = Arc::new(builtin_pool());
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    match args.first().map(String::as_str) {
        Some("mcts") => mcts(&pool),
        Some("snapshots") if args.len() >= 3 => {
            let games = args.get(3).and_then(|g| g.parse().ok()).unwrap_or(20);
            snapshots(&pool, &root, [&args[1], &args[2]], games);
        }
        Some("clone") if args.len() >= 3 => clone_cost(&pool, &root, [&args[1], &args[2]]),
        Some("tokens") => tokens(&pool),
        _ => eprintln!(
            "usage: perf_probe mcts | snapshots <deck> <deck> [games] | clone <deck> <deck> | tokens"
        ),
    }
}

fn deck(pool: &CardPool, root: &Path, name: &str) -> Vec<antikythera_core::card::CardRef> {
    let spec = if name.contains('.') {
        let dir = if name.starts_with("std-") {
            "decks"
        } else {
            "bench/decks"
        };
        format!("file:{}", root.join(dir).join(name).display())
    } else {
        name.to_string()
    };
    antikythera_sim::decks::by_name_seeded(pool, &spec, 0).expect("a known deck")
}

fn config(decks: &[Vec<antikythera_core::card::CardRef>; 2], seed: u64) -> GameConfig {
    GameConfig {
        decks: decks.to_vec(),
        starting_life: 20,
        seed,
        logging: false,
        sideboards: Vec::new(),
        starting_player: None,
    }
}

/// One search by the MCTS agent at each of several positions of mono-red
/// against mono-green games played by greedy agents: the option chosen,
/// the time, and the allocations for each simulation.
#[allow(clippy::cast_precision_loss)]
fn mcts(pool: &Arc<CardPool>) {
    const ITERATIONS: u32 = 64;
    const SEARCHES: u64 = 8;
    let decks = [
        antikythera_sim::decks::by_name(pool, "mono-red").expect("built in"),
        antikythera_sim::decks::by_name(pool, "mono-green").expect("built in"),
    ];
    println!(
        "seed\tafter\tbattlefield\toptions\tchosen\tus/simulation\tsimulations/s\tallocations/simulation\tbytes/simulation\tcopy us\tcopy allocations\tresample us\tresample allocations"
    );
    let (mut time, mut allocations, mut sims) = (0.0, 0u64, 0u64);
    for seed in [3u64, 5, 8] {
        for warmup in [40usize, 120, 220] {
            let mut engine = Engine::new(pool.clone(), &config(&decks, seed));
            let mut greedy = GreedyAgent::default();
            // Play on to the first choice of action after `warmup`.
            let decision = loop {
                let StepResult::Decision(d) = engine.current() else {
                    break None;
                };
                if engine.history().len() >= warmup
                    && d.kind == DecisionKind::PriorityAction
                    && d.options.len() > 1
                    && !engine.mid_decision()
                {
                    break Some(d.clone());
                }
                let c = greedy.choose_in(&engine, d);
                engine.step(c).expect("legal");
            };
            let Some(decision) = decision else { continue };
            let mut chosen = Vec::new();
            let before = counts();
            let start = Instant::now();
            for s in 0..SEARCHES {
                let mut agent = MctsAgent::new(seed * 100 + s, ITERATIONS);
                chosen.push(agent.choose_in(&engine, &decision).to_string());
            }
            let elapsed = start.elapsed().as_secs_f64();
            let after = counts();
            let n = SEARCHES * u64::from(ITERATIONS);
            // What each simulation pays before its playout: a copy of the
            // engine, and the hidden cards dealt again.
            let copies = counts();
            let start = Instant::now();
            for _ in 0..n {
                std::hint::black_box(engine.clone());
            }
            let copy = start.elapsed().as_secs_f64();
            let resamples = counts();
            let start = Instant::now();
            for i in 0..n {
                let mut sim = engine.clone();
                sim.determinize(decision.player, i);
                std::hint::black_box(sim);
            }
            let resample = start.elapsed().as_secs_f64() - copy;
            let done = counts();
            time += elapsed;
            allocations += after.0 - before.0;
            sims += n;
            println!(
                "{seed}\t{}\t{}\t{}\t{}\t{:.1}\t{:.0}\t{:.0}\t{:.0}\t{:.1}\t{:.0}\t{:.1}\t{:.0}",
                engine.history().len(),
                engine.state().battlefield.len(),
                decision.options.len(),
                chosen.join(","),
                elapsed * 1e6 / n as f64,
                n as f64 / elapsed,
                (after.0 - before.0) as f64 / n as f64,
                (after.1 - before.1) as f64 / n as f64,
                copy * 1e6 / n as f64,
                (resamples.0 - copies.0) as f64 / n as f64,
                resample * 1e6 / n as f64,
                ((done.0 - resamples.0) - (resamples.0 - copies.0)) as f64 / n as f64,
            );
        }
    }
    println!(
        "all\t\t\t\t\t{:.1}\t{:.0}\t{:.0}\t",
        time * 1e6 / sims as f64,
        sims as f64 / time,
        allocations as f64 / sims as f64,
    );
}

/// Games between greedy agents: how often the state was copied before an
/// action, how many copies were needed, and the allocations.
#[allow(clippy::cast_precision_loss)]
fn snapshots(pool: &Arc<CardPool>, root: &Path, names: [&String; 2], games: u64) {
    let decks = [deck(pool, root, names[0]), deck(pool, root, names[1])];
    let (mut decisions, mut taken, mut asked) = (0u64, 0u64, 0u64);
    let before = counts();
    let start = Instant::now();
    for seed in 11..11 + games {
        let mut engine = Engine::new(pool.clone(), &config(&decks, seed));
        let mut agents = [GreedyAgent::default(), GreedyAgent::default()];
        while let StepResult::Decision(d) = engine.current() {
            if engine.history().len() >= 20_000 {
                break;
            }
            let c = agents[d.player.index()].choose_in(&engine, d);
            engine.step(c).expect("legal");
        }
        let (t, a) = engine.snapshot_counts();
        decisions += engine.history().len() as u64;
        taken += u64::from(t);
        asked += u64::from(a);
    }
    let elapsed = start.elapsed().as_secs_f64();
    let after = counts();
    println!(
        "decks\tgames\tdecisions\tcopies\tcopies needed\tcopies/1000 decisions\tallocations/decision\tbytes/decision\tdecisions/s"
    );
    println!(
        "{} {}\t{games}\t{decisions}\t{taken}\t{asked}\t{:.1}\t{:.1}\t{:.0}\t{:.0}",
        names[0],
        names[1],
        taken as f64 * 1000.0 / decisions as f64,
        (after.0 - before.0) as f64 / decisions as f64,
        (after.1 - before.1) as f64 / decisions as f64,
        decisions as f64 / elapsed,
    );
}

/// What a copy of the state costs at points of a game between greedy
/// agents, and how much of it is the objects, the last-known information,
/// the characteristics cache and the players.
#[allow(clippy::cast_precision_loss)]
fn clone_cost(pool: &Arc<CardPool>, root: &Path, names: [&String; 2]) {
    const REPEATS: u32 = 2000;
    fn nanos<T>(make: impl Fn() -> T) -> f64 {
        let start = Instant::now();
        for _ in 0..REPEATS {
            std::hint::black_box(make());
        }
        start.elapsed().as_secs_f64() * 1e9 / f64::from(REPEATS)
    }
    let decks = [deck(pool, root, names[0]), deck(pool, root, names[1])];
    println!(
        "seed\tdecision\tobjects\tlast known\tns/copy\tallocations/copy\tbytes/copy\tobjects ns\tlast known ns\tcache ns\tplayers ns"
    );
    for seed in [11u64, 12, 13] {
        let mut engine = Engine::new(pool.clone(), &config(&decks, seed));
        let mut agents = [GreedyAgent::default(), GreedyAgent::default()];
        while let StepResult::Decision(d) = engine.current() {
            let n = engine.history().len();
            if n > 0 && n.is_multiple_of(100) {
                let s = engine.state();
                let before = counts();
                let whole = nanos(|| s.clone());
                let after = counts();
                println!(
                    "{seed}\t{n}\t{}\t{}\t{whole:.0}\t{:.0}\t{:.0}\t{:.0}\t{:.0}\t{:.0}\t{:.0}",
                    s.objects.len(),
                    s.lki.len(),
                    (after.0 - before.0) as f64 / f64::from(REPEATS),
                    (after.1 - before.1) as f64 / f64::from(REPEATS),
                    nanos(|| s.objects.clone()),
                    nanos(|| s.lki.clone()),
                    nanos(|| s.cache.clone()),
                    nanos(|| s.players.clone()),
                );
            }
            if n >= 20_000 {
                break;
            }
            let c = agents[d.player.index()].choose_in(&engine, d);
            engine.step(c).expect("legal");
        }
    }
}

/// Horn of Gondor makes one token for each of `humans` Humans beside
/// `others` other creatures: the time to set the board up and reach the
/// first decision, the time with the activation resolved as well, and the
/// difference, which is the cost of making the tokens. `anthem` adds a
/// continuous effect and a dies trigger, as the suite's wide board has.
fn tokens(pool: &Arc<CardPool>) {
    println!("board\ttokens\tother creatures\tsetup s\twith tokens s\ttokens s\tus/token");
    // The first scenario run pays for one-time work: not timed.
    let warm = antikythera_scenario::parse(
        "scenario \"warm\" {\n  battlefield A: 100 \"Elite Vanguard\"\n  start turn 2 A precombat_main\n  run_to turn 2 end\n}\n",
    )
    .expect("parses");
    antikythera_scenario::run(pool, &warm[0]);
    for anthem in [false, true] {
        for humans in [1000u32, 4000, 16000] {
            for others in [0u32, 4000, 16000, 64000] {
                let extra = if anthem {
                    ", \"Glorious Anthem\", \"Blood Artist\""
                } else {
                    ""
                };
                let board = format!(
                    "  battlefield A: {humans} \"Elite Vanguard\", {others} \"Grizzly Bears\", \"Horn of Gondor\", 3 \"Plains\"{extra}\n  battlefield B: 5 \"Grizzly Bears\"\n  start turn 2 A precombat_main\n"
                );
                let setup =
                    format!("scenario \"setup\" {{\n{board}  run_to turn 2 precombat_main\n}}\n");
                let full = format!(
                    "scenario \"tokens\" {{\n{board}  turn 2 A: activate \"Horn of Gondor\"\n  run_through turn 2 precombat_main\n  assert battlefield A contains {humans} \"Human Soldier\"\n}}\n"
                );
                let time = |text: &str| {
                    let scenarios = antikythera_scenario::parse(text).expect("parses");
                    let start = Instant::now();
                    let report = antikythera_scenario::run(pool, &scenarios[0]);
                    let elapsed = start.elapsed().as_secs_f64();
                    assert!(report.passed(), "{:?}", report.failure);
                    elapsed
                };
                let (a, b) = (time(&setup), time(&full));
                println!(
                    "{}\t{humans}\t{others}\t{a:.4}\t{b:.4}\t{:.4}\t{:.2}",
                    if anthem { "anthem" } else { "plain" },
                    b - a,
                    (b - a) * 1e6 / f64::from(humans),
                );
            }
        }
    }
}
