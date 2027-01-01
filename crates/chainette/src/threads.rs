//! Evaluation of independent items on several threads.

use std::panic;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

/// Returns the result of `evaluate` for each item, in the order of the items.
///
/// The calling thread is one of the threads. If the system cannot create a further thread, the
/// existing ones evaluate all items. A panic in `evaluate` continues in the calling thread.
pub(crate) fn map<T: Sync, R: Send>(
    threads: usize,
    items: &[T],
    evaluate: impl Fn(&T) -> R + Sync,
) -> Vec<R> {
    let further = threads.min(items.len()).saturating_sub(1);
    if further == 0 {
        return items.iter().map(evaluate).collect();
    }
    let next = AtomicUsize::new(0);
    let evaluate_next = || {
        let mut results = Vec::new();
        while let Some((position, item)) = {
            let position = next.fetch_add(1, Ordering::Relaxed);
            items.get(position).map(|item| (position, item))
        } {
            results.push((position, evaluate(item)));
        }
        results
    };
    let mut results = thread::scope(|scope| {
        let create = || thread::Builder::new().spawn_scoped(scope, evaluate_next);
        let created: Vec<_> = (0..further).map_while(|_| create().ok()).collect();
        let mut results = evaluate_next();
        for thread in created {
            match thread.join() {
                Ok(more) => results.extend(more),
                Err(reason) => panic::resume_unwind(reason),
            }
        }
        results
    });
    results.sort_unstable_by_key(|&(position, _)| position);
    results.into_iter().map(|(_, result)| result).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::sync::{Barrier, Mutex};

    #[test]
    fn the_results_have_the_order_of_the_items() {
        let items: Vec<usize> = (0..200).collect();
        let expected: Vec<usize> = items.iter().map(|item| item * 3).collect();
        for threads in [0, 1, 2, 7, 500] {
            assert_eq!(map(threads, &items, |item| item * 3), expected);
        }
        assert!(map(4, &[], |item: &usize| *item).is_empty());
    }

    #[test]
    fn the_items_are_evaluated_at_the_same_time() {
        let (all_started, used) = (Barrier::new(3), Mutex::new(BTreeSet::new()));
        map(3, &[(); 3], |()| {
            all_started.wait();
            let id = format!("{:?}", thread::current().id());
            used.lock().unwrap().insert(id);
        });
        assert_eq!(used.into_inner().unwrap().len(), 3);
    }

    #[test]
    fn a_panic_continues_in_the_calling_thread() {
        for failing in 0..8 {
            let items: Vec<usize> = (0..8).collect();
            let result = panic::catch_unwind(|| {
                map(4, &items, |&item| assert!(item != failing, "item {item}"));
            });
            let reason = result.unwrap_err();
            let reason = reason.downcast_ref::<String>().unwrap();
            assert!(reason.contains(&format!("item {failing}")), "{reason}");
        }
    }
}
