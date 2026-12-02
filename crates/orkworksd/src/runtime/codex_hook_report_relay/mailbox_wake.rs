//! Windows mailbox notifications are wake hints, never report authority.
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;

struct Signal {
    healthy: AtomicBool,
    ready: Notify,
}

impl Signal {
    fn fail(&self) {
        self.healthy.store(false, Ordering::Release);
        self.ready.notify_one();
    }
}

#[derive(Default)]
struct Routes {
    failed: bool,
    mailboxes: HashMap<PathBuf, Arc<Signal>>,
}

impl Routes {
    fn dispatch(&mut self, event: notify::Result<Event>) {
        let event = match event {
            Ok(event) if !event.need_rescan() => event,
            _ => {
                self.failed = true;
                for signal in self.mailboxes.values() {
                    signal.fail();
                }
                return;
            }
        };
        if self.failed || !matches!(event.kind, EventKind::Create(_) | EventKind::Modify(_)) {
            return;
        }
        for path in event.paths {
            if path.file_name().is_some_and(super::is_report_filename) {
                if let Some(signal) = path.parent().and_then(|dir| self.mailboxes.get(dir)) {
                    signal.ready.notify_one();
                }
            }
        }
    }
}

struct Shared {
    watcher: RecommendedWatcher,
    routes: Arc<Mutex<Routes>>,
}

// Registration commands are serialized separately from callback routing. Never
// hold the routes lock across watch/unwatch: the backend may await its worker.
static SHARED: Mutex<Option<Shared>> = Mutex::new(None);

pub(super) struct Subscription {
    path: PathBuf,
    signal: Arc<Signal>,
}

impl Subscription {
    pub(super) fn register(path: &Path) -> Option<Self> {
        let mut shared = SHARED.lock().unwrap();
        if shared.is_none() {
            let routes = Arc::new(Mutex::new(Routes::default()));
            let callback_routes = Arc::clone(&routes);
            let watcher = notify::recommended_watcher(move |event| {
                callback_routes.lock().unwrap().dispatch(event);
            })
            .ok()?;
            *shared = Some(Shared { watcher, routes });
        }
        let pool = shared.as_mut().unwrap();
        let signal = Arc::new(Signal {
            healthy: AtomicBool::new(true),
            ready: Notify::new(),
        });
        {
            let mut routes = pool.routes.lock().unwrap();
            if routes.failed || routes.mailboxes.contains_key(path) {
                return None;
            }
            routes
                .mailboxes
                .insert(path.to_owned(), Arc::clone(&signal));
        }
        if pool
            .watcher
            .watch(path, RecursiveMode::NonRecursive)
            .is_err()
        {
            let empty = {
                let mut routes = pool.routes.lock().unwrap();
                routes.mailboxes.remove(path);
                routes.mailboxes.is_empty()
            };
            if empty {
                *shared = None;
            }
            return None;
        }
        Some(Self {
            path: path.to_owned(),
            signal,
        })
    }

    pub(super) fn healthy(&self) -> bool {
        self.signal.healthy.load(Ordering::Acquire)
    }

    pub(super) async fn notified(&self) {
        self.signal.ready.notified().await;
    }

    #[cfg(test)]
    pub(super) fn mark_failed_for_test(&self) {
        self.signal.fail();
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        let mut shared = SHARED.lock().unwrap();
        let Some(pool) = shared.as_mut() else { return };
        let empty = {
            let mut routes = pool.routes.lock().unwrap();
            routes.mailboxes.remove(&self.path);
            routes.mailboxes.is_empty()
        };
        if pool.watcher.unwatch(&self.path).is_err() {
            pool.routes
                .lock()
                .unwrap()
                .dispatch(Err(notify::Error::generic("mailbox watcher unavailable")));
        }
        if empty {
            *shared = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::{CreateKind, RemoveKind};

    #[tokio::test]
    async fn hints_coalesce_and_failure_wakes_fallback() {
        let signal = Arc::new(Signal {
            healthy: AtomicBool::new(true),
            ready: Notify::new(),
        });
        let path = PathBuf::from("C:/fixture");
        let mut routes = Routes::default();
        routes.mailboxes.insert(path.clone(), signal.clone());
        let report = path.join(format!("{}.json", uuid::Uuid::new_v4().simple()));
        for _ in 0..100 {
            routes.dispatch(Ok(
                Event::new(EventKind::Create(CreateKind::File)).add_path(report.clone())
            ));
        }
        signal.ready.notified().await;
        routes.dispatch(Ok(
            Event::new(EventKind::Remove(RemoveKind::File)).add_path(report)
        ));
        assert!(
            tokio::time::timeout(std::time::Duration::ZERO, signal.ready.notified())
                .await
                .is_err()
        );
        routes.dispatch(Err(notify::Error::generic("fixture failure")));
        assert!(!signal.healthy.load(Ordering::Acquire));
        signal.ready.notified().await;
    }
}
