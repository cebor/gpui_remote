//! The dispatcher the host runs gpui on: the platform's own, except that
//! background work runs on a pool of ours, so `wait-idle` can see what is
//! in flight and when the app last did something.
//!
//! Timers are not activity: `dispatch_after` goes straight to the platform,
//! and a task woken by a timer counts only through the runnable it then
//! dispatches, which a heartbeat filter can rule out by its spawn location.
//! Spawns from gpui_remote's own top-level sources (`src/*.rs`) are the
//! host's bookkeeping and never count.

use std::collections::{HashMap, VecDeque};
use std::panic::Location;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use gpui::{ActivityGuard, PlatformDispatcher, Priority, RunnableVariant, TimerResolutionGuard};

/// Tells periodic work apart from activity by where it was spawned.
pub(crate) type Heartbeat = Box<dyn Fn(&'static Location<'static>) -> bool + Send + Sync>;

/// How long a running background task keeps `wait-idle` from answering; a
/// task that runs longer, or never ends, stops counting.
const TASK_BUSY_MAX: Duration = Duration::from_secs(5);

/// Whether `file` is one of gpui_remote's top-level sources (`src/*.rs`),
/// whose spawns are the host's bookkeeping, never activity.
fn own_file(file: &str) -> bool {
    Path::new(file).parent() == Path::new(file!()).parent()
}

/// When the app last did something, and which background tasks run.
pub(crate) struct Activity {
    last: Mutex<Instant>,
    running: Mutex<HashMap<u64, Instant>>,
    next: AtomicU64,
    heartbeat: Heartbeat,
}

impl Activity {
    pub(crate) fn new(heartbeat: Heartbeat) -> Self {
        Self {
            last: Mutex::new(Instant::now()),
            running: Mutex::new(HashMap::new()),
            next: AtomicU64::new(0),
            heartbeat,
        }
    }

    /// Whether work spawned at `at` counts as activity.
    fn counts(&self, at: &'static Location<'static>) -> bool {
        !((self.heartbeat)(at) || own_file(at.file()))
    }

    pub(crate) fn touch(&self) {
        *self.last.lock().expect("activity") = Instant::now();
    }

    pub(crate) fn last(&self) -> Instant {
        *self.last.lock().expect("activity")
    }

    /// Whether a background task that started within `TASK_BUSY_MAX` of
    /// `now` still runs.
    pub(crate) fn busy(&self, now: Instant) -> bool {
        busy(&self.running.lock().expect("running tasks"), now)
    }
}

fn busy(running: &HashMap<u64, Instant>, now: Instant) -> bool {
    running
        .values()
        .any(|&started| started + TASK_BUSY_MAX > now)
}

type Item = (u64, bool, RunnableVariant);

struct Pool {
    queue: Mutex<VecDeque<Item>>,
    ready: Condvar,
    activity: Arc<Activity>,
}

impl Pool {
    fn start(activity: Arc<Activity>) -> Arc<Self> {
        let pool = Arc::new(Self {
            queue: Mutex::new(VecDeque::new()),
            ready: Condvar::new(),
            activity,
        });
        let threads = std::thread::available_parallelism()
            .map_or(2, |n| n.get())
            .max(2);
        for i in 0..threads {
            let pool = pool.clone();
            std::thread::Builder::new()
                .name(format!("remote-worker-{i}"))
                .spawn(move || pool.work())
                .expect("spawn a worker thread");
        }
        pool
    }

    fn work(&self) {
        loop {
            let (id, counted, runnable) = {
                let mut queue = self.queue.lock().expect("worker queue");
                loop {
                    if let Some(item) = queue.pop_front() {
                        break item;
                    }
                    queue = self.ready.wait(queue).expect("worker queue");
                }
            };
            runnable.run();
            self.activity
                .running
                .lock()
                .expect("running tasks")
                .remove(&id);
            if counted {
                self.activity.touch();
            }
        }
    }
}

pub(crate) struct CountingDispatcher {
    inner: Arc<dyn PlatformDispatcher>,
    activity: Arc<Activity>,
    pool: OnceLock<Arc<Pool>>,
}

impl CountingDispatcher {
    pub(crate) fn new(inner: Arc<dyn PlatformDispatcher>, activity: Arc<Activity>) -> Self {
        Self {
            inner,
            activity,
            pool: OnceLock::new(),
        }
    }

    fn touch_for(&self, runnable: &RunnableVariant) {
        if self.activity.counts(runnable.metadata().location) {
            self.activity.touch();
        }
    }
}

impl PlatformDispatcher for CountingDispatcher {
    fn is_main_thread(&self) -> bool {
        self.inner.is_main_thread()
    }

    /// FIFO on our pool; priorities are ignored.
    fn dispatch(&self, runnable: RunnableVariant, _priority: Priority) {
        let id = self.activity.next.fetch_add(1, Ordering::Relaxed);
        let counted = self.activity.counts(runnable.metadata().location);
        if counted {
            self.activity
                .running
                .lock()
                .expect("running tasks")
                .insert(id, Instant::now());
        }
        let pool = self.pool.get_or_init(|| Pool::start(self.activity.clone()));
        pool.queue
            .lock()
            .expect("worker queue")
            .push_back((id, counted, runnable));
        pool.ready.notify_one();
    }

    fn dispatch_on_main_thread(&self, runnable: RunnableVariant, priority: Priority) {
        self.touch_for(&runnable);
        self.inner.dispatch_on_main_thread(runnable, priority);
    }

    fn dispatch_on_main_thread_when_idle(
        &self,
        runnable: RunnableVariant,
        timeout: Option<Duration>,
    ) {
        self.touch_for(&runnable);
        self.inner
            .dispatch_on_main_thread_when_idle(runnable, timeout);
    }

    fn dispatch_after(&self, duration: Duration, runnable: RunnableVariant) {
        self.inner.dispatch_after(duration, runnable);
    }

    fn idle_time_remaining(&self) -> Option<Duration> {
        self.inner.idle_time_remaining()
    }

    fn spawn_realtime(&self, f: Box<dyn FnOnce() + Send>) {
        self.inner.spawn_realtime(f);
    }

    fn now(&self) -> Instant {
        self.inner.now()
    }

    fn increase_timer_resolution(&self) -> TimerResolutionGuard {
        self.inner.increase_timer_resolution()
    }

    fn prevent_app_nap(&self, reason: &str) -> ActivityGuard {
        self.inner.prevent_app_nap(reason)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn young_tasks_keep_idle_busy_old_ones_do_not() {
        let t0 = Instant::now();
        let at = |s| t0 + Duration::from_secs(s);
        let mut running = HashMap::new();
        assert!(!busy(&running, t0));
        running.insert(1, t0);
        assert!(busy(&running, at(1)));
        assert!(!busy(&running, at(6)));
        running.insert(2, at(3));
        assert!(busy(&running, at(6)));
        assert!(!busy(&running, at(9)));
    }

    #[test]
    fn own_files_are_the_top_level_sources() {
        assert!(own_file(file!()));
        let src = Path::new(file!()).parent().unwrap();
        assert!(own_file(src.join("record.rs").to_str().unwrap()));
        assert!(!own_file(src.join("bin/gpui-remote.rs").to_str().unwrap()));
        assert!(!own_file("examples/demo/main.rs"));
        assert!(!own_file(
            "/home/u/.cargo/registry/src/i/gpui-0.3.0/src/window.rs"
        ));
        let activity = Activity::new(Box::new(|_| false));
        assert!(!activity.counts(Location::caller()));
    }
}
