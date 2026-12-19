//! Authenticated package evidence only. This module never changes grants.
use super::{parse_strict_json, storage::Owner};
use base64::{engine::general_purpose::STANDARD, Engine};
use ed25519_dalek::{pkcs8::DecodePublicKey, Signature, VerifyingKey};
use serde::Deserialize;
use std::{
    path::Path,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(super) use tests::fixture_catalog;

const SCOPE: &str = "orkworks.codex.darwin-arm64.v1";
const TTL: u64 = 7 * 86400;
const MAX_BYTES: usize = 32 * 1024;
// A reviewed pin change must not strand the new client behind the old signature.
fn cache_name(key: &VerifyingKey) -> String {
    format!("signed-codex-{}.json", hex::encode(key.as_bytes()))
}

const URL: &str =
    "https://raw.githubusercontent.com/Rambolarsen/orkworks/codex-release-list/catalog.json";
const PIN: &str = include_str!("../../resources/codex-catalog.pub");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    payload: String,
    signature: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Payload {
    scope: String,
    issued_at: u64,
    entries: Vec<([u32; 3], String)>,
}

// Only authenticated payloads can become catalogs. In particular, a
// deserialized JSON payload alone cannot be passed to the grant store.
#[derive(PartialEq, Eq)]
pub(super) struct Catalog {
    issued_at: u64,
    entries: Vec<([u32; 3], String)>,
}

impl std::fmt::Debug for Catalog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Catalog")
            .field("issued_at", &self.issued_at)
            .finish_non_exhaustive()
    }
}

impl Catalog {
    pub(super) fn admission_window(
        &self,
        version: [u32; 3],
        measurement: &[u8; 32],
    ) -> Option<std::ops::Range<SystemTime>> {
        if !self.matches(version, measurement, time().ok()?) {
            return None;
        }
        let start = UNIX_EPOCH.checked_add(Duration::from_secs(self.issued_at))?;
        Some(start..start.checked_add(Duration::from_secs(TTL))?)
    }

    fn fresh(&self, now: u64) -> bool {
        now.checked_sub(self.issued_at).is_some_and(|age| age < TTL)
    }

    pub(super) fn matches(&self, version: [u32; 3], measurement: &[u8; 32], now: u64) -> bool {
        self.fresh(now)
            && self
                .entries
                .iter()
                .any(|(v, hash)| *v == version && *hash == hex::encode(measurement))
    }

    // An update may append versions and evict only the oldest entries.
    fn succeeds(&self, old: &Self) -> bool {
        if self.issued_at <= old.issued_at {
            return self == old;
        }
        let start = self.entries[0].0;
        let retained = old.entries.partition_point(|(v, _)| *v < start);
        (retained == 0 || self.entries.len() == 128)
            && self.entries.starts_with(&old.entries[retained..])
    }
}

fn authenticate(bytes: &[u8], key: &VerifyingKey) -> Result<Catalog, ()> {
    let env: Envelope = parse_strict_json(bytes, MAX_BYTES).map_err(|_| ())?;
    let payload = STANDARD.decode(env.payload).map_err(|_| ())?;
    let signature =
        Signature::from_slice(&STANDARD.decode(env.signature).map_err(|_| ())?).map_err(|_| ())?;
    key.verify_strict(&payload, &signature).map_err(|_| ())?;
    let list: Payload = parse_strict_json(&payload, MAX_BYTES).map_err(|_| ())?;
    if list.scope != SCOPE
        || list.issued_at == 0
        || !(1..=128).contains(&list.entries.len())
        || list.entries.windows(2).any(|pair| pair[0].0 >= pair[1].0)
        || list.entries.iter().any(|(_, hash)| !super::digest(hash))
    {
        return Err(());
    }
    Ok(Catalog {
        issued_at: list.issued_at,
        entries: list.entries,
    })
}

fn verify(
    bytes: &[u8],
    key: &VerifyingKey,
    now: u64,
    old: Option<&Catalog>,
) -> Result<Catalog, ()> {
    let list = authenticate(bytes, key)?;
    if !list.fresh(now) || old.is_some_and(|prev| !list.succeeds(prev)) {
        return Err(());
    }
    Ok(list)
}

fn time() -> Result<u64, ()> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| ())?
        .as_secs())
}

async fn download() -> Result<Vec<u8>, ()> {
    let client = reqwest::Client::builder()
        .https_only(true)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(12))
        .build()
        .map_err(|_| ())?;
    let mut response = client.get(URL).send().await.map_err(|_| ())?;
    if response.status() != reqwest::StatusCode::OK {
        return Err(());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| ())? {
        if chunk.len() > MAX_BYTES - bytes.len() {
            return Err(());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

fn cached(owner: &Owner, key: &VerifyingKey) -> Result<Option<Catalog>, ()> {
    owner
        .read(&cache_name(key), MAX_BYTES)
        .map_err(|_| ())?
        .map(|bytes| authenticate(&bytes, key))
        .transpose()
}

fn publish(dir: &Path, key: &VerifyingKey, bytes: &[u8], now: u64) -> Result<Catalog, ()> {
    let owner = Owner::acquire(dir).map_err(|_| ())?;
    let old = cached(&owner, key)?;
    let next = verify(bytes, key, now, old.as_ref())?;
    if old.as_ref() != Some(&next) {
        owner.write(&cache_name(key), bytes).map_err(|_| ())?;
    }
    Ok(next)
}

/// Refresh on verified-update use only. Hold no storage lock over the network.
/// A missing pin disables remote access, including on source-only builds.
pub(super) async fn refresh(dir: &Path) -> Result<Catalog, ()> {
    static REFRESH: tokio::sync::Mutex<Option<Instant>> = tokio::sync::Mutex::const_new(None);
    let key = VerifyingKey::from_public_key_der(&STANDARD.decode(PIN.trim()).map_err(|_| ())?)
        .map_err(|_| ())?;
    let mut retry = REFRESH.lock().await;
    refresh_with(dir, &key, &mut retry, download()).await
}

async fn refresh_with(
    dir: &Path,
    key: &VerifyingKey,
    retry: &mut Option<Instant>,
    fetch: impl std::future::Future<Output = Result<Vec<u8>, ()>>,
) -> Result<Catalog, ()> {
    let now = time()?;
    let old = cached(&Owner::acquire(dir).map_err(|_| ())?, key)?;
    if let Some(previous) = &old {
        if previous.issued_at > now {
            return Err(());
        }
        if now - previous.issued_at < 6 * 3600 {
            return old.ok_or(());
        }
    }
    if retry.is_some_and(|after| Instant::now() < after) {
        return old.filter(|list| list.fresh(now)).ok_or(());
    }
    *retry = Some(Instant::now() + Duration::from_secs(900));
    if let Ok(bytes) = fetch.await {
        if let Ok(next) = publish(dir, key, &bytes, time()?) {
            *retry = Some(Instant::now() + Duration::from_secs(6 * 3600));
            return Ok(next);
        }
    }
    let now = time()?;
    cached(&Owner::acquire(dir).map_err(|_| ())?, key)?
        .filter(|list| list.fresh(now))
        .ok_or(())
}
