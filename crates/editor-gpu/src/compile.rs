//! Compiling a kit's pipelines on several threads.

use std::num::NonZero;
use std::sync::atomic::{AtomicUsize, Ordering};

/// The most threads one kit compiles on.
const MAX_THREADS: usize = 8;

/// `build` of each of `items`, run on up to [`MAX_THREADS`] threads, the results in the items' order.
///
/// A kit's pipelines compile independently, and on D3D12 each is a DXC compile and then the driver's: about a second
/// for the project kits on Windows, one after the other. wgpu creates pipelines from any thread and keeps its error
/// scopes per thread, so the threads share only `build`. A panic in `build` goes on in the caller.
pub(crate) fn build_each<T: Sync, R: Send>(items: &[T], build: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let threads = std::thread::available_parallelism()
        .map_or(1, NonZero::get)
        .min(MAX_THREADS)
        .min(items.len());
    if threads <= 1 {
        return items.iter().map(build).collect();
    }
    let next = AtomicUsize::new(0);
    let mut built: Vec<(usize, R)> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(|| {
                    let mut mine = Vec::new();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(item) = items.get(i) else { break };
                        mine.push((i, build(item)));
                    }
                    mine
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|worker| {
                worker
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
            })
            .collect()
    });
    built.sort_unstable_by_key(|(i, _)| *i);
    built.into_iter().map(|(_, r)| r).collect()
}

#[cfg(test)]
mod tests {
    use super::build_each;
    use std::collections::HashSet;
    use std::sync::Mutex;

    #[test]
    fn every_item_is_built_once_and_the_results_keep_the_items_order() {
        let items: Vec<u32> = (0..100).collect();
        let threads = Mutex::new(HashSet::new());
        let built = build_each(&items, |&n| {
            threads.lock().unwrap().insert(std::thread::current().id());
            // uneven work, so the threads finish out of order
            std::thread::sleep(std::time::Duration::from_micros(u64::from(n % 7) * 200));
            n * 2
        });
        assert_eq!(built, items.iter().map(|n| n * 2).collect::<Vec<_>>());
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        if cores > 1 {
            assert!(
                threads.lock().unwrap().len() > 1,
                "the items were built on one thread"
            );
        }
    }

    #[test]
    fn no_items_build_nothing() {
        assert!(build_each(&[] as &[u8], |_| unreachable!()).is_empty());
    }

    #[test]
    #[should_panic(expected = "shader 13 does not compile")]
    fn a_panic_while_building_reaches_the_caller() {
        let items: Vec<u32> = (0..40).collect();
        build_each(&items, |&n| {
            assert!(n != 13, "shader 13 does not compile");
            n
        });
    }
}
