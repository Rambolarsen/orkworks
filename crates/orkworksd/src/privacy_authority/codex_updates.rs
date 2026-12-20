//! Storage for a reviewed update grant. The caller owns native evidence,
//! workspace and settings checks. No network or image work inside the owner.
use super::{
    digest, Binding, Context, Error, Execution, Grant, Mutation, Purpose, Revision, Snapshot, Store,
};
use serde::{Deserialize, Deserializer, Serialize};
use std::{ops::Range, time::SystemTime};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Prefix {
    #[serde(rename = "/opt/homebrew")]
    Homebrew,
    #[serde(rename = "/usr/local")]
    Local,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Policy {
    #[serde(rename = "verified_codex_darwin_arm64_v1")]
    VerifiedCodex,
    #[serde(rename = "verified_claude_darwin_arm64_v1")]
    VerifiedClaude,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CodexUpdate {
    policy: Policy,
    prefix: Prefix,
    version: [u32; 3],
    digest: String,
}

impl std::fmt::Debug for CodexUpdate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CodexUpdate")
            .field("version", &self.version)
            .finish_non_exhaustive()
    }
}

// Omission means exact. Explicit null or a positional array is malformed.
pub(super) fn present<'de, D: Deserializer<'de>>(d: D) -> Result<Option<CodexUpdate>, D::Error> {
    let map = serde_json::Map::deserialize(d)?;
    // Serde also accepts object-shaped unit enum variants. The wire contract
    // has exactly one spelling for each of these strings.
    if !["policy", "prefix"]
        .iter()
        .all(|key| map.get(*key).is_some_and(serde_json::Value::is_string))
    {
        return Err(serde::de::Error::custom("invalid update policy or prefix"));
    }
    serde_json::from_value(serde_json::Value::Object(map))
        .map(Some)
        .map_err(serde::de::Error::custom)
}

// Deliberately not deserializable. A saved floor cannot serve as evidence
// for the current executable, even for an unchanged release.
pub(super) struct Candidate {
    update: CodexUpdate,
    window: Range<SystemTime>,
}

impl Candidate {
    pub(super) fn version(&self) -> String {
        self.update.version()
    }
    #[cfg(any(test, all(target_os = "macos", target_arch = "aarch64")))]
    pub(super) fn checked(
        list: &super::codex_catalog::Catalog,
        prefix: Prefix,
        version: [u32; 3],
        measurement: &[u8; 32],
    ) -> Option<Self> {
        Some(Self {
            window: list.admission_window(version, measurement)?,
            update: CodexUpdate {
                policy: Policy::VerifiedCodex,
                prefix,
                version,
                digest: hex::encode(measurement),
            },
        })
    }

    #[cfg(any(test, all(target_os = "macos", target_arch = "aarch64")))]
    pub(super) fn claude(
        list: &super::codex_catalog::Catalog,
        version: [u32; 3],
        measurement: &[u8; 32],
        size: u64,
    ) -> Option<Self> {
        Some(Self {
            window: list.claude_window(version, measurement, size)?,
            update: CodexUpdate {
                policy: Policy::VerifiedClaude,
                prefix: Prefix::Homebrew,
                version,
                digest: hex::encode(measurement),
            },
        })
    }
    pub(super) fn window(&self) -> Range<SystemTime> {
        self.window.clone()
    }
    pub(super) fn fresh(&self) -> bool {
        self.window.contains(&SystemTime::now())
    }
}

impl CodexUpdate {
    pub(super) fn version(&self) -> String {
        let [a, b, c] = self.version;
        format!("{a}.{b}.{c}")
    }
    pub(super) fn valid_for(&self, b: &Binding) -> bool {
        digest(&self.digest)
            && match self.policy {
                Policy::VerifiedCodex => b.provider == "codex",
                Policy::VerifiedClaude => {
                    b.provider == "claude-code" && self.prefix == Prefix::Homebrew
                }
            }
            && b.endpoint.is_none()
            && b.execution == Execution::Unknown
            && b.exclusions.is_empty()
            && match b.purpose {
                Purpose::Peon => b.context == Context::PeonTerminal && b.disclosure_version == 2,
                Purpose::TaskmasterManual | Purpose::TaskmasterBackground => {
                    b.context == Context::SourceCode && b.disclosure_version == 3
                }
            }
    }

    fn accepts(&self, next: &Self) -> bool {
        self.policy == next.policy
            && self.prefix == next.prefix
            && (self.version < next.version || self == next)
    }
}

pub(super) struct Attempt<'a> {
    store: &'a Store,
    binding: &'a Binding,
    document: Revision,
    grant: Revision,
    candidate: &'a Candidate,
    upgrade: bool,
}

pub(super) struct Admission<'a>(Attempt<'a>);

impl Store {
    pub(super) fn approve_codex(
        &self,
        expected: Option<Revision>,
        binding: Binding,
        candidate: &Candidate,
    ) -> Result<Snapshot, Error> {
        if !candidate.fresh() {
            return Err(Error::Unavailable);
        }
        self.replace_grant(expected, binding, Some(candidate.update.clone()))
    }

    /// A completed edit to another grant does not invalidate a running process.
    /// Require the exact release admitted at launch, even after a floor advance.
    pub(super) fn with_codex_publication<T>(
        &self,
        binding: &Binding,
        admitted_grant: Revision,
        candidate: &Candidate,
        publish: impl FnOnce() -> T,
    ) -> Result<Option<T>, Error> {
        self.with_current(binding, |grant, _| {
            (grant.revision == admitted_grant
                && grant.update.as_ref() == Some(&candidate.update)
                && candidate.fresh())
            .then(publish)
        })
    }

    /// Read-only even when a newer release is eligible. An exact grant never
    /// supplies an attempt, even for an otherwise identical binding.
    pub(super) fn prepare_codex<'a>(
        &'a self,
        binding: &'a Binding,
        candidate: &'a Candidate,
    ) -> Result<Option<Attempt<'a>>, Error> {
        self.with_current(binding, |grant, document| {
            let current = grant.update.as_ref()?;
            if !candidate.fresh() || !current.accepts(&candidate.update) {
                return None;
            }
            Some(Attempt {
                store: self,
                binding,
                document,
                grant: grant.revision,
                upgrade: candidate.update.version > current.version,
                candidate,
            })
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Observed {
    document: Revision,
    pub(super) grant: Revision,
}
impl<'a> Attempt<'a> {
    pub(super) fn observed(&self) -> Observed {
        Observed {
            document: self.document,
            grant: self.grant,
        }
    }
    pub(super) fn commit_observed(self, previous: Observed) -> Result<Admission<'a>, Error> {
        if self.observed() != previous {
            return Err(Error::Conflict);
        }
        self.commit()
    }
    pub(super) fn inspect<T>(&self, use_current: impl FnOnce() -> T) -> Result<Option<T>, Error> {
        self.store.with_current(self.binding, |g, doc| {
            (doc == self.document && self.matches_previous(g)).then(use_current)
        })
    }

    /// Publish before entering the caller's final admission section. A failed
    /// spawn must leave this floor intact. Never retry a stale observation.
    pub(super) fn commit(mut self) -> Result<Admission<'a>, Error> {
        if self.upgrade {
            let next = Revision::new();
            let updated = self
                .store
                .mutate(Some(self.document), Mutation::Approve, |grants| {
                    let grant = grants
                        .iter_mut()
                        .find(|g| self.matches_previous(g))
                        .ok_or(Error::Conflict)?;
                    grant.update = Some(self.candidate.update.clone());
                    grant.revision = next;
                    Ok(())
                })?;
            self.document = updated.revision.ok_or(Error::Invalid)?;
            self.grant = next;
        }
        Ok(Admission(self))
    }

    fn matches_previous(&self, g: &Grant) -> bool {
        g.revision == self.grant
            && g.binding == *self.binding
            && g.update.as_ref().is_some_and(|floor| {
                self.candidate.fresh() && floor.accepts(&self.candidate.update)
            })
    }
}

impl Admission<'_> {
    pub(super) fn observed(&self) -> Observed {
        self.0.observed()
    }
    /// Keep the authority owner innermost. Only a short start or publication
    /// decision belongs in this callback.
    pub(super) fn with_admission<T>(&self, start: impl FnOnce() -> T) -> Result<Option<T>, Error> {
        let attempt = &self.0;
        attempt.store.with_current(attempt.binding, |g, document| {
            (document == attempt.document
                && g.revision == attempt.grant
                && g.update.as_ref() == Some(&attempt.candidate.update)
                && attempt.candidate.fresh())
            .then(start)
        })
    }
}

#[cfg(test)]
mod tests;
