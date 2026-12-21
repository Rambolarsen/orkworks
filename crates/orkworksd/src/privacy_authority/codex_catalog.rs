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

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Product {
    Codex,
    Claude,
}
const CLAUDE_SCOPE: &str = "orkworks.claude-code.darwin-arm64.v1";
const CLAUDE_PIN: &str = include_str!("../../../../scripts/claude-catalog/catalog.pub");
const CLAUDE_URL: &str =
    "https://raw.githubusercontent.com/Rambolarsen/orkworks/claude-release-list/catalog.json";
const SCOPE: &str = "orkworks.codex.darwin-arm64.v1";
const TTL: u64 = 7 * 86400;
const MAX_BYTES: usize = 32 * 1024;
// A reviewed pin change must not strand the new client behind the old signature.
fn cache_name(product: Product, key: &VerifyingKey) -> String {
    let name = match product {
        Product::Claude => "claude",
        Product::Codex => "codex",
    };
    format!("signed-{name}-{}.json", hex::encode(key.as_bytes()))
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
    entries: Vec<Row>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Row {
    Codex([u32; 3], String),
    Claude([u32; 3], String, u64),
}

// Only authenticated payloads can become catalogs. In particular, a
// deserialized JSON payload alone cannot be passed to the grant store.
#[derive(PartialEq, Eq)]
pub(super) struct Catalog {
    issued_at: u64,
    entries: Vec<([u32; 3], String, Option<u64>)>,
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

    pub(super) fn claude_window(
        &self,
        version: [u32; 3],
        measurement: &[u8; 32],
        size: u64,
    ) -> Option<std::ops::Range<SystemTime>> {
        let (hash, bytes) = self.claude_release(version)?;
        if hash != *measurement || size != bytes {
            return None;
        }
        let start = UNIX_EPOCH.checked_add(Duration::from_secs(self.issued_at))?;
        Some(start..start.checked_add(Duration::from_secs(TTL))?)
    }
    pub(super) fn claude_release(&self, version: [u32; 3]) -> Option<([u8; 32], u64)> {
        if !self.fresh(time().ok()?) {
            return None;
        }
        let (_, hash, size) = self.entries.iter().find(|(v, _, _)| *v == version)?;
        let mut digest = [0; 32];
        hex::decode_to_slice(hash, &mut digest).ok()?;
        Some((digest, (*size)?))
    }

    fn fresh(&self, now: u64) -> bool {
        now.checked_sub(self.issued_at).is_some_and(|age| age < TTL)
    }

    pub(super) fn matches(&self, version: [u32; 3], measurement: &[u8; 32], now: u64) -> bool {
        self.fresh(now)
            && self.entries.iter().any(|(v, hash, size)| {
                size.is_none() && *v == version && *hash == hex::encode(measurement)
            })
    }

    // An update may append versions and evict only the oldest entries.
    fn succeeds(&self, old: &Self) -> bool {
        if self.issued_at <= old.issued_at {
            return self == old;
        }
        let start = self.entries[0].0;
        let retained = old.entries.partition_point(|(v, _, _)| *v < start);
        (retained == 0 || self.entries.len() == 128)
            && self.entries.starts_with(&old.entries[retained..])
    }
}

fn authenticate_for(bytes: &[u8], key: &VerifyingKey, product: Product) -> Result<Catalog, ()> {
    let env: Envelope = parse_strict_json(bytes, MAX_BYTES).map_err(|_| ())?;
    let payload = STANDARD.decode(env.payload).map_err(|_| ())?;
    let signature =
        Signature::from_slice(&STANDARD.decode(env.signature).map_err(|_| ())?).map_err(|_| ())?;
    key.verify_strict(&payload, &signature).map_err(|_| ())?;
    let list: Payload = parse_strict_json(&payload, MAX_BYTES).map_err(|_| ())?;
    let scope = match product {
        Product::Codex => SCOPE,
        Product::Claude => CLAUDE_SCOPE,
    };
    if list.scope != scope || list.issued_at == 0 || !(1..=128).contains(&list.entries.len()) {
        return Err(());
    }
    let mut entries = Vec::with_capacity(list.entries.len());
    for row in list.entries {
        let entry = match (product, row) {
            (Product::Codex, Row::Codex(v, h)) => (v, h, None),
            (Product::Claude, Row::Claude(v, h, n)) if (1..=512 * 1024 * 1024).contains(&n) => {
                (v, h, Some(n))
            }
            _ => return Err(()),
        };
        if !super::digest(&entry.1) {
            return Err(());
        }
        entries.push(entry);
    }
    if entries.windows(2).any(|pair| pair[0].0 >= pair[1].0) {
        return Err(());
    }
    Ok(Catalog {
        issued_at: list.issued_at,
        entries,
    })
}

fn verify(
    product: Product,
    bytes: &[u8],
    key: &VerifyingKey,
    now: u64,
    old: Option<&Catalog>,
) -> Result<Catalog, ()> {
    let list = authenticate_for(bytes, key, product)?;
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

async fn download(url: &str) -> Result<Vec<u8>, ()> {
    let client = reqwest::Client::builder()
        .https_only(true)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(12))
        .build()
        .map_err(|_| ())?;
    let mut response = client.get(url).send().await.map_err(|_| ())?;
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

fn cached(product: Product, owner: &Owner, key: &VerifyingKey) -> Result<Option<Catalog>, ()> {
    owner
        .read(&cache_name(product, key), MAX_BYTES)
        .map_err(|_| ())?
        .map(|bytes| authenticate_for(&bytes, key, product))
        .transpose()
}

// Offline only. Never replace a rejected cache with the bundled baseline.
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub(super) fn inventory_catalog(dir: &Path) -> Result<Catalog, ()> {
    let key =
        VerifyingKey::from_public_key_der(&STANDARD.decode(CLAUDE_PIN.trim()).map_err(|_| ())?)
            .map_err(|_| ())?;
    let bundled = authenticate_for(
        include_bytes!("../../resources/claude-inventory-catalog.json"),
        &key,
        Product::Claude,
    )?;
    let owner = Owner::acquire(dir).map_err(|_| ())?;
    match cached(Product::Claude, &owner, &key)? {
        Some(local) if local.succeeds(&bundled) => Ok(local),
        Some(local) if !bundled.succeeds(&local) => Err(()),
        _ => Ok(bundled),
    }
}

fn publish(
    product: Product,
    dir: &Path,
    key: &VerifyingKey,
    bytes: &[u8],
    now: u64,
) -> Result<Catalog, ()> {
    let owner = Owner::acquire(dir).map_err(|_| ())?;
    let old = cached(product, &owner, key)?;
    let next = verify(product, bytes, key, now, old.as_ref())?;
    if old.as_ref() != Some(&next) {
        owner
            .write(&cache_name(product, key), bytes)
            .map_err(|_| ())?;
    }
    Ok(next)
}

/// Refresh on verified-update use only. Hold no storage lock over the network.
/// A missing pin disables remote access, including on source-only builds.
pub(super) async fn refresh(
    dir: &Path,
    refresh: &tokio::sync::Mutex<Option<Instant>>,
) -> Result<Catalog, ()> {
    refresh_product(dir, refresh, Product::Codex).await
}

pub(super) async fn refresh_product(
    dir: &Path,
    refresh: &tokio::sync::Mutex<Option<Instant>>,
    product: Product,
) -> Result<Catalog, ()> {
    let (pin, url) = match product {
        Product::Codex => (PIN, URL),
        Product::Claude => (CLAUDE_PIN, CLAUDE_URL),
    };
    let key = VerifyingKey::from_public_key_der(&STANDARD.decode(pin.trim()).map_err(|_| ())?)
        .map_err(|_| ())?;
    let mut retry = refresh.lock().await;
    refresh_with(product, dir, &key, &mut retry, download(url)).await
}

async fn refresh_with(
    product: Product,
    dir: &Path,
    key: &VerifyingKey,
    retry: &mut Option<Instant>,
    fetch: impl std::future::Future<Output = Result<Vec<u8>, ()>>,
) -> Result<Catalog, ()> {
    let now = time()?;
    let old = cached(product, &Owner::acquire(dir).map_err(|_| ())?, key)?;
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
        if let Ok(next) = publish(product, dir, key, &bytes, time()?) {
            *retry = Some(Instant::now() + Duration::from_secs(6 * 3600));
            return Ok(next);
        }
    }
    let now = time()?;
    cached(product, &Owner::acquire(dir).map_err(|_| ())?, key)?
        .filter(|list| list.fresh(now))
        .ok_or(())
}
