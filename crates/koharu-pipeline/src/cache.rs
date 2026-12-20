//! libtorch's caching allocator keeps the memory of the tensors it frees for its
//! own next allocations, and the device counts it as used: it grows page by
//! page, as pages need different sizes, and a model unloaded or replaced leaves
//! its memory there until Koharu quits. It is emptied where models leave
//! (`AcceleratorGate::recover`, a replaced pipeline configuration) and when the
//! last run ends, never between the pages of one.

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

/// Empties libtorch's cache on `device`, on a blocking thread: freeing device
/// memory waits for the device.
pub(crate) async fn empty(device: &koharu_ml::Device) {
    let device = device.clone();
    if let Err(error) = tokio::task::spawn_blocking(move || koharu_ml::empty_cache(&device)).await {
        tracing::warn!(%error, "libtorch's cache wasn't emptied");
    }
}

/// One call of `Pipeline::execute`, counted from when it waits for its turn to
/// when it ends, however it ends.
pub(crate) struct Run(Arc<AtomicUsize>);

impl Run {
    pub(crate) fn begin(count: &Arc<AtomicUsize>) -> Self {
        count.fetch_add(1, Ordering::AcqRel);
        Self(count.clone())
    }

    /// Whether no other call is running or waiting for its turn: the caches
    /// are emptied for the last, not between runs that follow each other.
    pub(crate) fn is_last(&self) -> bool {
        self.0.load(Ordering::Acquire) == 1
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_last_of_the_runs_in_flight_is_last() {
        let count = Arc::new(AtomicUsize::new(0));
        let first = Run::begin(&count);
        assert!(first.is_last());
        let second = Run::begin(&count);
        assert!(!first.is_last() && !second.is_last());
        drop(first);
        assert!(second.is_last());
        drop(second);
        assert_eq!(count.load(Ordering::Acquire), 0);
    }
}
