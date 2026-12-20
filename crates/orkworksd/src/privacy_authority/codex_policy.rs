//! Cross-route policy. Only explicit review or an existing verified grant
//! can request package evidence. Ordinary previews never opt a user in.
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
use super::{verified_claude::native as claude, verified_codex::native as codex};
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
enum VerifiedImage {
    Codex(codex::VerifiedImage),
    Claude(claude::VerifiedImage),
}
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[derive(PartialEq, Eq)]
enum ReviewIdentity {
    Codex(codex::ReviewIdentity),
    Claude(claude::ReviewIdentity),
}
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
impl ReviewIdentity {
    fn current(&self) -> bool {
        match self {
            Self::Codex(i) => i.current(),
            Self::Claude(i) => i.current(),
        }
    }
}
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
impl VerifiedImage {
    fn executable(&self) -> PathBuf {
        match self {
            Self::Codex(i) => i.executable(),
            Self::Claude(i) => i.executable(),
        }
    }
    fn evidence(&self) -> std::io::Result<&super::codex_updates::Candidate> {
        match self {
            Self::Codex(i) => i.evidence(),
            Self::Claude(i) => i.evidence(),
        }
    }
    fn review_identity(&self) -> ReviewIdentity {
        match self {
            Self::Codex(i) => ReviewIdentity::Codex(i.review_identity()),
            Self::Claude(i) => ReviewIdentity::Claude(i.review_identity()),
        }
    }
}
use super::{codex_updates::Observed, Binding, Error, Revision, Snapshot, Store};
use crate::{harness::definition::DefinitionOrigin, AppState};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};
#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
enum VerifiedImage {}
#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
#[derive(PartialEq, Eq)]
enum ReviewIdentity {}
#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
impl ReviewIdentity {
    fn current(&self) -> bool {
        match *self {}
    }
}
#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
impl VerifiedImage {
    fn review_identity(&self) -> ReviewIdentity {
        match *self {}
    }
    fn evidence(&self) -> Result<&super::codex_updates::Candidate, Error> {
        match *self {}
    }
    fn executable(&self) -> PathBuf {
        match *self {}
    }
}

pub(super) fn product(provider: &str) -> &'static str {
    match provider {
        "claude-code" => "apple-developer-id:Q6L2SF6YDW:com.anthropic.claude-code:darwin-arm64:v1",
        "codex" => "apple-developer-id:2DC432GLL2:codex:darwin-arm64:v1",
        _ => "unsupported",
    }
}

pub(super) fn eligible(state: &AppState, provider: &str, command: &str, launcher: &Path) -> bool {
    cfg!(all(target_os = "macos", target_arch = "aarch64"))
        && matches!(
            (provider, command, launcher.to_str()),
            (
                "codex",
                "codex",
                Some("/opt/homebrew/bin/codex" | "/usr/local/bin/codex")
            ) | ("claude-code", "claude", Some("/opt/homebrew/bin/claude"))
        )
        && state
            .harness_store
            .snapshot()
            .is_ok_and(|s| stock(&s, provider))
}

pub(super) fn stock(s: &crate::harness::store::HarnessSnapshot, provider: &str) -> bool {
    matches!(s.origins.get(provider), Some(DefinitionOrigin::Builtin))
        && !s.stored_patches.contains_key(provider)
}

#[cfg(all(test, target_os = "macos", target_arch = "aarch64"))]
thread_local! {
    pub(super) static PACKAGE_LOADS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[derive(Default)]
pub(super) struct Policy {
    image: Option<Arc<VerifiedImage>>,
    review: Option<ReviewIdentity>,
    observed: OnceLock<Observed>,
    admitted_grant: OnceLock<Revision>,
}

impl Policy {
    // Only the immutable package is common to matching preview routes.
    // Observation, admission and reviewed identity belong to one purpose.
    pub(super) fn for_preview(&self) -> Self {
        Self {
            image: self.image.clone(),
            ..Self::default()
        }
    }

    pub(super) fn park_review(&mut self) {
        self.review = self.image.take().map(|i| i.review_identity());
    }

    pub(super) fn needs_recheck(&self) -> bool {
        self.review.is_some()
    }

    pub(super) fn verified(&self) -> bool {
        self.image.is_some()
    }

    pub(super) fn load(
        &mut self,
        store: &Store,
        launcher: &Path,
        canonical: &Path,
    ) -> Result<(), Error> {
        #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
        {
            let _ = (store, launcher, canonical);
            Err(Error::Unavailable)
        }
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        {
            // The synchronous admission owners run on blocking workers. Isolate
            // the async network/probe driver from an ambient Tokio runtime.
            #[cfg(test)]
            PACKAGE_LOADS.with(|count| count.set(count.get() + 1));
            let image = std::thread::scope(|scope| {
                scope
                    .spawn(|| {
                        let driver = tokio::runtime::Builder::new_current_thread()
                            .enable_all()
                            .build()
                            .map_err(|_| Error::Unavailable)?;
                        driver.block_on(async {
                            use super::codex_catalog::{self, Product};
                            if launcher.as_os_str() == "/opt/homebrew/bin/claude" {
                                let catalog = codex_catalog::refresh_product(
                                    &store.root,
                                    &store.claude_refresh,
                                    Product::Claude,
                                )
                                .await
                                .map_err(|_| Error::Unavailable)?;
                                claude::VerifiedImage::prepare(&catalog)
                                    .await
                                    .map(VerifiedImage::Claude)
                                    .map_err(|_| Error::Unavailable)
                            } else {
                                let catalog =
                                    codex_catalog::refresh(&store.root, &store.catalog_refresh)
                                        .await
                                        .map_err(|_| Error::Unavailable)?;
                                codex::VerifiedImage::prepare(launcher, catalog)
                                    .await
                                    .map(VerifiedImage::Codex)
                                    .map_err(|_| Error::Unavailable)
                            }
                        })
                    })
                    .join()
                    .map_err(|_| Error::Unavailable)?
            })?;
            if launcher.canonicalize().as_deref().ok() != Some(canonical) {
                return Err(Error::Conflict);
            }
            if self
                .review
                .as_ref()
                .is_some_and(|r| *r != image.review_identity())
            {
                return Err(Error::Conflict);
            }
            self.image = Some(Arc::new(image));
            Ok(())
        }
    }

    pub(super) fn executable(&self) -> Option<PathBuf> {
        self.image.as_deref().map(VerifiedImage::executable)
    }
    pub(super) fn current(&self) -> Result<(), Error> {
        if let Some(image) = &self.image {
            image.evidence().map_err(|_| Error::Conflict)?;
        }
        Ok(())
    }
    pub(super) fn version(&self) -> Result<Option<String>, Error> {
        self.image
            .as_ref()
            .map(|i| {
                i.evidence()
                    .map(|c| c.version())
                    .map_err(|_| Error::Conflict)
            })
            .transpose()
    }

    pub(super) fn approve(
        &self,
        store: &Store,
        revision: Option<Revision>,
        binding: Binding,
    ) -> Result<Snapshot, Error> {
        match &self.image {
            Some(image) => store.approve_codex(
                revision,
                binding,
                image.evidence().map_err(|_| Error::Conflict)?,
            ),
            None if self.needs_recheck() => Err(Error::Conflict),
            None => store.approve(revision, binding),
        }
    }

    pub(super) fn capture(&self, store: &Store, b: &Binding) -> Result<Option<Revision>, Error> {
        let Some(image) = &self.image else {
            return store.capture(b);
        };
        let Some(attempt) =
            store.prepare_codex(b, image.evidence().map_err(|_| Error::Conflict)?)?
        else {
            return Ok(None);
        };
        let observed = attempt.observed();
        self.observed.set(observed).map_err(|_| Error::Conflict)?;
        Ok(Some(observed.grant))
    }

    pub(super) fn admit<T>(
        &self,
        store: &Store,
        b: &Binding,
        expected: Revision,
        spawn: bool,
        operation: impl FnOnce() -> T,
    ) -> Result<Option<T>, Error> {
        let Some(image) = &self.image else {
            return store.with_admission(b, expected, operation);
        };
        let observed = *self.observed.get().ok_or(Error::Conflict)?;
        if observed.grant != expected {
            return Ok(None);
        }
        let candidate = image.evidence().map_err(|_| Error::Conflict)?;
        if !spawn {
            if let Some(grant) = self.admitted_grant.get() {
                return store.with_codex_publication(b, *grant, candidate, operation);
            }
        }
        let Some(attempt) = store.prepare_codex(b, candidate)? else {
            return Ok(None);
        };
        if spawn {
            let admitted = attempt.commit_observed(observed)?;
            self.current()?;
            admitted
                .with_admission(|| {
                    self.admitted_grant
                        .set(admitted.observed().grant)
                        .map_err(|_| Error::Conflict)?;
                    Ok(operation())
                })?
                .transpose()
        } else {
            // Capture reservation has no admitted launch. Keep both revision checks.
            if attempt.observed() != observed {
                return Ok(None);
            }
            attempt.inspect(operation)
        }
    }
}

// At most one positive display result per purpose. This has no launch
// capability and cannot produce a grant candidate or be used by dispatch.
pub(super) struct Status {
    exact: Binding,
    grant: Revision,
    source: ReviewIdentity,
    checked: std::time::Instant,
    validity: std::ops::Range<std::time::SystemTime>,
}

impl Store {
    pub(super) fn verified_status(
        &self,
        exact: &Binding,
        verify: impl FnOnce() -> Result<(Policy, Binding), Error>,
    ) -> Result<bool, Error> {
        let revision = self
            .inspect()?
            .grants
            .into_iter()
            .find(|g| g.binding.key() == exact.key() && g.update.is_some())
            .ok_or(Error::Conflict)?
            .revision;
        if self
            .status_cache
            .lock()
            .map_err(|_| Error::Unavailable)?
            .get(&exact.purpose)
            .is_some_and(|s| {
                s.grant == revision
                    && s.exact == *exact
                    && s.checked.elapsed() < std::time::Duration::from_secs(60)
                    && s.validity.contains(&std::time::SystemTime::now())
                    && s.source.current()
            })
        {
            return Ok(!self.locally_denied());
        }
        let (policy, stable) = verify()?;
        if policy.capture(self, &stable)? != Some(revision) {
            return Ok(false);
        }
        let image = policy.image.as_ref().ok_or(Error::Conflict)?;
        let status = Status {
            exact: exact.clone(),
            grant: revision,
            source: image.review_identity(),
            checked: std::time::Instant::now(),
            validity: image.evidence().map_err(|_| Error::Conflict)?.window(),
        };
        self.status_cache
            .lock()
            .map_err(|_| Error::Unavailable)?
            .insert(exact.purpose, status);
        Ok(true)
    }

    pub(super) fn wants_updates(&self, b: &Binding) -> Result<bool, Error> {
        if !matches!(b.provider.as_str(), "codex" | "claude-code") {
            return Ok(false);
        }
        Ok(self.inspect()?.grants.iter().any(|g| {
            g.binding.key() == b.key() && g.binding.provider == b.provider && g.update.is_some()
        }))
    }
}

pub(super) fn describe(
    view: &mut serde_json::Value,
    policy: &Policy,
    provider: &str,
    eligible: bool,
    version: u32,
) -> Result<(), Error> {
    if let Some(release) = policy.version()? {
        view[if provider == "claude-code" {
            "verifiedClaudeVersion"
        } else {
            "verifiedCodexVersion"
        }] = release.into();
        view["disclosureVersion"] = version.into();
    } else if eligible {
        view[if provider == "claude-code" {
            "canTrustClaudeUpdates"
        } else {
            "canTrustCodexUpdates"
        }] = true.into();
    }
    Ok(())
}

pub(super) fn preview(
    store: Option<&Store>,
    exact: &Binding,
    verify: impl FnOnce(&Store) -> Result<bool, Error>,
) -> (&'static str, Option<&'static str>) {
    let Some(store) = store.filter(|store| !store.locally_denied()) else {
        return ("unavailable", None);
    };
    match store.wants_updates(exact) {
        Ok(false) => {
            let status = super::preview_status(Some(store), exact);
            let policy = (status == "authorized"
                && matches!(exact.provider.as_str(), "codex" | "claude-code"))
            .then_some("exact");
            (status, policy)
        }
        Ok(true) => match verify(store) {
            Ok(true) => ("authorized", Some("verified")),
            Ok(false) | Err(Error::Conflict) => ("changed", None),
            Err(Error::Unavailable) if exact.provider == "claude-code" => {
                ("verification_failed", None)
            }
            Err(_) => ("unavailable", None),
        },
        Err(_) => ("unavailable", None),
    }
}
