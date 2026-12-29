use super::detect::parse_version_token;
use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const MAX_CACHE_ENTRIES: usize = 64;

#[derive(Clone, Hash, PartialEq, Eq)]
pub(crate) struct VersionProbeCacheKey {
    pub harness_id: String,
    pub launch_command: String,
    pub executable: PathBuf,
}

pub(crate) struct VersionProbeCache {
    generation: Arc<AtomicU64>,
    entries: Mutex<HashMap<VersionProbeCacheKey, VersionProbeCacheEntry>>,
}

#[derive(Clone)]
struct VersionProbeCacheEntry {
    generation: u64,
    expires_at: Instant,
    version: Option<(u64, u64, u64)>,
}

pub(crate) struct VersionProbeEpoch {
    generation: Arc<AtomicU64>,
    snapshot: u64,
}
impl VersionProbeEpoch {
    pub(crate) fn is_current(&self) -> bool {
        self.generation.load(Ordering::SeqCst) == self.snapshot
    }
}

impl VersionProbeCache {
    pub(crate) fn epoch(&self) -> VersionProbeEpoch {
        VersionProbeEpoch {
            generation: Arc::clone(&self.generation),
            snapshot: self.generation.load(Ordering::SeqCst),
        }
    }
    pub(crate) fn new() -> Self {
        Self {
            generation: Arc::new(AtomicU64::new(0)),
            entries: Mutex::new(HashMap::new()),
        }
    }

    pub(crate) fn bump_generation(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
    }

    pub(crate) async fn probe_or_get<F, Fut>(
        &self,
        key: VersionProbeCacheKey,
        now: Instant,
        positive_ttl: Duration,
        negative_ttl: Duration,
        probe: F,
    ) -> Option<(u64, u64, u64)>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Option<String>>,
    {
        let generation = self.generation.load(Ordering::SeqCst);
        {
            let mut entries = self.entries.lock().unwrap();
            prune_entries(&mut entries, generation, now);
            if let Some(entry) = entries.get(&key) {
                if entry.generation == generation && entry.expires_at > now {
                    return entry.version;
                }
            }
        }

        // Keep the existing reuse window for completed probes, even when
        // the banner is empty or unparseable. Only the numeric result survives.
        let (version, ttl) = match probe().await {
            Some(output) => (parse_version_token(&output), positive_ttl),
            None => (None, negative_ttl),
        };
        let completed_at = Instant::now();
        let expires_at = completed_at + ttl;

        if self.generation.load(Ordering::SeqCst) == generation {
            let mut entries = self.entries.lock().unwrap();
            prune_entries(&mut entries, generation, completed_at);
            entries.insert(
                key,
                VersionProbeCacheEntry {
                    generation,
                    expires_at,
                    version,
                },
            );
            prune_to_capacity(&mut entries);
        }

        version
    }
}

fn prune_entries(
    entries: &mut HashMap<VersionProbeCacheKey, VersionProbeCacheEntry>,
    generation: u64,
    now: Instant,
) {
    entries.retain(|_, entry| entry.generation == generation && entry.expires_at > now);
}

fn prune_to_capacity(entries: &mut HashMap<VersionProbeCacheKey, VersionProbeCacheEntry>) {
    if entries.len() <= MAX_CACHE_ENTRIES {
        return;
    }

    let mut evictions: Vec<_> = entries
        .iter()
        .map(|(key, entry)| (key.clone(), entry.expires_at))
        .collect();
    evictions.sort_by_key(|(_, expires_at)| *expires_at);

    for (key, _) in evictions
        .into_iter()
        .take(entries.len() - MAX_CACHE_ENTRIES)
    {
        entries.remove(&key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    #[test]
    fn read_only_epoch_fences_registry_invalidation() {
        let cache = VersionProbeCache::new();
        let old = cache.epoch();
        assert!(old.is_current());
        cache.bump_generation();
        assert!(!old.is_current());
        assert!(cache.epoch().is_current());
    }

    fn key() -> VersionProbeCacheKey {
        VersionProbeCacheKey {
            harness_id: "copilot".into(),
            launch_command: "copilot".into(),
            executable: PathBuf::from("/tmp/copilot"),
        }
    }

    #[tokio::test]
    async fn unparseable_banner_is_discarded_but_keeps_the_output_ttl() {
        let cache = VersionProbeCache::new();
        let positive = Duration::from_secs(30);
        let negative = Duration::from_secs(5);
        let first = cache
            .probe_or_get(key(), Instant::now(), positive, negative, || async {
                Some("private marker: tool 1.2.3-alpha".into())
            })
            .await;
        assert!(first.is_none());

        let later = Instant::now() + Duration::from_secs(10);
        let cached = cache
            .probe_or_get(key(), later, positive, negative, || async {
                panic!("a completed probe must not retry after only ten seconds")
            })
            .await;
        assert!(cached.is_none());
    }

    #[tokio::test]
    async fn reuses_a_positive_probe_until_ttl_expires() {
        let cache = VersionProbeCache::new();
        let calls = Arc::new(AtomicUsize::new(0));
        let now = Instant::now();

        let first = cache
            .probe_or_get(
                key(),
                now,
                Duration::from_secs(30),
                Duration::from_secs(5),
                {
                    let calls = calls.clone();
                    move || async move {
                        calls.fetch_add(1, Ordering::SeqCst);
                        Some("private banner copilot-cli 1.2.3\nprivate warning".into())
                    }
                },
            )
            .await;
        let second = cache
            .probe_or_get(
                key(),
                now + Duration::from_secs(1),
                Duration::from_secs(30),
                Duration::from_secs(5),
                {
                    let calls = calls.clone();
                    move || async move {
                        calls.fetch_add(1, Ordering::SeqCst);
                        Some("copilot-cli 1.2.3".into())
                    }
                },
            )
            .await;

        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(first, Some((1, 2, 3)));
        assert_eq!(second, Some((1, 2, 3)));
    }

    #[tokio::test]
    async fn reuses_a_negative_probe_for_the_short_negative_ttl() {
        let cache = VersionProbeCache::new();
        let calls = Arc::new(AtomicUsize::new(0));
        let now = Instant::now();

        let first = cache
            .probe_or_get(
                key(),
                now,
                Duration::from_secs(30),
                Duration::from_secs(5),
                {
                    let calls = calls.clone();
                    move || async move {
                        calls.fetch_add(1, Ordering::SeqCst);
                        None
                    }
                },
            )
            .await;
        let second = cache
            .probe_or_get(
                key(),
                now + Duration::from_secs(1),
                Duration::from_secs(30),
                Duration::from_secs(5),
                {
                    let calls = calls.clone();
                    move || async move {
                        calls.fetch_add(1, Ordering::SeqCst);
                        Some("ignored".into())
                    }
                },
            )
            .await;
        let third = cache
            .probe_or_get(
                key(),
                now + Duration::from_secs(6),
                Duration::from_secs(30),
                Duration::from_secs(5),
                {
                    let calls = calls.clone();
                    move || async move {
                        calls.fetch_add(1, Ordering::SeqCst);
                        Some("copilot-cli 1.2.3".into())
                    }
                },
            )
            .await;

        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(first, None);
        assert_eq!(second, None);
        assert_eq!(third, Some((1, 2, 3)));
    }

    #[tokio::test]
    async fn starts_negative_ttl_after_the_probe_completes() {
        let cache = VersionProbeCache::new();
        let calls = Arc::new(AtomicUsize::new(0));
        let started_at = Instant::now();
        let positive_ttl = Duration::from_secs(30);
        let negative_ttl = Duration::from_millis(10);
        let mut probe_completed_at = None;

        let first = cache
            .probe_or_get(key(), started_at, positive_ttl, negative_ttl, {
                let calls = calls.clone();
                let probe_completed_at = &mut probe_completed_at;
                move || async move {
                    calls.fetch_add(1, Ordering::SeqCst);
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    *probe_completed_at = Some(Instant::now());
                    None
                }
            })
            .await;
        let returned_at = Instant::now();
        // Sample the hit inside the completion-relative TTL, independently of
        // how long this test is descheduled after the first call returns.
        let lookup_at = probe_completed_at.unwrap() + negative_ttl / 2;
        let second = cache
            .probe_or_get(key(), lookup_at, positive_ttl, negative_ttl, {
                let calls = calls.clone();
                move || async move {
                    calls.fetch_add(1, Ordering::SeqCst);
                    Some("ignored".into())
                }
            })
            .await;

        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(first, None);
        assert_eq!(second, None);

        // Cache insertion precedes the first call returning, so its negative
        // entry must have expired by this supplied lookup time.
        let third = cache
            .probe_or_get(
                key(),
                returned_at + negative_ttl,
                positive_ttl,
                negative_ttl,
                {
                    let calls = calls.clone();
                    move || async move {
                        calls.fetch_add(1, Ordering::SeqCst);
                        Some("copilot-cli 1.2.3".into())
                    }
                },
            )
            .await;
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(third, Some((1, 2, 3)));
    }

    #[tokio::test]
    async fn bump_generation_invalidates_an_entry_before_ttl_expires() {
        let cache = VersionProbeCache::new();
        let calls = Arc::new(AtomicUsize::new(0));
        let now = Instant::now();

        let first = cache
            .probe_or_get(
                key(),
                now,
                Duration::from_secs(30),
                Duration::from_secs(5),
                {
                    let calls = calls.clone();
                    move || async move {
                        calls.fetch_add(1, Ordering::SeqCst);
                        Some("copilot-cli 1.2.3".into())
                    }
                },
            )
            .await;
        cache.bump_generation();
        let second = cache
            .probe_or_get(
                key(),
                now + Duration::from_secs(1),
                Duration::from_secs(30),
                Duration::from_secs(5),
                {
                    let calls = calls.clone();
                    move || async move {
                        calls.fetch_add(1, Ordering::SeqCst);
                        Some("copilot-cli 1.2.4".into())
                    }
                },
            )
            .await;

        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(first, Some((1, 2, 3)));
        assert_eq!(second, Some((1, 2, 4)));
    }
}
