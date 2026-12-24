//! Work shared among the cores a process may use.
//!
//! Loading the cards has two parts that are the same whatever order they
//! are done in: parsing each file, and printing each card's Oracle text.
//! [`each`] does such work on several threads and gives the results in
//! the order of the items, so nothing downstream can tell how many
//! threads there were. Compiling is not such work: every definition,
//! ability and filter is numbered as it is added to the pool.

use std::sync::atomic::{AtomicUsize, Ordering};

/// More threads than this load no faster: compiling is one thread's work
/// and takes longer than the rest together, and the machine is often
/// shared.
const MAX_THREADS: usize = 8;

/// How many items a thread takes at a time: few enough that the threads
/// finish together, many enough that they seldom meet at the counter.
const BATCH: usize = 32;

/// The stack of a thread: the main thread's 8 MB on an optimised build,
/// and what `with_room` gives a debug build, whose parser and compiler
/// frames run to hundreds of kilobytes.
const STACK: usize = if cfg!(debug_assertions) {
    256 << 20
} else {
    8 << 20
};

/// How many threads [`each`] uses for `items` items: one for each core
/// this process may run on (`taskset -c 3` leaves one), up to
/// `MAX_THREADS`, and no more than there are batches of work.
pub(crate) fn threads(items: usize) -> usize {
    if cfg!(target_family = "wasm") {
        return 1;
    }
    std::thread::available_parallelism()
        .map_or(1, std::num::NonZero::get)
        .min(MAX_THREADS)
        .min(items / BATCH)
        .max(1)
}

/// The results of [`each`], in the items' order.
pub(crate) enum Each<'a, T, R, F> {
    /// One thread: each is worked out as it is asked for, so no more than
    /// one result is held at a time.
    Here(std::iter::Map<std::slice::Iter<'a, T>, F>),
    Done(std::vec::IntoIter<R>),
}

impl<'a, T, R, F: FnMut(&'a T) -> R> Iterator for Each<'a, T, R, F> {
    type Item = R;

    fn next(&mut self) -> Option<R> {
        match self {
            Each::Here(rest) => rest.next(),
            Each::Done(rest) => rest.next(),
        }
    }
}

/// `f` of each item, in the items' order.
pub(crate) fn each<'a, T: Sync, R: Send, F>(items: &'a [T], f: F) -> Each<'a, T, R, F>
where
    F: Fn(&'a T) -> R + Sync,
{
    let threads = threads(items.len());
    if threads <= 1 {
        return Each::Here(items.iter().map(f));
    }
    let next = AtomicUsize::new(0);
    let work = || {
        let mut done = Vec::new();
        loop {
            let from = next.fetch_add(BATCH, Ordering::Relaxed);
            if from >= items.len() {
                return done;
            }
            let to = (from + BATCH).min(items.len());
            done.push((from, items[from..to].iter().map(&f).collect::<Vec<R>>()));
        }
    };
    let mut batches = std::thread::scope(|s| {
        // A thread that can't be started is done without: this one takes
        // what it would have.
        let others: Vec<_> = (1..threads)
            .filter_map(|_| {
                std::thread::Builder::new()
                    .stack_size(STACK)
                    .spawn_scoped(s, work)
                    .ok()
            })
            .collect();
        let mut batches = work();
        for t in others {
            batches.extend(t.join().unwrap_or_else(|e| std::panic::resume_unwind(e)));
        }
        batches
    });
    batches.sort_unstable_by_key(|(from, _)| *from);
    let done: Vec<R> = batches.into_iter().flat_map(|(_, done)| done).collect();
    Each::Done(done.into_iter())
}

#[cfg(test)]
mod tests {
    /// The results come in the items' order, however the threads shared
    /// them.
    #[test]
    fn in_order() {
        let items: Vec<usize> = (0..10_000).collect();
        let doubled: Vec<usize> = super::each(&items, |i| i * 2).collect();
        assert_eq!(doubled, items.iter().map(|i| i * 2).collect::<Vec<_>>());
        assert_eq!(
            super::each(&items[..3], |i| i + 1).collect::<Vec<_>>(),
            [1, 2, 3]
        );
        assert_eq!(super::each(&items[..0], |i| i + 1).count(), 0);
    }
}
