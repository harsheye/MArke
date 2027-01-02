// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.


use parking_lot::{Condvar, Mutex};
use std::collections::{HashSet, VecDeque};
use std::hash::Hash;
use std::sync::Arc;
use std::time::Duration;

pub const IDLE_EXIT: Duration = Duration::from_secs(30);

struct State<K> {
    queue: VecDeque<K>,
    wanted: HashSet<K>,
    in_flight: HashSet<K>,
    delivered: HashSet<K>,
    taken_early: HashSet<K>,
    workers: usize,
    idle: usize,
    shutdown: bool,
}

type Work<K> = Box<dyn Fn(&K, &dyn Fn() -> bool) + Send + Sync>;

struct Shared<K> {
    state: Mutex<State<K>>,
    ready: Condvar,
    name: String,
    max_workers: usize,
    idle_exit: Duration,
    work: Work<K>,
}

impl<K: Eq + Hash> Shared<K> {
    fn still_wanted(&self, key: &K) -> bool {
        let state = self.state.lock();
        !state.shutdown && state.wanted.contains(key)
    }
}

pub struct Loader<K> {
    shared: Arc<Shared<K>>,
}

impl<K> Loader<K>
where
    K: Clone + Eq + Hash + Send + 'static,
{
    pub fn new(name: &str, threads: usize, work: impl Fn(&K) + Send + Sync + 'static) -> Self {
        Self::with_idle_exit(name, threads, IDLE_EXIT, work)
    }

    pub fn with_idle_exit(
        name: &str,
        threads: usize,
        idle_exit: Duration,
        work: impl Fn(&K) + Send + Sync + 'static,
    ) -> Self {
        Self::build(
            name,
            threads,
            idle_exit,
            Box::new(move |key: &K, _: &dyn Fn() -> bool| work(key)),
        )
    }

    pub fn cancellable(
        name: &str,
        threads: usize,
        work: impl Fn(&K, &dyn Fn() -> bool) + Send + Sync + 'static,
    ) -> Self {
        Self::build(name, threads, IDLE_EXIT, Box::new(work))
    }

    fn build(name: &str, threads: usize, idle_exit: Duration, work: Work<K>) -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                queue: VecDeque::new(),
                wanted: HashSet::new(),
                in_flight: HashSet::new(),
                delivered: HashSet::new(),
                taken_early: HashSet::new(),
                workers: 0,
                idle: 0,
                shutdown: false,
            }),
            ready: Condvar::new(),
            name: name.to_owned(),
            max_workers: threads.max(1),
            idle_exit,
            work,
        });
        Self { shared }
    }

    pub fn set_wanted(&self, keys: Vec<K>) {
        let mut state = self.shared.state.lock();
        state.wanted = keys.iter().cloned().collect();
        let queue: VecDeque<K> = keys
            .into_iter()
            .filter(|k| !state.in_flight.contains(k) && !state.delivered.contains(k))
            .collect();
        state.queue = queue;
        let missing = state
            .queue
            .len()
            .saturating_sub(state.idle)
            .min(self.shared.max_workers.saturating_sub(state.workers));
        let first = state.workers;
        state.workers += missing;
        drop(state);
        self.shared.ready.notify_all();
        for index in first..first + missing {
            let shared = Arc::clone(&self.shared);
            let spawned = std::thread::Builder::new()
                .name(format!("{}-{index}", self.shared.name))
                .spawn(move || worker(&shared));
            if let Err(err) = spawned {
                self.shared.state.lock().workers -= 1;
                log::error!("failed to spawn {} worker thread: {err}", self.shared.name);
            }
        }
    }

    pub fn acknowledge(&self, key: &K) {
        let mut state = self.shared.state.lock();
        state.delivered.remove(key);
        if state.in_flight.contains(key) {
            state.taken_early.insert(key.clone());
        }
    }

    pub fn queued(&self) -> usize {
        self.shared.state.lock().queue.len()
    }

    pub fn workers(&self) -> usize {
        self.shared.state.lock().workers
    }

    pub fn threads(&self) -> usize {
        self.shared.max_workers
    }

    pub fn in_flight(&self) -> Vec<K> {
        let state = self.shared.state.lock();
        state
            .in_flight
            .iter()
            .filter(|key| !state.taken_early.contains(*key))
            .cloned()
            .collect()
    }
}

impl<K> Drop for Loader<K> {
    fn drop(&mut self) {
        let mut state = self.shared.state.lock();
        state.shutdown = true;
        state.queue.clear();
        drop(state);
        self.shared.ready.notify_all();
    }
}

fn worker<K: Clone + Eq + Hash>(shared: &Shared<K>) {
    loop {
        let key = {
            let mut state = shared.state.lock();
            loop {
                if state.shutdown {
                    state.workers -= 1;
                    drop(state);
                    return;
                }
                if let Some(key) = state.queue.pop_front() {
                    if state.wanted.contains(&key)
                        && !state.in_flight.contains(&key)
                        && !state.delivered.contains(&key)
                    {
                        state.in_flight.insert(key.clone());
                        drop(state);
                        break key;
                    }
                    continue;
                }
                state.idle += 1;
                let waited = shared.ready.wait_for(&mut state, shared.idle_exit);
                state.idle -= 1;
                if waited.timed_out() && state.queue.is_empty() {
                    state.workers -= 1;
                    drop(state);
                    return;
                }
            }
        };
        let still_wanted = || shared.still_wanted(&key);
        let ok = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            (shared.work)(&key, &still_wanted);
        }))
        .is_ok();
        let mut state = shared.state.lock();
        state.in_flight.remove(&key);
        let taken = state.taken_early.remove(&key);
        if ok && !taken {
            state.delivered.insert(key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn recorder() -> (Arc<Mutex<Vec<u32>>>, impl Fn(&u32) + Send + Sync + 'static) {
        let done = Arc::new(Mutex::new(Vec::new()));
        let d = Arc::clone(&done);
        (done, move |k: &u32| d.lock().push(*k))
    }

    fn wait_for(pred: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !pred() {
            assert!(Instant::now() < deadline, "timed out");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn processes_in_priority_order_and_drops_unwanted() {
        let (gate_tx, gate_rx) = flume::unbounded::<()>();
        let (done, record) = recorder();
        let loader = Loader::new("t", 1, move |k: &u32| {
            if *k == 0 {
                let _ = gate_rx.recv();
            }
            record(k);
        });
        loader.set_wanted(vec![0]);
        wait_for(|| loader.queued() == 0);
        loader.set_wanted(vec![0, 1, 2, 3, 4, 5]);
        loader.set_wanted(vec![9, 4]);
        gate_tx.send(()).unwrap();
        wait_for(|| done.lock().len() == 3);
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(*done.lock(), [0, 9, 4]);
    }

    #[test]
    fn hung_item_does_not_block_other_workers() {
        let (_gate_tx, gate_rx) = flume::unbounded::<()>();
        let (done, record) = recorder();
        let loader = Loader::new("t", 2, move |k: &u32| {
            if *k == 666 {
                let _ = gate_rx.recv();
            }
            record(k);
        });
        loader.set_wanted(vec![666, 1, 2, 3]);
        wait_for(|| done.lock().len() == 3);
        loader.set_wanted(vec![666, 4]);
        wait_for(|| done.lock().len() == 4);
        assert_eq!(loader.queued(), 0);
    }

    #[test]
    fn a_hung_item_stays_in_flight_after_it_is_dropped() {
        let (gate_tx, gate_rx) = flume::unbounded::<()>();
        let loader = Loader::new("t", 1, move |k: &u32| {
            if *k == 1 {
                let _ = gate_rx.recv();
            }
        });
        assert!(loader.in_flight().is_empty());
        loader.set_wanted(vec![1, 2]);
        wait_for(|| loader.in_flight() == [1]);
        loader.set_wanted(vec![3]);
        assert_eq!(loader.in_flight(), [1], "scrolled away, still hung");
        gate_tx.send(()).unwrap();
        wait_for(|| loader.in_flight().is_empty());
    }

    #[test]
    fn cancellable_work_hears_when_its_item_is_no_longer_wanted() {
        let (step_tx, step_rx) = flume::unbounded::<()>();
        let (seen_tx, seen_rx) = flume::unbounded::<bool>();
        let loader = Loader::cancellable("t", 1, move |k: &u32, wanted: &dyn Fn() -> bool| {
            if *k != 1 {
                return;
            }
            for _ in 0..2 {
                let _ = step_rx.recv();
                let _ = seen_tx.send(wanted());
            }
        });
        loader.set_wanted(vec![1]);
        step_tx.send(()).unwrap();
        assert!(seen_rx.recv().unwrap(), "wanted while the UI asks for it");
        loader.set_wanted(vec![2]);
        step_tx.send(()).unwrap();
        assert!(
            !seen_rx.recv().unwrap(),
            "no longer wanted once it scrolled away"
        );
    }

    #[test]
    fn a_taken_result_is_not_in_flight() {
        let (sent_tx, sent_rx) = flume::unbounded::<()>();
        let (release_tx, release_rx) = flume::unbounded::<()>();
        let loader = Loader::new("t", 1, move |_: &u32| {
            let _ = sent_tx.send(());
            let _ = release_rx.recv();
        });
        loader.set_wanted(vec![1]);
        sent_rx.recv().unwrap();
        assert_eq!(loader.in_flight(), [1], "under way, result not taken");
        loader.acknowledge(&1);
        assert!(loader.in_flight().is_empty(), "taken: its place is free");
        release_tx.send(()).unwrap();
    }

    #[test]
    fn delivered_items_wait_for_acknowledge() {
        let (done, record) = recorder();
        let loader = Loader::new("t", 1, record);
        loader.set_wanted(vec![7]);
        wait_for(|| done.lock().len() == 1);
        loader.set_wanted(vec![8, 7]);
        wait_for(|| done.lock().len() == 2);
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(*done.lock(), [7, 8]);
        loader.acknowledge(&7);
        loader.set_wanted(vec![7]);
        wait_for(|| done.lock().len() == 3);
    }

    #[test]
    fn acknowledge_before_work_returns_does_not_block_a_reload() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let (sent_tx, sent_rx) = flume::unbounded::<()>();
        let (release_tx, release_rx) = flume::unbounded::<()>();
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&calls);
        let loader = Loader::new("t", 1, move |_: &u32| {
            let first = counted.fetch_add(1, Ordering::SeqCst) == 0;
            let _ = sent_tx.send(());
            if first {
                let _ = release_rx.recv();
            }
        });
        loader.set_wanted(vec![1]);
        sent_rx.recv().unwrap();
        loader.acknowledge(&1);
        release_tx.send(()).unwrap();
        wait_for(|| loader.shared.state.lock().in_flight.is_empty());
        loader.set_wanted(vec![1]);
        let again = sent_rx.recv_timeout(Duration::from_secs(1));
        assert!(again.is_ok(), "acknowledged item was never loaded again");
    }

    #[test]
    fn panicking_work_only_fails_that_item() {
        let (done, record) = recorder();
        let loader = Loader::new("t", 1, move |k: &u32| {
            assert!(*k != 1, "broken image");
            record(k);
        });
        loader.set_wanted(vec![1, 2]);
        wait_for(|| done.lock().len() == 1);
        assert_eq!(*done.lock(), [2]);
    }

    #[test]
    fn workers_start_with_work_and_end_when_idle() {
        let (done, record) = recorder();
        let loader = Loader::with_idle_exit("t", 3, Duration::from_millis(300), record);
        assert_eq!(loader.workers(), 0);
        loader.set_wanted(vec![1]);
        assert_eq!(loader.workers(), 1, "one item needs one worker");
        wait_for(|| done.lock().len() == 1);
        wait_for(|| loader.workers() == 0);

        loader.set_wanted(vec![2, 3, 4, 5]);
        assert_eq!(loader.workers(), 3, "never more than the limit");
        wait_for(|| done.lock().len() == 5);
        wait_for(|| loader.workers() == 0);
        let mut done = done.lock().clone();
        done.sort_unstable();
        assert_eq!(done, [1, 2, 3, 4, 5]);
    }

    #[test]
    fn a_waiting_worker_takes_new_work() {
        let (done, record) = recorder();
        let loader = Loader::with_idle_exit("t", 3, Duration::from_secs(30), record);
        loader.set_wanted(vec![1]);
        wait_for(|| done.lock().len() == 1);
        wait_for(|| loader.shared.state.lock().idle == 1);
        loader.set_wanted(vec![2]);
        wait_for(|| done.lock().len() == 2);
        assert_eq!(loader.workers(), 1);
    }
}
