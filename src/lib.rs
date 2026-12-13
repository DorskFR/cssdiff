pub mod a11y;
pub mod checks;
pub mod content;
pub mod diff;
pub mod emulate;
pub mod fonts;
pub mod geometry;
pub mod lang;
pub mod layout;
pub mod lines;
pub mod net;
pub mod page;
pub mod property;
pub mod report;
pub mod site;
pub mod tokens;

pub use diff::{Change, PageDiff, Side, Unmatched, diff_page};
pub use page::{Device, Size, State};
pub use property::{Mode, Property};

/// `f(0..count)` on up to `jobs` threads, results in index order.
pub fn parallel<T: Send>(count: usize, jobs: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<Option<T>>> = Mutex::new((0..count).map(|_| None).collect());
    std::thread::scope(|scope| {
        for _ in 0..jobs.clamp(1, count.max(1)) {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= count {
                        break;
                    }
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
