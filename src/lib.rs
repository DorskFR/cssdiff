pub mod a11y;
pub mod baseline;
pub mod checks;
pub mod config;
pub mod constraints;
pub mod container;
pub mod content;
pub mod diff;
pub mod emulate;
pub mod fonts;
pub mod geometry;
pub mod hashes;
pub mod lang;
pub mod layout;
pub mod lines;
pub mod net;
pub mod padding;
pub mod page;
pub mod property;
pub mod ratio;
pub mod report;
pub mod site;
pub mod tokens;

pub use diff::{Change, PageDiff, Side, Unmatched, diff_page};
pub use page::{Device, Size, State};
pub use property::{Mode, Property};

/// `f(0..count)` on up to `jobs` threads, results in index order.
pub fn parallel<T: Send>(count: usize, jobs: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    parallel_heaviest_first(&vec![0; count], jobs, f)
}

/// [`parallel`], starting the heaviest indices first so that a slow one does
/// not start last and hold up the end.
pub fn parallel_heaviest_first<T: Send>(
    weights: &[u64],
    jobs: usize,
    f: impl Fn(usize) -> T + Sync,
) -> Vec<T> {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let count = weights.len();
    let mut order: Vec<usize> = (0..count).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(weights[i]));
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<Option<T>>> = Mutex::new((0..count).map(|_| None).collect());
    std::thread::scope(|scope| {
        for _ in 0..jobs.clamp(1, count.max(1)) {
            scope.spawn(|| {
                while let Some(&i) = order.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let result = f(i);
                    results.lock().unwrap()[i] = Some(result);
                }
            });
        }
    });
    results
        .into_inner()
        .unwrap()
        .into_iter()
        .map(|r| r.expect("every index is processed"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heaviest_start_first_and_results_keep_index_order() {
        let started = std::sync::Mutex::new(Vec::new());
        let results = parallel_heaviest_first(&[3, 9, 0, 9, 5], 1, |i| {
            started.lock().unwrap().push(i);
            i * 10
        });
        assert_eq!(started.into_inner().unwrap(), [1, 3, 4, 0, 2]);
        assert_eq!(results, [0, 10, 20, 30, 40]);
    }
}
