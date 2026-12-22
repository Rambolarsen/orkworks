//! Volatile one-shot capture owner (ADR 0131, #1077).
//! Main-token controls derive scope from actual live session and provider authority.
#![allow(dead_code)]

use crate::{
    peon::PeonWorkflowObservation,
    privacy_authority::Revision,
    providers::ProviderObservation,
    runtime::{
        peon_runtime::{PeonDiagnosticAttempt, PeonOutputCaptureIdentity},
        session_runtime::RuntimeIdentity,
    },
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{io, io::Write, sync::Mutex, time::Duration};
use tokio::time::Instant;

pub(crate) mod access;
pub(crate) mod export_worker;

#[cfg(target_os = "macos")]
pub(crate) mod private_export;

#[cfg(test)]
mod tests;

const MAX_PACKET_BYTES: usize = 64 * 1024;
const OWNER_LEASE: Duration = Duration::from_secs(8);
const ARM_TTL: Duration = Duration::from_secs(5 * 60);
const PREVIEW_TTL: Duration = Duration::from_secs(10 * 60);

/// Internal, non-deserializable binding. Trusted controls derive this
/// from current workspace/session/provider authority, never from a caller.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Scope {
    pub(crate) workspace_instance: u64,
    pub(crate) session_id: String,
    pub(crate) session_created_at: String,
    pub(crate) runtime: RuntimeIdentity,
    pub(crate) grant_revision: Revision,
    pub(crate) connection_revision: u64,
    pub(crate) selected_provider: String,
    pub(crate) selected_model: Option<String>,
    pub(crate) selected_effort: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub(crate) struct CaptureId(uuid::Uuid);

impl From<CaptureId> for String {
    fn from(id: CaptureId) -> Self {
        id.0.to_string()
    }
}

impl TryFrom<String> for CaptureId {
    type Error = &'static str;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        let id = uuid::Uuid::parse_str(&value).map_err(|_| "invalid capture ID")?;
        if id.to_string() != value {
            return Err("invalid capture ID");
        }
        Ok(Self(id))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unavailable {
    Expired,
    DispatchUnavailable,
    Sensitive,
    TooLarge,
    InvalidProof,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Error {
    Busy,
    NotCurrent,
    Unavailable(Unavailable),
    Poisoned,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Status {
    Reserved,
    Armed,
    Claimed,
    Ready,
    Unavailable(Unavailable),
}

pub(crate) struct Claim {
    id: CaptureId,
    attempt_generation: u64,
    range: PeonOutputCaptureIdentity,
}

/// The future authorized dispatch adapter must supply these exact values
/// from the same successful output attempt, not reconstruct them later.
pub(crate) struct SuccessfulOutput<'a> {
    pub(crate) prepared_rows: &'a [String],
    pub(crate) prompt_sha256: [u8; 32],
    pub(crate) candidates: &'a [PeonWorkflowObservation],
    pub(crate) provider: &'a ProviderObservation,
}

/// Volatile synchronized owner; access/activation are still gated.
#[derive(Default)]
pub(crate) struct CaptureOwner {
    slot: Mutex<Option<Entry>>,
}

struct Entry {
    id: CaptureId,
    scope: Scope,
    deadline: Instant,
    lease_deadline: Instant,
    renewal_sequence: u64,
    phase: Phase,
}

enum Phase {
    Reserved,
    Armed {
        after_attempt: u64,
    },
    Claimed {
        attempt_generation: u64,
        range: PeonOutputCaptureIdentity,
    },
    Ready(Vec<u8>),
    Unavailable(Unavailable),
}

impl Entry {
    fn expire(&mut self, now: Instant) -> bool {
        if (now >= self.deadline || now >= self.lease_deadline)
            && !matches!(self.phase, Phase::Unavailable(_))
        {
            self.phase = Phase::Unavailable(Unavailable::Expired);
            true
        } else {
            false
        }
    }

    fn check(&self, scope: &Scope, id: CaptureId) -> Result<(), Error> {
        if self.id == id && &self.scope == scope {
            Ok(())
        } else {
            Err(Error::NotCurrent)
        }
    }

    fn check_claim(&self, scope: &Scope, claim: &Claim) -> Result<(), Error> {
        self.check(scope, claim.id)?;
        match &self.phase {
            Phase::Claimed {
                attempt_generation,
                range,
            } if *attempt_generation == claim.attempt_generation && range == &claim.range => Ok(()),
            Phase::Unavailable(reason) => Err(Error::Unavailable(*reason)),
            _ => Err(Error::NotCurrent),
        }
    }
}

impl CaptureOwner {
    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Option<Entry>>, Error> {
        let mut slot = self.slot.lock().map_err(|_| Error::Poisoned)?;
        if let Some(entry) = slot.as_mut() {
            entry.expire(Instant::now());
        }
        Ok(slot)
    }

    pub(crate) fn reserve(&self, scope: Scope) -> Result<CaptureId, Error> {
        let mut slot = self.lock()?;
        if slot
            .as_ref()
            .is_some_and(|entry| !matches!(entry.phase, Phase::Unavailable(_)))
        {
            return Err(Error::Busy);
        }
        if scope.workspace_instance == 0
            || scope.session_id.is_empty()
            || scope.session_created_at.is_empty()
            || scope.runtime.runtime_instance_id.is_empty()
            || scope.runtime.run_generation == 0
            || scope.selected_provider.is_empty()
        {
            return Err(Error::Unavailable(Unavailable::InvalidProof));
        }
        let mut random = [0u8; 16];
        getrandom::fill(&mut random).map_err(|_| Error::Unavailable(Unavailable::InvalidProof))?;
        let id = CaptureId(uuid::Builder::from_random_bytes(random).into_uuid());
        let deadline = Instant::now() + OWNER_LEASE;
        *slot = Some(Entry {
            id,
            scope,
            deadline,
            lease_deadline: deadline,
            renewal_sequence: 0,
            phase: Phase::Reserved,
        });
        Ok(id)
    }

    /// Only the exact live reservation can become eligible; activation never
    /// extends the reservation's lease or recreates a revoked/expired ID.
    pub(crate) fn arm_reserved(
        &self,
        scope: &Scope,
        id: CaptureId,
        after_attempt: u64,
    ) -> Result<(), Error> {
        let mut slot = self.lock()?;
        let entry = slot.as_mut().ok_or(Error::NotCurrent)?;
        entry.check(scope, id)?;
        let now = Instant::now();
        if entry.expire(now) || !matches!(entry.phase, Phase::Reserved) {
            return Err(Error::NotCurrent);
        }
        entry.deadline = now + ARM_TTL;
        entry.phase = Phase::Armed { after_attempt };
        Ok(())
    }

    /// At most one accepted renewal per sequence; neither replay nor a late
    /// request after expiry can prolong or resurrect a capture.
    pub(crate) fn renew(&self, scope: &Scope, id: CaptureId, sequence: u64) -> Result<(), Error> {
        let mut slot = self.lock()?;
        let entry = slot.as_mut().ok_or(Error::NotCurrent)?;
        entry.check(scope, id)?;
        let now = Instant::now();
        if entry.expire(now)
            || matches!(entry.phase, Phase::Reserved | Phase::Unavailable(_))
            || entry.renewal_sequence.checked_add(1) != Some(sequence)
        {
            return Err(Error::NotCurrent);
        }
        entry.renewal_sequence = sequence;
        entry.lease_deadline = now + OWNER_LEASE;
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn arm_for_tests(
        &self,
        scope: Scope,
        after_attempt: u64,
    ) -> Result<CaptureId, Error> {
        let id = self.reserve(scope.clone())?;
        self.arm_reserved(&scope, id, after_attempt)?;
        Ok(id)
    }

    /// Snapshot only the internal identity. No packet leaves the owner here.
    pub(crate) fn scope_for_id(&self, session_id: &str, id: CaptureId) -> Result<Scope, Error> {
        let slot = self.lock()?;
        let entry = slot
            .as_ref()
            .filter(|entry| entry.id == id && entry.scope.session_id == session_id)
            .ok_or(Error::NotCurrent)?;
        Ok(entry.scope.clone())
    }

    pub(crate) fn active_scope(&self) -> Result<Option<(CaptureId, Scope)>, Error> {
        let slot = self.lock()?;
        Ok(slot
            .as_ref()
            .filter(|entry| !matches!(entry.phase, Phase::Unavailable(_)))
            .map(|entry| (entry.id, entry.scope.clone())))
    }

    /// Called by the same local authority store while grant changes are serialized.
    pub(crate) fn revoke_unless_grant_current(
        &self,
        current: impl FnOnce(Revision) -> bool,
    ) -> Result<(), Error> {
        let mut slot = self.lock()?;
        if slot
            .as_ref()
            .is_some_and(|entry| !current(entry.scope.grant_revision))
        {
            *slot = None;
        }
        Ok(())
    }

    /// A slot armed before this exact attempt is eligible to claim. Return the
    /// ID as well as scope so a revoke/rearm cannot substitute a new slot.
    pub(crate) fn armed_for_output(
        &self,
        session_id: &str,
        attempt_generation: u64,
    ) -> Result<Option<(CaptureId, Scope)>, Error> {
        let slot = self.lock()?;
        Ok(slot.as_ref().and_then(|entry| {
            (entry.scope.session_id == session_id
                && matches!(entry.phase, Phase::Armed { after_attempt } if attempt_generation > after_attempt))
                .then(|| (entry.id, entry.scope.clone()))
        }))
    }

    /// Only the output-attempt owner may provide a prepared range; title and
    /// final-scan paths do not get this claim API through any production route.
    pub(crate) fn claim_output(
        &self,
        scope: &Scope,
        id: CaptureId,
        attempt: &PeonDiagnosticAttempt,
        range: &PeonOutputCaptureIdentity,
    ) -> Result<Claim, Error> {
        let mut slot = self.lock()?;
        let entry = slot.as_mut().ok_or(Error::NotCurrent)?;
        entry.check(scope, id)?;
        let Phase::Armed { after_attempt } = entry.phase else {
            return Err(Error::NotCurrent);
        };
        if attempt.generation <= after_attempt
            || attempt.runtime_identity != scope.runtime
            || range.runtime_instance_id != scope.runtime.runtime_instance_id
            || range.run_generation != scope.runtime.run_generation
            || range.first_revision <= range.min_revision
            || range.first_revision > range.last_revision
        {
            return Err(Error::NotCurrent);
        }
        entry.phase = Phase::Claimed {
            attempt_generation: attempt.generation,
            range: range.clone(),
        };
        Ok(Claim {
            id: entry.id,
            attempt_generation: attempt.generation,
            range: range.clone(),
        })
    }

    pub(crate) fn complete_success(
        &self,
        scope: &Scope,
        claim: &Claim,
        output: SuccessfulOutput<'_>,
    ) -> Result<(), Error> {
        let mut slot = self.lock()?;
        let entry = slot.as_mut().ok_or(Error::NotCurrent)?;
        entry.check_claim(scope, claim)?;
        // Work is bounded by the packet size and never does I/O. Keeping the
        // owner lock makes completion/revocation a single in-memory decision.
        let packet = packet(scope, claim, &output);
        let now = Instant::now();
        if entry.expire(now) {
            return Err(Error::Unavailable(Unavailable::Expired));
        }
        match packet {
            Ok(bytes) => {
                entry.deadline = now + PREVIEW_TTL;
                entry.phase = Phase::Ready(bytes);
                Ok(())
            }
            Err(reason) => {
                entry.phase = Phase::Unavailable(reason);
                Err(Error::Unavailable(reason))
            }
        }
    }

    pub(crate) fn complete_unavailable(
        &self,
        scope: &Scope,
        claim: &Claim,
        reason: Unavailable,
    ) -> Result<(), Error> {
        let mut slot = self.lock()?;
        let entry = slot.as_mut().ok_or(Error::NotCurrent)?;
        entry.check_claim(scope, claim)?;
        entry.phase = Phase::Unavailable(reason);
        Ok(())
    }

    pub(crate) fn status(&self, scope: &Scope, id: CaptureId) -> Result<Status, Error> {
        let slot = self.lock()?;
        let entry = slot.as_ref().ok_or(Error::NotCurrent)?;
        entry.check(scope, id)?;
        Ok(match &entry.phase {
            Phase::Reserved => Status::Reserved,
            Phase::Armed { .. } => Status::Armed,
            Phase::Claimed { .. } => Status::Claimed,
            Phase::Ready(_) => Status::Ready,
            Phase::Unavailable(reason) => Status::Unavailable(*reason),
        })
    }

    pub(crate) fn preview(&self, scope: &Scope, id: CaptureId) -> Result<Vec<u8>, Error> {
        let slot = self.lock()?;
        let entry = slot.as_ref().ok_or(Error::NotCurrent)?;
        entry.check(scope, id)?;
        match &entry.phase {
            Phase::Ready(bytes) => Ok(bytes.clone()),
            Phase::Unavailable(reason) => Err(Error::Unavailable(*reason)),
            _ => Err(Error::NotCurrent),
        }
    }

    /// The export linearization point: a matching ready packet can leave
    /// this owner exactly once. A later save failure never restores it.
    pub(crate) fn consume_for_export(
        &self,
        scope: &Scope,
        id: CaptureId,
    ) -> Result<Vec<u8>, Error> {
        let mut slot = self.lock()?;
        let entry = slot.as_ref().ok_or(Error::NotCurrent)?;
        entry.check(scope, id)?;
        match &entry.phase {
            Phase::Ready(_) => {}
            Phase::Unavailable(reason) => return Err(Error::Unavailable(*reason)),
            _ => return Err(Error::NotCurrent),
        }
        match slot.take().map(|entry| entry.phase) {
            Some(Phase::Ready(bytes)) => Ok(bytes),
            _ => Err(Error::NotCurrent),
        }
    }

    pub(crate) fn revoke(&self, id: CaptureId) -> Result<bool, Error> {
        let mut slot = self.lock()?;
        if slot.as_ref().is_some_and(|entry| entry.id == id) {
            *slot = None;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    pub(crate) fn revoke_session(
        &self,
        session_id: &str,
        runtime: Option<&RuntimeIdentity>,
    ) -> Result<bool, Error> {
        let mut slot = self.lock()?;
        if slot.as_ref().is_some_and(|entry| {
            entry.scope.session_id == session_id
                && runtime.is_none_or(|runtime| &entry.scope.runtime == runtime)
        }) {
            *slot = None;
            return Ok(true);
        }
        Ok(false)
    }

    pub(crate) fn revoke_all(&self) -> Result<(), Error> {
        *self.lock()? = None;
        Ok(())
    }

    /// Called by the lifecycle/expiry owner even if nobody reads the
    /// slot. Keep only content-free unavailable status, never expired bytes.
    pub(crate) fn expire(&self) -> Result<bool, Error> {
        let mut slot = self.slot.lock().map_err(|_| Error::Poisoned)?;
        Ok(slot
            .as_mut()
            .is_some_and(|entry| entry.expire(Instant::now())))
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Payload<'a> {
    capture_alias: String,
    build_version: &'static str,
    captured_at: String,
    attempt_generation: u64,
    run_generation: u64,
    input_generation: u64,
    min_revision: u64,
    first_revision: u64,
    last_revision: u64,
    selected_provider: &'a str,
    selected_model: Option<&'a str>,
    selected_effort: Option<&'a str>,
    resolved_provider: &'a str,
    resolved_model: Option<&'a str>,
    connection_revision: u64,
    prompt_sha256: String,
    prepared_rows: &'a [String],
    parsed_candidates: &'a [PeonWorkflowObservation],
}

fn packet(
    scope: &Scope,
    claim: &Claim,
    output: &SuccessfulOutput<'_>,
) -> Result<Vec<u8>, Unavailable> {
    if output.prepared_rows.is_empty()
        || output.provider.provider_id != scope.selected_provider
        || scope
            .selected_model
            .as_deref()
            .zip(output.provider.provider_model.as_deref())
            .is_some_and(|(selected, resolved)| selected != resolved)
        || output.candidates.len() > 5
        || output
            .candidates
            .iter()
            .any(|c| !(0.0..=1.0).contains(&c.confidence))
    {
        return Err(Unavailable::InvalidProof);
    }
    // Bound row count before collecting references, even if all rows are empty.
    if output.prepared_rows.len() > MAX_PACKET_BYTES / 3 {
        return Err(Unavailable::TooLarge);
    }
    let mut text = Vec::new();
    text.extend(output.prepared_rows.iter().map(String::as_str));
    text.push(&scope.selected_provider);
    text.extend(scope.selected_model.as_deref());
    text.extend(scope.selected_effort.as_deref());
    text.push(&output.provider.provider_id);
    text.extend(output.provider.provider_model.as_deref());
    for c in output.candidates {
        text.push(&c.description);
        text.push(&c.evidence);
        text.extend(c.problem_area.as_deref());
    }
    let bytes = text.iter().fold(0usize, |sum, value| {
        sum.saturating_add(value.len()).saturating_add(1)
    });
    if bytes > MAX_PACKET_BYTES {
        return Err(Unavailable::TooLarge);
    }
    if text
        .iter()
        .any(|value| value.chars().any(disallowed_control))
        || sensitive(&text.join("\n"))
    {
        return Err(Unavailable::Sensitive);
    }
    // Verify the supplied dispatch-time hash against the actual builder and
    // exact rows. This does not substitute a reconstructed hash for the
    // future adapter's required proof of the real invocation.
    let expected: [u8; 32] =
        Sha256::digest(crate::peon::build_prompt(output.prepared_rows).as_bytes()).into();
    if expected != output.prompt_sha256 {
        return Err(Unavailable::InvalidProof);
    }
    let range = &claim.range;
    let payload = Payload {
        capture_alias: claim.id.0.to_string(),
        build_version: env!("CARGO_PKG_VERSION"),
        captured_at: chrono::Utc::now().to_rfc3339(),
        attempt_generation: claim.attempt_generation,
        run_generation: range.run_generation,
        input_generation: range.input_generation,
        min_revision: range.min_revision,
        first_revision: range.first_revision,
        last_revision: range.last_revision,
        selected_provider: &scope.selected_provider,
        selected_model: scope.selected_model.as_deref(),
        selected_effort: scope.selected_effort.as_deref(),
        resolved_provider: &output.provider.provider_id,
        resolved_model: output.provider.provider_model.as_deref(),
        connection_revision: scope.connection_revision,
        prompt_sha256: hex::encode(output.prompt_sha256),
        prepared_rows: output.prepared_rows,
        parsed_candidates: output.candidates,
    };
    // Hash the exact encoded payload, not a normalized or re-serialized
    // representation. Bound encoding including escape expansion and envelope.
    const PREFIX: &str = "{\"schemaVersion\":1,\"payloadSha256\":\"";
    const BETWEEN: &str = "\",\"payload\":";
    let overhead = PREFIX.len() + 64 + BETWEEN.len() + 1;
    let mut body = BoundedJson {
        bytes: Vec::new(),
        limit: MAX_PACKET_BYTES - overhead,
    };
    serde_json::to_writer(&mut body, &payload).map_err(|error| {
        if error.is_io() {
            Unavailable::TooLarge
        } else {
            Unavailable::InvalidProof
        }
    })?;
    let digest = hex::encode(Sha256::digest(&body.bytes));
    let mut packet = Vec::with_capacity(body.bytes.len() + overhead);
    packet.extend_from_slice(PREFIX.as_bytes());
    packet.extend_from_slice(digest.as_bytes());
    packet.extend_from_slice(BETWEEN.as_bytes());
    packet.extend_from_slice(&body.bytes);
    packet.push(b'}');
    Ok(packet)
}

struct BoundedJson {
    bytes: Vec<u8>,
    limit: usize,
}

impl Write for BoundedJson {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.bytes.len().saturating_add(buf.len()) > self.limit {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "capture packet exceeds bound",
            ));
        }
        self.bytes.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn disallowed_control(c: char) -> bool {
    (c.is_control() && !matches!(c, '\n' | '\t'))
        || matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

pub(crate) fn sensitive(text: &str) -> bool {
    // Conservative marker screening only; never treat a negative result as
    // proof of absence of secrets. Keep the original bytes unchanged.
    if crate::peon::password_prompt_line(text) {
        return true;
    }
    let compact: String = text
        .to_ascii_lowercase()
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '"' | '\''))
        .collect();
    const MARKERS: &[&str] = &[
        "authorization:bearer",
        "authorization:basic",
        "api_key=",
        "api_key:",
        "api-key=",
        "api-key:",
        "apikey=",
        "access_token=",
        "access_token:",
        "client_secret=",
        "client_secret:",
        "orkworks_report_token",
        "orkworks_renderer_token",
        "orkworks_open_plan_token",
        "x-orkworks-renderer-token",
        "x-orkworks-open-plan-token",
        "github_pat_",
        "ghp_",
        "sk-proj-",
    ];
    MARKERS.iter().any(|marker| compact.contains(marker))
        || (compact.contains("-----begin") && compact.contains("privatekey-----"))
}
