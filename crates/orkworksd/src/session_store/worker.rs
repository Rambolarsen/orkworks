use super::internal_mutations::InternalMutationResult;
use super::queries::{HistoryQuery, LiveRows, Page, Summary};
use super::*;
use crate::metadata::{
    internal_mutations::InternalMutation, session_transactions::MetadataRevision,
};
use crate::taskmaster::assessment_sources::{
    OriginalInputs, SqlAssessmentSources, MAX_SOURCE_BYTES,
};
use serde::Serialize;
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{
        atomic::{AtomicU8, Ordering},
        Arc, Condvar, Mutex,
    },
    time::Instant,
};
use tokio::sync::{oneshot, watch};

#[derive(Serialize)]
enum Command {
    Create(serde_json::Value),
    CreateWithWorktree(
        serde_json::Value,
        crate::session_archive::ManagedWorktreeRecord,
    ),
    Internal {
        id: String,
        created: String,
        expected: Option<MetadataRevision>,
        proof: Option<super::AttentionProof>,
        intent: Box<InternalMutation>,
    },
    Get(String),
    SessionIdOccupied(String),
    OpeningIdentity,
    ValidateObservationSource(ObservationSource),
    ValidateObservationEnding {
        source: ObservationSource,
        harness: Option<String>,
    },
    ValidateObservationOpening(OpeningIdentity),
    CaptureAssessmentSources(OriginalInputs),
    ValidateAssessmentSources {
        sources: SqlAssessmentSources,
        assessment_id: String,
        input_digest: String,
    },
    OrganizationState(String),
    CleanupStatus(OpeningIdentity),
    PendingDeletions(Option<DeletionCursor>, usize),
    DeletionRecord(String, String),
    OwnedAttention {
        id: String,
        created: String,
    },
    History(HistoryQuery),
    Live {
        ids: Vec<String>,
        response_bound: usize,
    },
    Exists(Vec<String>),
    UnresolvedLifecycleCandidates(Option<InternalCursor>, usize),
    WorkspaceInventoryCounts,
    MembershipBatch {
        ids: Vec<String>,
        expected_scope: Option<InventorySnapshotScope>,
    },
    InternalInventoryPage(InternalInventoryQuery),
    Retention(RetentionQuery),
    #[cfg(test)]
    Patch {
        id: String,
        envelope: serde_json::Value,
    },
    Organization {
        id: String,
        created: String,
        revision: String,
        choice: String,
    },
    ApplyOrganizationMutation(super::org_parity::OrganizationMutation),
    EffectiveOrganization {
        id: String,
        created_at: String,
        runtime_active: bool,
    },
    BeginDelete(super::ManualDeleteRequest),
    RecordWorkflowCleanup(SqlDeletionIdentity),
    DeletionProgress {
        id: String,
        created: String,
        progress: u8,
    },
    CompleteDelete(SqlDeletionIdentity),
    AdmitWorktreeTransfer(Box<super::org_parity::SqlWorktreeTransferAdmission>),
    FinishWorktreeTransfer(String),
    HasCompetingManagedWorktree {
        exclude_session_id: String,
        canonical_root: String,
    },
    #[cfg(test)]
    #[serde(skip)]
    Pause(std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>),
    #[cfg(test)]
    #[serde(skip)]
    CreateAtDeadlineBoundary(
        serde_json::Value,
        std::sync::mpsc::Sender<()>,
        std::sync::mpsc::Receiver<()>,
    ),
    #[cfg(test)]
    #[serde(skip)]
    CreateAtCutoff(
        serde_json::Value,
        std::sync::mpsc::Sender<()>,
        std::sync::mpsc::Receiver<()>,
    ),
    #[cfg(test)]
    #[serde(skip)]
    CreatePaused(
        serde_json::Value,
        std::sync::mpsc::Sender<()>,
        std::sync::mpsc::Receiver<()>,
    ),
}
impl Command {
    fn is_read(&self) -> bool {
        match self {
            Self::OpeningIdentity
            | Self::ValidateObservationSource(_)
            | Self::ValidateObservationEnding { .. }
            | Self::CleanupStatus(_)
            | Self::ValidateObservationOpening(_)
            | Self::CaptureAssessmentSources(_)
            | Self::ValidateAssessmentSources { .. }
            | Self::Get(_)
            | Self::SessionIdOccupied(_)
            | Self::OrganizationState(_)
            | Self::EffectiveOrganization { .. }
            | Self::PendingDeletions(..)
            | Self::DeletionRecord(..)
            | Self::OwnedAttention { .. }
            | Self::History(_)
            | Self::Live { .. }
            | Self::Exists(_)
            | Self::UnresolvedLifecycleCandidates(..)
            | Self::WorkspaceInventoryCounts
            | Self::MembershipBatch { .. }
            | Self::InternalInventoryPage(_)
            | Self::Retention(..)
            | Self::HasCompetingManagedWorktree { .. } => true,
            #[cfg(test)]
            Self::Pause(..) => true,
            _ => false,
        }
    }
    fn size(&self) -> Result<usize> {
        match self {
            Self::ValidateObservationSource(source) => source.validate()?,
            Self::ValidateObservationEnding { source, harness } => {
                source.validate()?;
                if harness.as_ref().is_some_and(|h| h.len() > 256) {
                    return Err(StoreError::TooLarge);
                }
            }
            Self::CaptureAssessmentSources(original) => original.sources().validate()?,
            Self::ValidateAssessmentSources {
                sources,
                assessment_id,
                input_digest,
            } => {
                sources.validate()?;
                if sources.assessment_id() != assessment_id
                    || sources.input_digest() != input_digest
                {
                    return Err(StoreError::Conflict);
                }
            }
            _ => {}
        }
        #[cfg(test)]
        match self {
            Self::Pause(..) => return Ok(0),
            Self::CreatePaused(value, ..)
            | Self::CreateAtCutoff(value, ..)
            | Self::CreateAtDeadlineBoundary(value, ..) => {
                return Ok(serde_json::to_vec(value)?.len())
            }
            _ => {}
        }
        Ok(serde_json::to_vec(self)?.len())
    }
    fn result_bound(&self) -> usize {
        match self {
            Self::Get(_) => MAX_RECORD,
            Self::SessionIdOccupied(_) | Self::HasCompetingManagedWorktree { .. } => {
                std::mem::size_of::<bool>()
            }
            #[cfg(test)]
            Self::Patch { .. } => MAX_RECORD,
            Self::OrganizationState(_) | Self::DeletionRecord(..) => MAX_RECORD + 4096,
            Self::OpeningIdentity
            | Self::ValidateObservationSource(_)
            | Self::ValidateObservationEnding { .. }
            | Self::CleanupStatus(_)
            | Self::ValidateObservationOpening(_) => 64,
            Self::RecordWorkflowCleanup(_) => 64,
            Self::CaptureAssessmentSources(_) => MAX_SOURCE_BYTES,
            Self::PendingDeletions(..) => 256 * 1024,
            // Canonical record plus JSON-escaped creation/session proof and decision.
            Self::Internal { .. } | Self::OwnedAttention { .. } => MAX_RECORD + 4096,
            Self::History(_) => 256 * 1024,
            // The indexed rows and their encoded copy can coexist during delivery.
            Self::Live {
                ids,
                response_bound,
            } => live_response_byte_bound(ids.len()).saturating_add(*response_bound),
            Self::Exists(ids) => ids.iter().map(|id| id.len() + 4).sum(),
            Self::UnresolvedLifecycleCandidates(..) | Self::InternalInventoryPage(_) => {
                INTERNAL_PAGE_MAX_BYTES
            }
            Self::WorkspaceInventoryCounts => 1024,
            Self::MembershipBatch { ids, .. } => ids
                .iter()
                .fold(0usize, |acc, id| {
                    acc.saturating_add(id.len().saturating_add(4))
                })
                .saturating_add(512),
            Self::Retention(..) => 256 * 1024,
            Self::Organization { .. } => 32,
            Self::ApplyOrganizationMutation(_) => 4096,
            Self::EffectiveOrganization { .. } => 8 * 1024,
            _ => 0,
        }
    }
    fn run(self, db: &mut Database) -> Result<Reply> {
        match self {
            Self::Internal {
                id,
                created,
                expected,
                proof,
                intent,
            } => Ok(Reply::Internal(db.mutate_internal_owned(
                &id,
                &created,
                expected.as_ref(),
                proof.as_ref(),
                &intent,
            )?)),
            Self::OwnedAttention { id, created } => Ok(Reply::OwnedAttention(
                db.read_owned_attention(&id, &created)?,
            )),
            Self::Create(value) => {
                db.create_session(value, None)?;
                Ok(Reply::Unit)
            }
            Self::CreateWithWorktree(value, worktree) => {
                db.create_session(value, Some(worktree))?;
                Ok(Reply::Unit)
            }
            Self::Get(id) => Ok(Reply::Detail(db.get(&id)?)),
            Self::SessionIdOccupied(id) => {
                let _budget = queries::ReadBudget::new(&db.conn);
                Ok(Reply::SessionIdOccupied(session_id_occupied(
                    &db.conn, &id,
                )?))
            }
            Self::OpeningIdentity => Ok(Reply::OpeningIdentity(db.opening_identity()?)),
            Self::ValidateObservationSource(source) => {
                db.validate_observation_source(&source)?;
                Ok(Reply::Unit)
            }
            Self::ValidateObservationEnding { source, harness } => {
                db.validate_observation_ending(&source, harness.as_deref())?;
                Ok(Reply::Unit)
            }
            Self::ValidateObservationOpening(original) => {
                db.validate_observation_opening(&original)?;
                Ok(Reply::Unit)
            }
            Self::CaptureAssessmentSources(original) => Ok(Reply::AssessmentSources(
                db.capture_assessment_sources(original)?,
            )),
            Self::ValidateAssessmentSources {
                sources,
                assessment_id,
                input_digest,
            } => {
                db.validate_assessment_sources(&sources, &assessment_id, &input_digest)?;
                Ok(Reply::Unit)
            }
            Self::OrganizationState(id) => {
                Ok(Reply::OrganizationState(db.organization_state(&id)?))
            }
            Self::CleanupStatus(original) => {
                Ok(Reply::CleanupStatus(db.cleanup_status(&original)?))
            }
            Self::PendingDeletions(after, limit) => {
                Ok(Reply::DeletionPage(db.pending_deletions(after, limit)?))
            }
            Self::DeletionRecord(id, created) => {
                Ok(Reply::DeletionRecord(db.deletion_record(&id, &created)?))
            }
            Self::History(query) => Ok(Reply::Page(db.history(query)?)),
            Self::Live { ids, .. } => Ok(Reply::LiveRows(db.live(&ids)?)),
            Self::Exists(ids) => Ok(Reply::Ids(db.exists(&ids)?)),
            Self::UnresolvedLifecycleCandidates(after, limit) => Ok(
                Reply::UnresolvedLifecyclePage(db.unresolved_lifecycle_candidates(after, limit)?),
            ),
            Self::WorkspaceInventoryCounts => Ok(Reply::WorkspaceInventoryCounts(
                db.workspace_inventory_counts()?,
            )),
            Self::MembershipBatch {
                ids,
                expected_scope,
            } => Ok(Reply::MembershipBatch(
                db.membership_batch(&ids, expected_scope.as_ref())?,
            )),
            Self::InternalInventoryPage(query) => Ok(Reply::InternalInventoryPage(
                db.internal_inventory_page(query)?,
            )),
            Self::Retention(query) => Ok(Reply::Retention(db.retention(&query)?)),
            #[cfg(test)]
            Self::Patch { id, envelope } => Ok(Reply::Detail(Some(db.patch(&id, envelope)?))),
            Self::Organization {
                id,
                created,
                revision,
                choice,
            } => Ok(Reply::Revision(
                db.organize(&id, &created, &revision, &choice)?,
            )),
            Self::ApplyOrganizationMutation(mutation) => Ok(Reply::OrganizationRecordV2(
                db.apply_organization_mutation(mutation)?,
            )),
            Self::EffectiveOrganization {
                id,
                created_at,
                runtime_active,
            } => Ok(Reply::EffectiveOrganization(db.effective_organization(
                &id,
                &created_at,
                runtime_active,
            )?)),
            Self::BeginDelete(request) => {
                db.begin_delete(request)?;
                Ok(Reply::Unit)
            }
            Self::RecordWorkflowCleanup(original) => Ok(Reply::WorkflowProgress(
                db.record_workflow_cleanup(&original)?,
            )),
            Self::DeletionProgress {
                id,
                created,
                progress,
            } => {
                db.deletion_progress(&id, &created, progress)?;
                Ok(Reply::Unit)
            }
            Self::CompleteDelete(original) => {
                db.complete_delete(&original).map(Reply::PreservedWorktree)
            }
            Self::AdmitWorktreeTransfer(admission) => {
                db.admit_worktree_transfer(*admission)?;
                Ok(Reply::Unit)
            }
            Self::FinishWorktreeTransfer(successor_id) => {
                db.finish_worktree_transfer(&successor_id)?;
                Ok(Reply::Unit)
            }
            Self::HasCompetingManagedWorktree {
                exclude_session_id,
                canonical_root,
            } => Ok(Reply::CompetingManagedWorktree(
                db.has_competing_managed_worktree(
                    &exclude_session_id,
                    std::path::Path::new(&canonical_root),
                )?,
            )),
            #[cfg(test)]
            Self::Pause(entered, release) => {
                let _ = entered.send(());
                release.recv().map_err(|_| StoreError::Cancelled)?;
                Ok(Reply::Unit)
            }
            #[cfg(test)]
            Self::CreateAtDeadlineBoundary(value, ..) => {
                db.create_session(value, None)?;
                Ok(Reply::Unit)
            }
            #[cfg(test)]
            Self::CreateAtCutoff(value, ..) => {
                db.create_session(value, None)?;
                Ok(Reply::Unit)
            }
            #[cfg(test)]
            Self::CreatePaused(value, entered, release) => {
                let _ = entered.send(());
                release.recv().map_err(|_| StoreError::Cancelled)?;
                db.create_session(value, None)?;
                Ok(Reply::Unit)
            }
        }
    }
}
#[derive(Debug)]
enum Reply {
    Unit,
    OpeningIdentity(OpeningIdentity),
    AssessmentSources(SqlAssessmentSources),
    Internal(InternalMutationResult),
    OwnedAttention(Option<(serde_json::Value, super::AttentionProof)>),
    Detail(Option<serde_json::Value>),
    SessionIdOccupied(bool),
    CompetingManagedWorktree(bool),
    OrganizationState(Option<super::OrganizationRecord>),
    OrganizationRecordV2(crate::session_archive::OrganizationRecord),
    EffectiveOrganization(super::org_parity::EffectiveOrganizationLookup),
    CleanupStatus(CleanupStatus),
    DeletionPage(DeletionPage),
    DeletionRecord(Option<DeletionRecord>),
    WorkflowProgress(u8),
    PreservedWorktree(Option<crate::session_archive::ManagedWorktreeRecord>),
    Page(Page),
    LiveRows(LiveRows),
    Ids(Vec<String>),
    UnresolvedLifecyclePage(UnresolvedLifecyclePage),
    WorkspaceInventoryCounts(WorkspaceInventoryCounts),
    MembershipBatch(MembershipBatch),
    InternalInventoryPage(InternalInventoryPage),
    Retention(Vec<RetentionRow>),
    Revision(String),
}
struct Job {
    command: Command,
    permit: Reservation,
    admitted: Instant,
    state: Arc<AtomicU8>,
    reply: oneshot::Sender<Delivered>,
    execution: Option<oneshot::Sender<ExecutionRequest>>,
    resources: Option<RuntimeWriteResources>,
}
struct Delivered {
    result: Result<Reply>,
    _permit: Reservation,
    resources: Option<RuntimeWriteResources>,
}
pub(crate) struct LiveResponseBytes {
    bytes: Vec<u8>,
    _permit: Reservation,
}
impl LiveResponseBytes {
    /// Transfer the buffer to the WebSocket without copying it. The caller
    /// retains the accompanying admission reservation through the send.
    pub(crate) fn into_text(self) -> Result<(String, impl Send)> {
        let text = String::from_utf8(self.bytes).map_err(|_| StoreError::Unavailable)?;
        Ok((text, self._permit))
    }
}

impl AsRef<[u8]> for LiveResponseBytes {
    fn as_ref(&self) -> &[u8] {
        &self.bytes
    }
}
struct Ticket {
    shared: std::sync::Weak<Shared>,
    receiver: oneshot::Receiver<Delivered>,
    state: Arc<AtomicU8>,
    deadline: Instant,
}
impl Drop for Ticket {
    fn drop(&mut self) {
        // Compete with the worker's exact queued-to-executing cutoff.
        // Once executing, disconnection never asserts rollback.
        let _ = self
            .state
            .compare_exchange(0, 2, Ordering::AcqRel, Ordering::Acquire);
        if self.state.load(Ordering::Acquire) == 2 {
            if let Some(shared) = self.shared.upgrade() {
                shared.retire_cancelled(&self.state);
            }
        }
    }
}
struct PreparedJob {
    shared: Arc<Shared>,
    job: Job,
    ticket: Ticket,
}
pub(crate) struct MutationCancellation {
    state: Arc<AtomicU8>,
}
impl MutationCancellation {
    /// Competes with the exact worker grant; false never asserts rollback.
    pub(crate) fn cancel(&self) -> bool {
        self.state
            .compare_exchange(0, 2, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }
}
impl Drop for MutationCancellation {
    fn drop(&mut self) {
        let _ = self.cancel();
    }
}
pub(crate) struct ExecutionGrant {
    decision: Option<std::sync::mpsc::Sender<ExecutionDecision>>,
}
impl ExecutionGrant {
    /// Only call after releasing the application currentness guards.
    pub(crate) fn execute(mut self) -> Result<()> {
        self.decision
            .take()
            .ok_or(StoreError::Unavailable)?
            .send(ExecutionDecision::Run)
            .map_err(|_| StoreError::Unavailable)
    }
}
impl Drop for ExecutionGrant {
    fn drop(&mut self) {
        if let Some(decision) = self.decision.take() {
            let _ = decision.send(ExecutionDecision::Reject);
        }
    }
}
pub(crate) struct ExecutionRequest {
    decision: Option<std::sync::mpsc::Sender<ExecutionDecision>>,
    state: Arc<AtomicU8>,
    deadline: Instant,
}
enum ExecutionDecision {
    Run,
    Reject,
    Expired,
}
impl ExecutionRequest {
    /// The application calls this under its short currentness guards. This
    /// competes with Ticket cancellation at the same execution cutoff.
    pub(crate) fn grant(mut self) -> Result<ExecutionGrant> {
        if self
            .state
            .compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
            || Instant::now() >= self.deadline
        {
            if let Some(decision) = self.decision.take() {
                let _ = decision.send(ExecutionDecision::Expired);
            }
            return Err(StoreError::Expired);
        }
        Ok(ExecutionGrant {
            decision: Some(self.decision.take().ok_or(StoreError::Unavailable)?),
        })
    }
}
impl Drop for ExecutionRequest {
    fn drop(&mut self) {
        if let Some(decision) = self.decision.take() {
            let _ = decision.send(ExecutionDecision::Reject);
        }
    }
}
impl PreparedJob {
    fn enqueue(self, gate: Option<oneshot::Sender<ExecutionRequest>>) -> Result<Ticket> {
        let Self {
            shared,
            mut job,
            ticket,
        } = self;
        let mut queue = shared.queue.lock().map_err(|_| StoreError::Unavailable)?;
        if queue.closed {
            return Err(StoreError::Unavailable);
        }
        if Instant::now() >= ticket.deadline {
            return Err(StoreError::Expired);
        }
        job.execution = gate;
        if job.command.is_read() {
            queue.reads.push_back(job);
        } else {
            queue.mutations.push_back(job);
        }
        shared.ready.notify_one();
        Ok(ticket)
    }
}
struct Reservation {
    shared: Arc<Shared>,
    bytes: usize,
    read: bool,
    pending: bool,
}
impl Reservation {
    fn executing(&mut self) {
        if self.pending {
            if let Ok(mut q) = self.shared.queue.lock() {
                if self.read {
                    q.pending_reads -= 1;
                } else {
                    q.pending_mutations -= 1;
                }
                self.pending = false;
            }
        }
    }
}
impl Drop for Reservation {
    fn drop(&mut self) {
        if let Ok(mut q) = self.shared.queue.lock() {
            q.bytes -= self.bytes;
            if self.pending {
                if self.read {
                    q.pending_reads -= 1;
                } else {
                    q.pending_mutations -= 1;
                }
            }
        }
    }
}
async fn receive_delivery(mut ticket: Ticket) -> Result<Delivered> {
    tokio::select! {
        delivered=&mut ticket.receiver=>delivered.map_err(|_|StoreError::Unavailable),
        _=tokio::time::sleep_until(ticket.deadline.into())=>{
            if ticket.state.compare_exchange(0,2,Ordering::AcqRel,Ordering::Acquire).is_ok(){return Err(StoreError::Expired);}
            // Execution has begun: retain the definitive result internally.
            (&mut ticket.receiver).await.map_err(|_|StoreError::Unavailable)
        }
    }
}
async fn receive(ticket: Ticket) -> Result<Reply> {
    receive_delivery(ticket).await?.result
}
#[derive(Default)]
struct Queue {
    mutations: VecDeque<Job>,
    reads: VecDeque<Job>,
    bytes: usize,
    pending_mutations: usize,
    pending_reads: usize,
    closed: bool,
}
struct Shared {
    opening: std::sync::OnceLock<OpeningIdentity>,
    root_identity: std::sync::OnceLock<Arc<crate::workspace_runtime::WorkspaceIdentity>>,
    queue: Mutex<Queue>,
    ready: Condvar,
    lanes: Mutex<std::collections::HashMap<String, std::sync::Weak<tokio::sync::Mutex<()>>>>,
    #[cfg(test)]
    after_claim: Mutex<Option<(String, oneshot::Sender<()>, std::sync::mpsc::Receiver<()>)>>,
    #[cfg(test)]
    before_live: Mutex<Option<(oneshot::Sender<()>, std::sync::mpsc::Receiver<()>)>>,
    #[cfg(test)]
    before_get: Mutex<
        Option<(
            String,
            usize,
            oneshot::Sender<()>,
            std::sync::mpsc::Receiver<()>,
        )>,
    >,
}
impl Shared {
    fn retire_cancelled(&self, state: &Arc<AtomicU8>) {
        // The queued-to-executing CAS has already rejected execution. Remove
        // only this exact ticket; a dequeued/executing owner keeps its resources.
        let retired = self.queue.lock().ok().and_then(|mut queue| {
            if let Some(index) = queue
                .mutations
                .iter()
                .position(|job| Arc::ptr_eq(&job.state, state))
            {
                queue.mutations.remove(index)
            } else if let Some(index) = queue
                .reads
                .iter()
                .position(|job| Arc::ptr_eq(&job.state, state))
            {
                queue.reads.remove(index)
            } else {
                None
            }
        });
        // Reservation::drop reacquires queue; never drop a job under its mutex.
        drop(retired);
    }
}
struct Startup {
    shared: Arc<Shared>,
    finished: watch::Receiver<bool>,
    ready: oneshot::Receiver<Result<()>>,
    owns_worker: bool,
}
impl Drop for Startup {
    fn drop(&mut self) {
        if self.owns_worker {
            if let Ok(mut queue) = self.shared.queue.lock() {
                queue.closed = true;
                self.shared.ready.notify_one();
            }
        }
    }
}
pub(crate) struct PreparedInternalMutation {
    prepared: PreparedJob,
    id: String,
}
pub(crate) struct InternalMutationTicket {
    ticket: Ticket,
}
pub(crate) struct RuntimeWriteResources {
    _lane: tokio::sync::OwnedMutexGuard<()>,
    _secondary_lane: Option<tokio::sync::OwnedMutexGuard<()>>,
    _lease: Option<Arc<crate::workspace_runtime::WorkspaceLease>>,
    _organization: Option<crate::session_archive::Reservation>,
}
impl RuntimeWriteResources {
    pub(crate) fn with_secondary_lane(mut self, lane: tokio::sync::OwnedMutexGuard<()>) -> Self {
        self._secondary_lane = Some(lane);
        self
    }
    pub(crate) fn with_organization(
        mut self,
        reservation: crate::session_archive::Reservation,
    ) -> Self {
        self._organization = Some(reservation);
        self
    }
    pub(crate) fn new(
        lane: tokio::sync::OwnedMutexGuard<()>,
        lease: Option<Arc<crate::workspace_runtime::WorkspaceLease>>,
    ) -> Self {
        Self {
            _lane: lane,
            _secondary_lane: None,
            _lease: lease,
            _organization: None,
        }
    }
}
pub(crate) struct InternalCompletion {
    pub(crate) outcome: InternalMutationResult,
    _resources: Option<RuntimeWriteResources>,
    _permit: Reservation,
}
impl PreparedInternalMutation {
    pub(crate) fn cancellation(&self) -> MutationCancellation {
        MutationCancellation {
            state: self.prepared.ticket.state.clone(),
        }
    }

    pub(crate) fn lane(&self) -> Result<Arc<tokio::sync::Mutex<()>>> {
        SessionStore::shared_lane(&self.prepared.shared, &self.id)
    }
    pub(crate) fn deadline(&self) -> Instant {
        self.prepared.ticket.deadline
    }
    pub(crate) fn enqueue(
        mut self,
        resources: RuntimeWriteResources,
    ) -> Result<(InternalMutationTicket, oneshot::Receiver<ExecutionRequest>)> {
        let (ready, request) = oneshot::channel();
        self.prepared.job.resources = Some(resources);
        let ticket = self.prepared.enqueue(Some(ready))?;
        Ok((InternalMutationTicket { ticket }, request))
    }
}
impl InternalMutationTicket {
    pub(crate) async fn finish(self) -> Result<InternalCompletion> {
        let Delivered {
            result,
            _permit,
            resources,
        } = receive_delivery(self.ticket).await?;
        match result? {
            Reply::Internal(outcome) => Ok(InternalCompletion {
                outcome,
                _resources: resources,
                _permit,
            }),
            _ => Err(StoreError::Unavailable),
        }
    }
}
pub(crate) struct PreparedOrganization {
    prepared: PreparedJob,
    id: String,
}
pub(crate) struct OrganizationTicket {
    ticket: Ticket,
}
#[derive(Clone, Debug)]
pub(crate) enum OrganizationChange {
    Revision(String),
    DeletionAdmitted,
}
pub(crate) struct OrganizationCompletion {
    pub(crate) change: OrganizationChange,
    _resources: Option<RuntimeWriteResources>,
    _permit: Reservation,
}
impl PreparedOrganization {
    pub(crate) fn cancellation(&self) -> MutationCancellation {
        MutationCancellation {
            state: self.prepared.ticket.state.clone(),
        }
    }
    pub(crate) fn lane(&self) -> Result<Arc<tokio::sync::Mutex<()>>> {
        SessionStore::shared_lane(&self.prepared.shared, &self.id)
    }
    pub(crate) fn deadline(&self) -> Instant {
        self.prepared.ticket.deadline
    }
    pub(crate) fn enqueue(
        mut self,
        resources: RuntimeWriteResources,
    ) -> Result<(OrganizationTicket, oneshot::Receiver<ExecutionRequest>)> {
        let (ready, request) = oneshot::channel();
        self.prepared.job.resources = Some(resources);
        let ticket = self.prepared.enqueue(Some(ready))?;
        Ok((OrganizationTicket { ticket }, request))
    }
}
impl OrganizationTicket {
    pub(crate) async fn finish(self) -> Result<OrganizationCompletion> {
        let Delivered {
            result,
            _permit,
            resources,
        } = receive_delivery(self.ticket).await?;
        let change = match result? {
            Reply::OrganizationRecordV2(record) => {
                OrganizationChange::Revision(record.revision.to_string())
            }
            Reply::Unit => OrganizationChange::DeletionAdmitted,
            _ => return Err(StoreError::Unavailable),
        };
        Ok(OrganizationCompletion {
            change,
            _resources: resources,
            _permit,
        })
    }
}
pub(crate) struct PreparedWorktreeTransfer {
    prepared: PreparedJob,
}
pub(crate) struct WorktreeTransferTicket {
    ticket: Ticket,
}
impl PreparedWorktreeTransfer {
    pub(crate) fn cancellation(&self) -> MutationCancellation {
        MutationCancellation {
            state: self.prepared.ticket.state.clone(),
        }
    }
    pub(crate) fn enqueue(
        mut self,
        resources: RuntimeWriteResources,
    ) -> Result<(WorktreeTransferTicket, oneshot::Receiver<ExecutionRequest>)> {
        let (ready, request) = oneshot::channel();
        self.prepared.job.resources = Some(resources);
        let ticket = self.prepared.enqueue(Some(ready))?;
        Ok((WorktreeTransferTicket { ticket }, request))
    }
}
impl WorktreeTransferTicket {
    pub(crate) async fn finish(self) -> Result<()> {
        let Delivered {
            result,
            _permit,
            resources,
        } = receive_delivery(self.ticket).await?;
        drop(resources);
        match result? {
            Reply::Unit => Ok(()),
            _ => Err(StoreError::Unavailable),
        }
    }
}
pub(crate) struct SessionStore {
    shared: Arc<Shared>,
    finished: watch::Receiver<bool>,
    root: PathBuf,
    workspace: String,
    notices: Mutex<super::OpeningNotices>,
}
impl SessionStore {
    pub(crate) fn notices(&self) -> super::OpeningNotices {
        self.notices.lock().unwrap().clone()
    }
    pub(crate) fn note(&self, change: impl FnOnce(&mut super::OpeningNotices)) {
        change(&mut self.notices.lock().unwrap());
    }
    /// Same per-session lane as metadata mutations; no SQL command reservation.
    pub(crate) fn runtime_lane(&self, id: &str) -> Result<Arc<tokio::sync::Mutex<()>>> {
        Self::shared_lane(&self.shared, id)
    }
    pub(crate) fn session_lane(&self, id: &str) -> Result<Arc<tokio::sync::Mutex<()>>> {
        Self::shared_lane(&self.shared, id)
    }
    fn shared_lane(shared: &Shared, id: &str) -> Result<Arc<tokio::sync::Mutex<()>>> {
        let mut lanes = shared.lanes.lock().map_err(|_| StoreError::Unavailable)?;
        lanes.retain(|_, lane| lane.strong_count() > 0);
        if let Some(lane) = lanes.get(id).and_then(std::sync::Weak::upgrade) {
            return Ok(lane);
        }
        let lane = Arc::new(tokio::sync::Mutex::new(()));
        lanes.insert(id.to_owned(), Arc::downgrade(&lane));
        Ok(lane)
    }
    pub(crate) async fn initialize(root: PathBuf, workspace: String) -> Result<Self> {
        Self::start(root, workspace, true).await
    }
    /// Test-only: checks neither the activation marker nor the restore fence.
    #[cfg(test)]
    pub(crate) async fn open(root: PathBuf, workspace: String) -> Result<Self> {
        Self::start(root, workspace, false).await
    }
    async fn start(root: PathBuf, workspace: String, create: bool) -> Result<Self> {
        Self::start_leased(root, workspace, create, None).await
    }
    /// Checks neither the activation marker nor the restore fence, so it stays private
    /// to `open_activated_workspace`.
    async fn open_leased(
        root: PathBuf,
        workspace: String,
        lease: Arc<crate::workspace_runtime::WorkspaceLease>,
    ) -> Result<Self> {
        Self::start_leased(root, workspace, false, Some(lease)).await
    }
    /// Opens an already-activated Format-2 workspace (`format.json` + schema-3 `v1.sqlite`)
    /// under the caller's held `WorkspaceLease`. Fails closed on unactivated Format-1 workspaces,
    /// active `restore-fence.json`, missing/invalid markers, unsupported schema versions, corrupt
    /// stores, or epoch swaps between inspection and worker open. A transaction interrupted
    /// by a crash is rolled back first, once the fence and marker checks pass.
    pub(crate) async fn open_activated_workspace(
        root: PathBuf,
        workspace: String,
        lease: Arc<crate::workspace_runtime::WorkspaceLease>,
    ) -> Result<Self> {
        use super::activation::{
            inspect_workspace_storage_format, revalidate_lease_and_root,
            settle_interrupted_transaction, verify_lease_and_root, MaintenanceBlockKind,
            WorkspaceStorageInspection,
        };
        let root_for_check = root.clone();
        let workspace_for_check = workspace.clone();
        let lease_for_check = Arc::clone(&lease);
        let (root_identity, marker) = tokio::task::spawn_blocking(move || {
            let root_identity = verify_lease_and_root(&lease_for_check, &root_for_check)
                .map_err(|_| StoreError::Conflict)?;
            settle_interrupted_transaction(&root_for_check, &workspace_for_check);
            let marker =
                match inspect_workspace_storage_format(&root_for_check, &workspace_for_check) {
                    WorkspaceStorageInspection::Format2SqliteReady { marker, .. } => marker,
                    WorkspaceStorageInspection::Format2SqliteNeedsUpgrade { .. } => {
                        return Err(StoreError::Unsupported);
                    }
                    WorkspaceStorageInspection::LegacyFormat1Clean => {
                        return Err(StoreError::Unavailable);
                    }
                    WorkspaceStorageInspection::BlockedNeedsMaintenance { kind, reason } => {
                        let lower = reason.to_ascii_lowercase();
                        return Err(match kind {
                            MaintenanceBlockKind::InvalidActivationMarker => {
                                if lower.contains("workspace does not match") {
                                    StoreError::Conflict
                                } else if lower.contains("unsupported") {
                                    StoreError::Unsupported
                                } else {
                                    StoreError::Corrupt
                                }
                            }
                            MaintenanceBlockKind::DatabaseCorruptOrUnsupported => {
                                if lower.contains("unsupported") {
                                    StoreError::Unsupported
                                } else if lower.contains("conflict") {
                                    StoreError::Conflict
                                } else {
                                    StoreError::Corrupt
                                }
                            }
                            MaintenanceBlockKind::DatabaseMarkerMismatch => StoreError::Conflict,
                            MaintenanceBlockKind::RestoreFencePresent
                            | MaintenanceBlockKind::UnpublishedRestoreFence
                            | MaintenanceBlockKind::MissingActivationMarker
                            | MaintenanceBlockKind::MissingDatabase
                            | MaintenanceBlockKind::UnsettledCutoverArtifacts => {
                                StoreError::Unavailable
                            }
                        });
                    }
                };
            Ok((root_identity, marker))
        })
        .await
        .map_err(|_| StoreError::Unavailable)??;

        let lease_for_recheck = Arc::clone(&lease);
        let store = Self::open_leased(root.clone(), workspace, lease).await?;
        let opened_epoch = match store.opening_identity().await {
            Ok(identity) => identity.epoch().to_owned(),
            Err(err) => {
                let _ = store.close().await;
                return Err(err);
            }
        };
        let recheck_ok = tokio::task::spawn_blocking(move || {
            revalidate_lease_and_root(
                &lease_for_recheck,
                &root_identity,
                &root,
                "after opening activated format-2 worker",
            )
            .is_ok()
        })
        .await
        .unwrap_or(false);
        if opened_epoch != marker.epoch || !recheck_ok {
            let _ = store.close().await;
            return Err(StoreError::Conflict);
        }
        Ok(store)
    }
    async fn start_leased(
        root: PathBuf,
        workspace: String,
        create: bool,
        lease: Option<Arc<crate::workspace_runtime::WorkspaceLease>>,
    ) -> Result<Self> {
        let mut startup = Self::launch_leased(root.clone(), workspace.clone(), create, lease)?;
        (&mut startup.ready)
            .await
            .map_err(|_| StoreError::Unavailable)??;
        startup.owns_worker = false;
        Ok(Self {
            shared: startup.shared.clone(),
            finished: startup.finished.clone(),
            root,
            workspace,
            notices: Default::default(),
        })
    }
    #[cfg(test)]
    fn launch(root: PathBuf, workspace: String, create: bool) -> Result<Startup> {
        Self::launch_leased(root, workspace, create, None)
    }
    fn launch_leased(
        root: PathBuf,
        workspace: String,
        create: bool,
        lease: Option<Arc<crate::workspace_runtime::WorkspaceLease>>,
    ) -> Result<Startup> {
        let shared = Arc::new(Shared {
            opening: std::sync::OnceLock::new(),
            root_identity: std::sync::OnceLock::new(),
            queue: Mutex::new(Queue::default()),
            ready: Condvar::new(),
            lanes: Mutex::new(Default::default()),
            #[cfg(test)]
            after_claim: Mutex::new(None),
            #[cfg(test)]
            before_live: Mutex::new(None),
            #[cfg(test)]
            before_get: Mutex::new(None),
        });
        let (ready_tx, ready_rx) = oneshot::channel();
        let (finished_tx, finished) = watch::channel(false);
        let worker = shared.clone();
        std::thread::Builder::new()
            .name("session-store".into())
            .spawn(move || {
                let path = root.join("session-store").join("v1.sqlite");
                let db = (|| {
                    if create {
                        std::fs::create_dir_all(root.join("session-store"))?;
                    }
                    let identity =
                        Arc::new(crate::workspace_runtime::WorkspaceIdentity::resolve(&root)?);
                    let db = if create {
                        Database::create(&path, &workspace)
                    } else {
                        Database::open(&path, &workspace)
                    }?;
                    identity.revalidate()?;
                    worker
                        .root_identity
                        .set(identity)
                        .map_err(|_| StoreError::Unavailable)?;
                    worker
                        .opening
                        .set(db.opening_identity()?)
                        .map_err(|_| StoreError::Unavailable)?;
                    Ok::<_, StoreError>(db)
                })();
                match db {
                    Ok(mut db) => {
                        if ready_tx.send(Ok(())).is_ok() {
                            run_worker(&worker, &mut db);
                        }
                    }
                    Err(error) => {
                        let _ = ready_tx.send(Err(error));
                    }
                }
                // Connection and startup lease are settled before close completes.
                drop(lease);
                let _ = finished_tx.send(true);
            })?;
        Ok(Startup {
            shared,
            finished,
            ready: ready_rx,
            owns_worker: true,
        })
    }
    fn prepare(&self, command: Command) -> Result<PreparedJob> {
        let intent = command.size()?;
        if intent > MAX_RECORD {
            return Err(StoreError::TooLarge);
        }
        let bytes = intent
            .checked_add(command.result_bound())
            .ok_or(StoreError::TooLarge)?;
        if bytes > 32 * 1024 * 1024 {
            return Err(StoreError::TooLarge);
        }
        let (reply, receiver) = oneshot::channel();
        let read = command.is_read();
        let mut queue = self
            .shared
            .queue
            .lock()
            .map_err(|_| StoreError::Unavailable)?;
        if queue.closed {
            return Err(StoreError::Unavailable);
        }
        if (read && queue.pending_reads >= 8)
            || (!read && queue.pending_mutations >= 32)
            || queue.bytes + bytes > 32 * 1024 * 1024
        {
            return Err(StoreError::QueueFull);
        }
        queue.bytes += bytes;
        if read {
            queue.pending_reads += 1;
        } else {
            queue.pending_mutations += 1;
        }
        drop(queue);
        let permit = Reservation {
            shared: self.shared.clone(),
            bytes,
            read,
            pending: true,
        };
        let admitted = Instant::now();
        let state = Arc::new(AtomicU8::new(0));
        let job = Job {
            command,
            permit,
            admitted,
            state: state.clone(),
            reply,
            execution: None,
            resources: None,
        };
        Ok(PreparedJob {
            shared: self.shared.clone(),
            job,
            ticket: Ticket {
                shared: Arc::downgrade(&self.shared),
                receiver,
                state,
                deadline: admitted + Duration::from_secs(2),
            },
        })
    }
    fn submit(&self, command: Command) -> Result<Ticket> {
        self.prepare(command)?.enqueue(None)
    }
    async fn request(&self, command: Command) -> Result<Reply> {
        receive(self.submit(command)?).await
    }
    pub(crate) fn location(&self) -> (&std::path::Path, &str) {
        (&self.root, &self.workspace)
    }
    pub(crate) fn prepare_internal(
        &self,
        id: String,
        created: String,
        intent: InternalMutation,
    ) -> Result<PreparedInternalMutation> {
        self.prepare_internal_owned(id, created, None, None, intent)
    }
    pub(crate) fn prepare_internal_owned(
        &self,
        id: String,
        created: String,
        expected: Option<MetadataRevision>,
        proof: Option<super::AttentionProof>,
        intent: InternalMutation,
    ) -> Result<PreparedInternalMutation> {
        if id.is_empty()
            || id.len() > 256
            || created.is_empty()
            || created.len() > 256
            || !id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
        {
            return Err(StoreError::Invalid("invalid creation identity".into()));
        }
        let prepared = self.prepare(Command::Internal {
            id: id.clone(),
            created,
            expected,
            proof,
            intent: Box::new(intent),
        })?;
        Ok(PreparedInternalMutation { prepared, id })
    }
    pub(crate) async fn mutate_internal(
        &self,
        id: String,
        created: String,
        expected: Option<MetadataRevision>,
        intent: InternalMutation,
    ) -> Result<InternalMutationResult> {
        match self
            .request(Command::Internal {
                id,
                created,
                expected,
                proof: None,
                intent: Box::new(intent),
            })
            .await?
        {
            Reply::Internal(value) => Ok(value),
            _ => Err(StoreError::Unavailable),
        }
    }
    pub(crate) async fn read_owned_attention(
        &self,
        id: String,
        created: String,
    ) -> Result<Option<(serde_json::Value, super::AttentionProof)>> {
        match self
            .request(Command::OwnedAttention { id, created })
            .await?
        {
            Reply::OwnedAttention(value) => Ok(value),
            _ => Err(StoreError::Unavailable),
        }
    }
    pub(crate) async fn mutate_owned_attention(
        &self,
        id: String,
        created: String,
        proof: super::AttentionProof,
        intent: InternalMutation,
    ) -> Result<InternalMutationResult> {
        match self
            .request(Command::Internal {
                id,
                created,
                expected: None,
                proof: Some(proof),
                intent: Box::new(intent),
            })
            .await?
        {
            Reply::Internal(value) => Ok(value),
            _ => Err(StoreError::Unavailable),
        }
    }
    pub(crate) async fn create(&self, value: serde_json::Value) -> Result<()> {
        match self.request(Command::Create(value)).await? {
            Reply::Unit => Ok(()),
            _ => Err(StoreError::Unavailable),
        }
    }
    /// Saves both or neither, so an owned worktree is never without its session.
    pub(crate) async fn create_with_worktree(
        &self,
        value: serde_json::Value,
        worktree: crate::session_archive::ManagedWorktreeRecord,
    ) -> Result<()> {
        match self
            .request(Command::CreateWithWorktree(value, worktree))
            .await?
        {
            Reply::Unit => Ok(()),
            _ => Err(StoreError::Unavailable),
        }
    }
    pub(crate) async fn get(&self, id: String) -> Result<Option<serde_json::Value>> {
        match self.request(Command::Get(id)).await? {
            Reply::Detail(value) => Ok(value),
            _ => Err(StoreError::Unavailable),
        }
    }
    /// For classifying refused creation only. Insertion still checks in its transaction.
    pub(crate) async fn session_id_occupied(&self, id: &str) -> Result<bool> {
        match self
            .request(Command::SessionIdOccupied(id.to_owned()))
            .await?
        {
            Reply::SessionIdOccupied(occupied) => Ok(occupied),
            _ => Err(StoreError::Unavailable),
        }
    }
    pub(crate) async fn history(&self, query: HistoryQuery) -> Result<Page> {
        match self.request(Command::History(query)).await? {
            Reply::Page(value) => Ok(value),
            _ => Err(StoreError::Unavailable),
        }
    }
    pub(crate) async fn encode_live(
        &self,
        ids: Vec<String>,
        removal_bytes: usize,
        encode: impl FnOnce(Vec<Summary>, i64) -> Result<Vec<u8>>,
    ) -> Result<LiveResponseBytes> {
        if ids.len() > LIVE_RESPONSE_MAX_ROWS {
            return Err(StoreError::TooLarge);
        }
        let response_bound = live_response_byte_bound(ids.len())
            .saturating_add(removal_bytes)
            .min(LIVE_RESPONSE_MAX_BYTES);
        let Delivered {
            result, _permit, ..
        } = receive_delivery(self.submit(Command::Live {
            ids,
            response_bound,
        })?)
        .await?;
        let Reply::LiveRows(live) = result? else {
            return Err(StoreError::Unavailable);
        };
        let bytes = encode(live.rows, live.history_generation)?;
        if bytes.capacity() > response_bound {
            return Err(StoreError::TooLarge);
        }
        Ok(LiveResponseBytes { bytes, _permit })
    }
    pub(crate) async fn exists(&self, ids: Vec<String>) -> Result<Vec<String>> {
        match self.request(Command::Exists(ids)).await? {
            Reply::Ids(value) => Ok(value),
            _ => Err(StoreError::Unavailable),
        }
    }
    pub(crate) async fn unresolved_lifecycle_candidates(
        &self,
        after: Option<InternalCursor>,
        limit: usize,
    ) -> Result<UnresolvedLifecyclePage> {
        match self
            .request(Command::UnresolvedLifecycleCandidates(after, limit))
            .await?
        {
            Reply::UnresolvedLifecyclePage(value) => Ok(value),
            _ => Err(StoreError::Unavailable),
        }
    }
    pub(crate) async fn workspace_inventory_counts(&self) -> Result<WorkspaceInventoryCounts> {
        match self.request(Command::WorkspaceInventoryCounts).await? {
            Reply::WorkspaceInventoryCounts(value) => Ok(value),
            _ => Err(StoreError::Unavailable),
        }
    }
    pub(crate) async fn membership_batch(
        &self,
        ids: Vec<String>,
        expected_scope: Option<InventorySnapshotScope>,
    ) -> Result<MembershipBatch> {
        match self
            .request(Command::MembershipBatch {
                ids,
                expected_scope,
            })
            .await?
        {
            Reply::MembershipBatch(value) => Ok(value),
            _ => Err(StoreError::Unavailable),
        }
    }
    pub(crate) async fn retained_membership(&self, ids: Vec<String>) -> Result<RetainedMembership> {
        internal_inventory::collect_retained_membership(self, ids).await
    }
    pub(crate) async fn internal_inventory_page(
        &self,
        query: InternalInventoryQuery,
    ) -> Result<InternalInventoryPage> {
        match self.request(Command::InternalInventoryPage(query)).await? {
            Reply::InternalInventoryPage(value) => Ok(value),
            _ => Err(StoreError::Unavailable),
        }
    }
    pub(crate) async fn collect_internal_inventory(
        &self,
        filter: InternalInventoryFilter,
        chunk_limit: usize,
        max_rows: usize,
    ) -> Result<InternalInventorySnapshot> {
        internal_inventory::collect_internal_inventory(self, filter, chunk_limit, max_rows).await
    }
    pub(crate) async fn retention(&self, query: RetentionQuery) -> Result<Vec<RetentionRow>> {
        match self.request(Command::Retention(query)).await? {
            Reply::Retention(rows) => Ok(rows),
            _ => Err(StoreError::Unavailable),
        }
    }
    #[cfg(test)]
    pub(crate) async fn patch(
        &self,
        id: String,
        envelope: serde_json::Value,
    ) -> Result<serde_json::Value> {
        match self.request(Command::Patch { id, envelope }).await? {
            Reply::Detail(Some(value)) => Ok(value),
            _ => Err(StoreError::Unavailable),
        }
    }
    pub(crate) async fn organization_state(
        &self,
        id: String,
    ) -> Result<Option<super::OrganizationRecord>> {
        match self.request(Command::OrganizationState(id)).await? {
            Reply::OrganizationState(value) => Ok(value),
            _ => Err(StoreError::Unavailable),
        }
    }
    pub(crate) async fn apply_organization_mutation(
        &self,
        mutation: super::org_parity::OrganizationMutation,
    ) -> Result<crate::session_archive::OrganizationRecord> {
        match self
            .request(Command::ApplyOrganizationMutation(mutation))
            .await?
        {
            Reply::OrganizationRecordV2(value) => Ok(value),
            _ => Err(StoreError::Unavailable),
        }
    }
    pub(crate) async fn effective_organization(
        &self,
        id: String,
        created_at: String,
        runtime_active: bool,
    ) -> Result<super::org_parity::EffectiveOrganizationLookup> {
        match self
            .request(Command::EffectiveOrganization {
                id,
                created_at,
                runtime_active,
            })
            .await?
        {
            Reply::EffectiveOrganization(value) => Ok(value),
            _ => Err(StoreError::Unavailable),
        }
    }
    pub(crate) fn prepare_organization(
        &self,
        mutation: super::org_parity::OrganizationMutation,
    ) -> Result<PreparedOrganization> {
        let id = mutation.id.clone();
        if id.is_empty()
            || id.len() > 256
            || mutation.created_at.is_empty()
            || mutation.created_at.len() > 256
            || !id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
        {
            return Err(StoreError::Invalid("invalid creation identity".into()));
        }
        let prepared = self.prepare(Command::ApplyOrganizationMutation(mutation))?;
        Ok(PreparedOrganization { prepared, id })
    }
    pub(crate) async fn organize(
        &self,
        id: String,
        created: String,
        revision: String,
        choice: String,
    ) -> Result<String> {
        match self
            .request(Command::Organization {
                id,
                created,
                revision,
                choice,
            })
            .await?
        {
            Reply::Revision(value) => Ok(value),
            _ => Err(StoreError::Unavailable),
        }
    }
    pub(crate) fn prepare_delete(
        &self,
        request: super::ManualDeleteRequest,
    ) -> Result<PreparedOrganization> {
        let id = request.id.clone();
        if id.is_empty()
            || id.len() > 256
            || request.created_at.is_empty()
            || request.created_at.len() > 256
            || !id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
        {
            return Err(StoreError::Invalid("invalid creation identity".into()));
        }
        let prepared = self.prepare(Command::BeginDelete(request))?;
        Ok(PreparedOrganization { prepared, id })
    }
    pub(crate) fn prepare_worktree_transfer(
        &self,
        admission: super::org_parity::SqlWorktreeTransferAdmission,
    ) -> Result<PreparedWorktreeTransfer> {
        if !crate::session_archive::is_valid_session_id(&admission.predecessor_id)
            || admission.predecessor_created_at.is_empty()
            || admission.predecessor_created_at.len() > 256
            || admission.canonical_root.is_empty()
            || admission.canonical_root.len() > 4096
        {
            return Err(StoreError::Invalid(
                "invalid worktree transfer admission request".into(),
            ));
        }
        let prepared = self.prepare(Command::AdmitWorktreeTransfer(Box::new(admission)))?;
        Ok(PreparedWorktreeTransfer { prepared })
    }
    pub(crate) async fn finish_worktree_transfer(&self, successor_id: &str) -> Result<()> {
        if !crate::session_archive::is_valid_session_id(successor_id) {
            return Err(StoreError::Invalid("invalid session id".into()));
        }
        match self
            .request(Command::FinishWorktreeTransfer(successor_id.to_owned()))
            .await?
        {
            Reply::Unit => Ok(()),
            _ => Err(StoreError::Unavailable),
        }
    }
    pub(crate) async fn has_competing_managed_worktree(
        &self,
        exclude_session_id: &str,
        canonical_root: &std::path::Path,
    ) -> Result<bool> {
        if !exclude_session_id.is_empty()
            && !crate::session_archive::is_valid_session_id(exclude_session_id)
        {
            return Err(StoreError::Invalid("invalid session id".into()));
        }
        let canonical_root = canonical_root
            .to_str()
            .ok_or_else(|| StoreError::Invalid("non-utf8 worktree root".into()))?
            .to_owned();
        if canonical_root.is_empty() || canonical_root.len() > 4096 {
            return Err(StoreError::Invalid("invalid worktree root".into()));
        }
        match self
            .request(Command::HasCompetingManagedWorktree {
                exclude_session_id: exclude_session_id.to_owned(),
                canonical_root,
            })
            .await?
        {
            Reply::CompetingManagedWorktree(found) => Ok(found),
            _ => Err(StoreError::Unavailable),
        }
    }
    /// Fixture admission for a session without a managed worktree.
    #[cfg(test)]
    pub(crate) async fn begin_delete(
        &self,
        id: String,
        created: String,
        revision: String,
        organization_revision: String,
    ) -> Result<()> {
        let request =
            super::testing_delete_request(&id, &created, &revision, &organization_revision);
        match self.request(Command::BeginDelete(request)).await? {
            Reply::Unit => Ok(()),
            _ => Err(StoreError::Unavailable),
        }
    }
    pub(crate) async fn capture_assessment_sources(
        &self,
        original: OriginalInputs,
    ) -> Result<SqlAssessmentSources> {
        match self
            .request(Command::CaptureAssessmentSources(original))
            .await?
        {
            Reply::AssessmentSources(sources) => Ok(sources),
            _ => Err(StoreError::Unavailable),
        }
    }
    pub(crate) async fn validate_assessment_sources(
        &self,
        sources: SqlAssessmentSources,
        assessment_id: String,
        input_digest: String,
    ) -> Result<()> {
        match self
            .request(Command::ValidateAssessmentSources {
                sources,
                assessment_id,
                input_digest,
            })
            .await?
        {
            Reply::Unit => Ok(()),
            _ => Err(StoreError::Unavailable),
        }
    }
    pub(crate) async fn validate_observation_opening(&self) -> Result<OpeningIdentity> {
        let original = self
            .shared
            .opening
            .get()
            .cloned()
            .ok_or(StoreError::Unavailable)?;
        match self
            .request(Command::ValidateObservationOpening(original.clone()))
            .await?
        {
            Reply::Unit => Ok(original),
            _ => Err(StoreError::Unavailable),
        }
    }
    pub(crate) fn observation_root_identity(
        &self,
    ) -> Result<Arc<crate::workspace_runtime::WorkspaceIdentity>> {
        self.shared
            .root_identity
            .get()
            .cloned()
            .ok_or(StoreError::Unavailable)
    }
    /// Original worker opening identity is retained at startup, never adopted from a later header.
    pub(crate) async fn capture_observation_source(
        &self,
        id: String,
        created: String,
    ) -> Result<ObservationSource> {
        let original = ObservationSource::captured(
            self.shared.opening.get().ok_or(StoreError::Unavailable)?,
            &self.workspace,
            id,
            created,
        )?;
        self.validate_observation_source(original.clone()).await?;
        Ok(original)
    }
    pub(crate) async fn validate_observation_source(
        &self,
        source: ObservationSource,
    ) -> Result<()> {
        match self
            .request(Command::ValidateObservationSource(source))
            .await?
        {
            Reply::Unit => Ok(()),
            _ => Err(StoreError::Unavailable),
        }
    }
    pub(crate) async fn validate_observation_ending(
        &self,
        source: ObservationSource,
        harness: Option<String>,
    ) -> Result<()> {
        match self
            .request(Command::ValidateObservationEnding { source, harness })
            .await?
        {
            Reply::Unit => Ok(()),
            _ => Err(StoreError::Unavailable),
        }
    }
    pub(crate) async fn opening_identity(&self) -> Result<OpeningIdentity> {
        match self.request(Command::OpeningIdentity).await? {
            Reply::OpeningIdentity(identity) => Ok(identity),
            _ => Err(StoreError::Unavailable),
        }
    }
    pub(crate) async fn cleanup_status(&self) -> CleanupStatus {
        let Some(original) = self.shared.opening.get() else {
            return CleanupStatus::Unavailable;
        };
        match self.request(Command::CleanupStatus(original.clone())).await {
            Ok(Reply::CleanupStatus(status)) => status,
            _ => CleanupStatus::Unavailable,
        }
    }
    pub(crate) async fn pending_deletions(
        &self,
        after: Option<DeletionCursor>,
        limit: usize,
    ) -> Result<DeletionPage> {
        match self
            .request(Command::PendingDeletions(after, limit))
            .await?
        {
            Reply::DeletionPage(page) => Ok(page),
            _ => Err(StoreError::Unavailable),
        }
    }
    pub(crate) async fn deletion_record(
        &self,
        id: String,
        created: String,
    ) -> Result<Option<DeletionRecord>> {
        match self.request(Command::DeletionRecord(id, created)).await? {
            Reply::DeletionRecord(record) => Ok(record),
            _ => Err(StoreError::Unavailable),
        }
    }
    pub(crate) async fn workflow_deletion_record(
        &self,
        original: &SqlDeletionIdentity,
    ) -> Result<DeletionRecord> {
        let opening = self.shared.opening.get().ok_or(StoreError::Unavailable)?;
        if !original.matches_scope(&opening.epoch, &self.workspace) {
            return Err(StoreError::Conflict);
        }
        let current = self
            .deletion_record(original.session_id().into(), original.created_at().into())
            .await?
            .ok_or(StoreError::Missing)?;
        if current.identity != *original {
            return Err(StoreError::Conflict);
        }
        Ok(current)
    }
    pub(crate) async fn record_workflow_cleanup(
        &self,
        original: SqlDeletionIdentity,
    ) -> Result<u8> {
        let opening = self.shared.opening.get().ok_or(StoreError::Unavailable)?;
        if !original.matches_scope(&opening.epoch, &self.workspace) {
            return Err(StoreError::Conflict);
        }
        match self
            .request(Command::RecordWorkflowCleanup(original))
            .await?
        {
            Reply::WorkflowProgress(progress) => Ok(progress),
            _ => Err(StoreError::Unavailable),
        }
    }
    pub(crate) async fn deletion_progress(
        &self,
        id: String,
        created: String,
        progress: u8,
    ) -> Result<()> {
        match self
            .request(Command::DeletionProgress {
                id,
                created,
                progress,
            })
            .await?
        {
            Reply::Unit => Ok(()),
            _ => Err(StoreError::Unavailable),
        }
    }
    /// Record every stage and complete, for tests about the job's lifetime.
    #[cfg(test)]
    pub(crate) async fn testing_finish_deletion(&self, id: String, created: String) -> Result<()> {
        let all = super::DELETE_PROGRESS_ALL_REQUIRED;
        self.deletion_progress(id.clone(), created.clone(), all)
            .await?;
        let record = self.deletion_record(id, created).await?;
        self.complete_delete(record.ok_or(StoreError::Missing)?.identity)
            .await
            .map(|_| ())
    }
    /// SQL half of final completion. Callers hold the session's cleanup owners.
    /// Returns the record of a managed worktree that is still on disk.
    pub(crate) async fn complete_delete(
        &self,
        original: SqlDeletionIdentity,
    ) -> Result<Option<crate::session_archive::ManagedWorktreeRecord>> {
        let opening = self.shared.opening.get().ok_or(StoreError::Unavailable)?;
        if !original.matches_scope(&opening.epoch, &self.workspace) {
            return Err(StoreError::Conflict);
        }
        match self.request(Command::CompleteDelete(original)).await? {
            Reply::PreservedWorktree(worktree) => Ok(worktree),
            _ => Err(StoreError::Unavailable),
        }
    }
    /// The worker accepts nothing more: closed on purpose, or gone.
    #[cfg(any(test, feature = "sqlite-activation"))]
    pub(crate) fn is_closed(&self) -> bool {
        self.finished.has_changed().is_err()
            || *self.finished.borrow()
            || self.shared.queue.lock().map_or(true, |queue| queue.closed)
    }
    /// For callers that others queue behind: a stalled disk must not hold them.
    /// An expired wait leaves the worker closing on its own.
    pub(crate) async fn close_briefly(&self) -> Result<()> {
        tokio::time::timeout(CLOSE_WAIT, self.close())
            .await
            .unwrap_or(Err(StoreError::Busy))
    }
    pub(crate) async fn close(&self) -> Result<()> {
        {
            let mut queue = self
                .shared
                .queue
                .lock()
                .map_err(|_| StoreError::Unavailable)?;
            queue.closed = true;
            self.shared.ready.notify_one();
        }
        let mut finished = self.finished.clone();
        while !*finished.borrow_and_update() {
            finished
                .changed()
                .await
                .map_err(|_| StoreError::Unavailable)?;
        }
        Ok(())
    }
}
const CLOSE_WAIT: Duration = Duration::from_secs(5);
impl Drop for SessionStore {
    fn drop(&mut self) {
        if let Ok(mut q) = self.shared.queue.lock() {
            q.closed = true;
            self.shared.ready.notify_one();
        }
    }
}
fn execute_command(_shared: &Shared, command: Command, db: &mut Database) -> Result<Reply> {
    #[cfg(test)]
    {
        if matches!(&command, Command::Live { .. }) {
            let live = _shared.before_live.lock().unwrap().take();
            if let Some((entered, release)) = live {
                let _ = entered.send(());
                let _ = release.recv();
            }
        }
        let read = {
            let mut gate = _shared.before_get.lock().unwrap();
            if let (
                Command::Get(id) | Command::OrganizationState(id),
                Some((expected, remaining, ..)),
            ) = (&command, gate.as_mut())
            {
                if id == expected {
                    *remaining -= 1;
                    if *remaining == 0 {
                        gate.take()
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            }
        };
        if let Some((_, _, entered, release)) = read {
            let _ = entered.send(());
            let _ = release.recv();
        }
        let gate = {
            let mut gate = _shared.after_claim.lock().unwrap();
            if matches!(&command, Command::Internal { id, .. } | Command::Organization { id, .. } | Command::BeginDelete(super::ManualDeleteRequest { id, .. }) | Command::ApplyOrganizationMutation(super::org_parity::OrganizationMutation { id, .. }) if gate.as_ref().is_some_and(|(expected, ..)| expected == id))
                || matches!(&command, Command::EffectiveOrganization { id, .. } if gate.as_ref().is_some_and(|(expected, ..)| *expected == format!("effective {id}")))
            {
                gate.take()
            } else {
                None
            }
        };
        if let Some((_, entered, release)) = gate {
            let _ = entered.send(());
            let _ = release.recv();
        }
    }
    command.run(db)
}
#[cfg(test)]
pub(crate) mod testing {
    use super::*;
    pub(crate) struct Pause {
        release: Option<std::sync::mpsc::Sender<()>>,
        _ticket: Ticket,
    }
    impl Drop for Pause {
        fn drop(&mut self) {
            if let Some(release) = self.release.take() {
                let _ = release.send(());
            }
        }
    }
    pub(crate) fn pause(store: &SessionStore) -> Pause {
        queue_pause(store)()
    }
    /// Queues a pause behind the work that is already there. The result waits for it.
    pub(crate) fn queue_pause(store: &SessionStore) -> impl FnOnce() -> Pause + Send {
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let ticket = store
            .submit(Command::Pause(entered_tx, release_rx))
            .unwrap();
        move || {
            entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            Pause {
                release: Some(release_tx),
                _ticket: ticket,
            }
        }
    }
    fn queue_debug_snapshot(store: &SessionStore, started: Instant) -> String {
        match store.shared.queue.lock() {
            Ok(q) => {
                let mutation_ids: Vec<String> = q
                    .mutations
                    .iter()
                    .map(|job| match &job.command {
                        Command::Internal { id, .. } => format!("Internal({id})"),
                        Command::Organization { id, .. } => format!("Organization({id})"),
                        Command::ApplyOrganizationMutation(mutation) => {
                            format!("Organization({})", mutation.id)
                        }
                        Command::BeginDelete(request) => format!("BeginDelete({})", request.id),
                        _ => "Other".into(),
                    })
                    .collect();
                format!(
                    "elapsed={:?} closed={} pending_mutations={} pending_reads={} mutations_len={} reads_len={} queued_mutations={mutation_ids:?} worker_finished={}",
                    started.elapsed(),
                    q.closed,
                    q.pending_mutations,
                    q.pending_reads,
                    q.mutations.len(),
                    q.reads.len(),
                    *store.finished.borrow(),
                )
            }
            Err(_) => format!(
                "elapsed={:?} queue=poisoned worker_finished={}",
                started.elapsed(),
                *store.finished.borrow(),
            ),
        }
    }
    pub(crate) async fn wait_for_internal(store: &SessionStore, id: &str) {
        let started = Instant::now();
        if tokio::time::timeout(Duration::from_secs(1), async {
            loop {
                let queued = store.shared.queue.lock().unwrap().mutations.iter()
                    .any(|job| matches!(&job.command, Command::Internal { id: queued, .. } if queued == id));
                if queued { return; }
                tokio::task::yield_now().await;
            }
        })
        .await
        .is_err()
        {
            panic!(
                "application mutation did not enter the worker queue ({})",
                queue_debug_snapshot(store, started),
            );
        }
    }
    pub(crate) async fn wait_for_organization(store: &SessionStore, id: &str) {
        let started = Instant::now();
        if tokio::time::timeout(Duration::from_secs(1), async {
            loop {
                let queued = store.shared.queue.lock().unwrap().mutations.iter().any(
                    |job| matches!(&job.command,Command::ApplyOrganizationMutation(crate::session_store::OrganizationMutation{id:queued,..}) | Command::BeginDelete(crate::session_store::ManualDeleteRequest{id:queued,..}) if queued==id),
                );
                if queued {
                    return;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .is_err()
        {
            panic!(
                "organization mutation for {id:?} did not enter the worker queue ({})",
                queue_debug_snapshot(store, started),
            );
        }
    }
    pub(crate) fn live_read_is_queued(store: &SessionStore, id: &str) -> bool {
        store
            .shared
            .queue
            .lock()
            .unwrap()
            .reads
            .iter()
            .any(|job| matches!(&job.command, Command::Live { ids, .. } if ids.len() == 1 && ids[0] == id))
    }

    pub(crate) async fn wait_for_get(store: &SessionStore, id: &str) {
        let started = Instant::now();
        if tokio::time::timeout(Duration::from_secs(1), async {
            loop {
                let queued = store
                    .shared
                    .queue
                    .lock()
                    .unwrap()
                    .reads
                    .iter()
                    .any(|job| matches!(&job.command, Command::Get(queued) if queued == id));
                if queued {
                    return;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .is_err()
        {
            panic!(
                "observer metadata read for {id:?} did not enter the worker queue ({})",
                queue_debug_snapshot(store, started),
            );
        }
    }
    pub(crate) struct ClaimPause {
        entered: Option<oneshot::Receiver<()>>,
        release: Option<std::sync::mpsc::Sender<()>>,
    }
    impl ClaimPause {
        pub(crate) fn started(&mut self) -> bool {
            matches!(self.entered.as_mut().unwrap().try_recv(), Ok(()))
        }
        pub(crate) async fn entered(&mut self) {
            // Generous: a loaded hosted Windows runner has missed 5 s. Waiting longer costs
            // nothing when the worker arrives at once.
            self.entered_within(Duration::from_secs(30)).await;
        }
        pub(crate) async fn entered_within(&mut self, wait: Duration) {
            tokio::time::timeout(wait, self.entered.take().unwrap())
                .await
                .unwrap_or_else(|_| {
                    panic!(
                        "SQL worker did not reach the test gate within {} seconds",
                        wait.as_secs()
                    )
                })
                .expect("SQL worker test gate closed before entry");
        }
    }
    impl Drop for ClaimPause {
        fn drop(&mut self) {
            if let Some(release) = self.release.take() {
                let _ = release.send(());
            }
        }
    }
    pub(crate) fn hold_next_live_read(store: &SessionStore) -> ClaimPause {
        let (entered, received) = oneshot::channel();
        let (release, waiting) = std::sync::mpsc::channel();
        *store.shared.before_live.lock().unwrap() = Some((entered, waiting));
        ClaimPause {
            entered: Some(received),
            release: Some(release),
        }
    }
    pub(crate) fn hold_nth_get(store: &SessionStore, id: &str, nth: usize) -> ClaimPause {
        assert!(nth > 0);
        let (entered_tx, entered_rx) = oneshot::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        *store.shared.before_get.lock().unwrap() = Some((id.into(), nth, entered_tx, release_rx));
        ClaimPause {
            entered: Some(entered_rx),
            release: Some(release_tx),
        }
    }
    pub(crate) fn hold_nth_organization_state(
        store: &SessionStore,
        id: &str,
        nth: usize,
    ) -> ClaimPause {
        hold_nth_get(store, id, nth)
    }
    pub(crate) fn hold_next_organization(store: &SessionStore, id: &str) -> ClaimPause {
        hold_next_internal(store, id)
    }
    pub(crate) fn hold_next_effective_organization(store: &SessionStore, id: &str) -> ClaimPause {
        hold_next_internal(store, &format!("effective {id}"))
    }
    pub(crate) fn hold_next_internal(store: &SessionStore, id: &str) -> ClaimPause {
        let (entered_tx, entered_rx) = oneshot::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        *store.shared.after_claim.lock().unwrap() = Some((id.into(), entered_tx, release_rx));
        ClaimPause {
            entered: Some(entered_rx),
            release: Some(release_tx),
        }
    }
}
fn run_worker(shared: &Shared, db: &mut Database) {
    let mut burst = 0;
    loop {
        let job = {
            let mut q = match shared.queue.lock() {
                Ok(q) => q,
                Err(_) => return,
            };
            while q.mutations.is_empty() && q.reads.is_empty() && !q.closed {
                q = match shared.ready.wait(q) {
                    Ok(q) => q,
                    Err(_) => return,
                };
            }
            if q.mutations.is_empty() && q.reads.is_empty() && q.closed {
                return;
            }
            if !q.mutations.is_empty() && (burst < 8 || q.reads.is_empty()) {
                burst += 1;
                q.mutations.pop_front()
            } else {
                burst = 0;
                q.reads.pop_front()
            }
        };
        let Some(job) = job else {
            continue;
        };
        let Job {
            command,
            mut permit,
            admitted,
            state,
            reply,
            execution,
            resources,
        } = job;
        // Hold the reservation through execution and unread result delivery.
        // A dropped receiver before execution proves that this job made no change.
        if !reply.is_closed() {
            #[cfg(test)]
            if let Command::CreateAtCutoff(_, entered, release) = &command {
                let _ = entered.send(());
                let _ = release.recv();
            }
            // Claim before the deadline check so a scheduler pause cannot
            // turn a stale age observation into a late execution admission.
            let granted = execution.map(|ready| {
                let deadline = admitted + Duration::from_secs(2);
                let remaining = deadline
                    .checked_duration_since(Instant::now())
                    .ok_or(StoreError::Expired)?;
                let (decision, received) = std::sync::mpsc::channel();
                let request = ExecutionRequest {
                    decision: Some(decision),
                    state: state.clone(),
                    deadline,
                };
                ready.send(request).map_err(|_| StoreError::Expired)?;
                let decision = match received.recv_timeout(remaining) {
                    Ok(decision) => decision,
                    // A successful grant claimed execution under application
                    // guards; a descheduled sender is no longer queued work.
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                        if state.load(Ordering::Acquire) == 1 =>
                    {
                        received.recv().map_err(|_| StoreError::Unavailable)?
                    }
                    Err(_) => return Err(StoreError::Expired),
                };
                match decision {
                    ExecutionDecision::Run if state.load(Ordering::Acquire) == 1 => Ok(()),
                    ExecutionDecision::Reject => Err(StoreError::Conflict),
                    _ => Err(StoreError::Expired),
                }
            });
            let result = if let Some(granted) = granted {
                granted.and_then(|()| {
                    permit.executing();
                    execute_command(shared, command, db)
                })
            } else if state
                .compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
                || {
                    #[cfg(test)]
                    if let Command::CreateAtDeadlineBoundary(_, entered, release) = &command {
                        let _ = entered.send(());
                        let _ = release.recv();
                    }
                    admitted.elapsed() >= Duration::from_secs(2)
                }
            {
                Err(StoreError::Expired)
            } else {
                permit.executing();
                execute_command(shared, command, db)
            };
            permit.executing(); // rejected/expired jobs also leave the pending set
            let _ = reply.send(Delivered {
                result,
                _permit: permit,
                resources,
            });
        }
    }
}
#[cfg(test)]
mod tests {
    use super::super::tests::document;
    use super::*;
    #[tokio::test]
    async fn unreached_test_gate_fails_promptly_and_leaves_worker_usable() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::initialize(dir.path().into(), "/workspace".into())
            .await
            .unwrap();
        let mut gate = testing::hold_next_internal(&store, "never-queued");
        let waiting =
            tokio::spawn(async move { gate.entered_within(Duration::from_secs(2)).await });
        let failure = tokio::time::timeout(Duration::from_secs(7), waiting)
            .await
            .expect("test gate waited indefinitely for an operation that was never queued")
            .expect_err("an unreached test gate must fail explicitly");
        assert!(failure.is_panic());
        let panic = failure.into_panic();
        let message = panic.downcast_ref::<String>().unwrap();
        assert!(message.contains("SQL worker did not reach the test gate within 2 seconds"));
        store
            .create(document("after-unreached-gate"))
            .await
            .unwrap();
        assert!(store
            .get("after-unreached-gate".into())
            .await
            .unwrap()
            .is_some());
        store.close().await.unwrap();
    }
    #[tokio::test]
    async fn wait_for_internal_reports_queue_and_worker_state_when_no_mutation_is_submitted() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(
            SessionStore::initialize(dir.path().into(), "/workspace".into())
                .await
                .unwrap(),
        );
        let paused = testing::pause(&store);
        let probe = store.clone();
        let waiting = tokio::spawn(async move {
            testing::wait_for_internal(&probe, "never-submitted").await;
        });
        let failure = tokio::time::timeout(Duration::from_secs(3), waiting)
            .await
            .expect("wait_for_internal did not time out promptly")
            .expect_err("wait_for_internal must panic when no internal mutation enters the queue");
        drop(paused);
        assert!(failure.is_panic());
        let panic = failure.into_panic();
        let message = panic.downcast_ref::<String>().unwrap();
        assert!(
            message.contains("application mutation did not enter the worker queue"),
            "unexpected panic message: {message}"
        );
        assert!(
            message.contains("elapsed=")
                && message.contains("closed=false")
                && message.contains("pending_mutations=0")
                && message.contains("mutations_len=0")
                && message.contains("worker_finished=false"),
            "missing queue/worker diagnostics: {message}"
        );
        store.close().await.unwrap();
    }
    fn pause(store: &SessionStore) -> (Ticket, std::sync::mpsc::Sender<()>) {
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let receiver = store
            .submit(Command::Pause(entered_tx, release_rx))
            .unwrap();
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        (receiver, release_tx)
    }
    #[tokio::test]
    async fn application_claim_does_not_start_sql_before_guards_are_released() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::initialize(dir.path().into(), "/workspace".into())
            .await
            .unwrap();
        store.create(document("after-release")).await.unwrap();
        let prepared = store
            .prepare_internal(
                "after-release".into(),
                "2026-01-01T00:00:00Z".into(),
                InternalMutation::UserTitle {
                    title: Some("after release".into()),
                },
            )
            .unwrap();
        let lane = prepared.lane().unwrap().lock_owned().await;
        let (ticket, ready) = prepared
            .enqueue(RuntimeWriteResources::new(lane, None))
            .unwrap();
        let mut started = testing::hold_next_internal(&store, "after-release");
        let claim = ready.await.unwrap().grant().unwrap();
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert!(
            !started.started(),
            "SQL started before the application released its guards"
        );
        claim.execute().unwrap();
        tokio::time::timeout(Duration::from_secs(2), started.entered())
            .await
            .unwrap();
        drop(started);
        assert!(ticket.finish().await.unwrap().outcome.document.is_some());
        store.close().await.unwrap();
    }
    #[tokio::test]
    async fn caller_cancellation_competes_with_grant_while_ticket_remains_owned() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::initialize(dir.path().into(), "/workspace".into())
            .await
            .unwrap();
        let prepared = store
            .prepare(Command::Create(document("caller-cancel")))
            .unwrap();
        let cancellation = MutationCancellation {
            state: prepared.ticket.state.clone(),
        };
        let (ready, request) = oneshot::channel();
        let ticket = prepared.enqueue(Some(ready)).unwrap();
        let request = request.await.unwrap();
        drop(cancellation);
        assert!(request.grant().is_err());
        assert!(matches!(receive(ticket).await, Err(StoreError::Expired)));
        assert!(store.get("caller-cancel".into()).await.unwrap().is_none());
        store.close().await.unwrap();
    }
    #[tokio::test]
    async fn a_job_awaiting_grant_still_consumes_its_pending_slot() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::initialize(dir.path().into(), "/workspace".into())
            .await
            .unwrap();
        let (ready, request) = oneshot::channel();
        let ticket = store
            .prepare(Command::Create(document("waiting-grant")))
            .unwrap()
            .enqueue(Some(ready))
            .unwrap();
        let request = request.await.unwrap();
        let mut prepared = Vec::new();
        for i in 0..31 {
            prepared.push(
                store
                    .prepare(Command::Create(document(&format!("reserved-{i}"))))
                    .unwrap(),
            );
        }
        assert!(matches!(
            store.prepare(Command::Create(document("one-too-many"))),
            Err(StoreError::QueueFull)
        ));
        drop(prepared);
        request.grant().unwrap().execute().unwrap();
        receive(ticket).await.unwrap();
        store.close().await.unwrap();
    }
    #[tokio::test]
    async fn prepared_writes_share_one_lane_per_session_for_the_same_worker() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::initialize(dir.path().into(), "/workspace".into())
            .await
            .unwrap();
        let first = store
            .prepare_internal(
                "same".into(),
                "created".into(),
                InternalMutation::UserTitle {
                    title: Some("one".into()),
                },
            )
            .unwrap();
        let second = store
            .prepare_internal(
                "same".into(),
                "created".into(),
                InternalMutation::UserTitle {
                    title: Some("two".into()),
                },
            )
            .unwrap();
        let other = store
            .prepare_internal(
                "other".into(),
                "created".into(),
                InternalMutation::UserTitle {
                    title: Some("other".into()),
                },
            )
            .unwrap();
        let held = first.lane().unwrap().lock_owned().await;
        assert!(second.lane().unwrap().try_lock_owned().is_err());
        assert!(other.lane().unwrap().try_lock_owned().is_ok());
        drop(held);
        assert!(second.lane().unwrap().try_lock_owned().is_ok());
        drop((first, second, other));
        store.close().await.unwrap();
    }
    #[tokio::test]
    async fn queued_cancellation_frees_admission_before_a_stalled_worker_resumes() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::initialize(dir.path().into(), "/workspace".into())
            .await
            .unwrap();
        let paused = testing::pause(&store);
        let mut tickets = Vec::new();
        for i in 0..32 {
            tickets.push(
                store
                    .submit(Command::Create(document(&format!("queued-{i}"))))
                    .unwrap(),
            );
        }
        assert!(matches!(
            store.submit(Command::Create(document("over-capacity"))),
            Err(StoreError::QueueFull)
        ));
        drop(tickets.pop());
        let replacement = store.submit(Command::Create(document("replacement")));
        let admitted = replacement.is_ok();
        drop(replacement);
        drop(tickets);
        drop(paused);
        assert!(
            admitted,
            "cancelled queued work retained admission behind the stalled worker"
        );
        assert!(store.get("queued-31".into()).await.unwrap().is_none());
        store.close().await.unwrap();
    }
    #[tokio::test]
    async fn prepared_jobs_reserve_queue_slots_and_release_them_when_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::initialize(dir.path().into(), "/workspace".into())
            .await
            .unwrap();
        let mut prepared = Vec::new();
        for i in 0..32 {
            prepared.push(
                store
                    .prepare(Command::Create(document(&format!("prepared-{i}"))))
                    .unwrap(),
            );
        }
        assert!(matches!(
            store.submit(Command::Create(document("over-capacity"))),
            Err(StoreError::QueueFull)
        ));
        assert!(store.get("prepared-0".into()).await.unwrap().is_none());
        drop(prepared);
        store.create(document("after-drop")).await.unwrap();
        store.close().await.unwrap();
    }
    #[tokio::test]
    async fn prepared_internal_results_consume_the_existing_total_byte_budget() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::initialize(dir.path().into(), "/workspace".into())
            .await
            .unwrap();
        let mut prepared = Vec::new();
        loop {
            let command = Command::Internal {
                id: "budget".into(),
                created: "created".into(),
                expected: None,
                proof: None,
                intent: Box::new(InternalMutation::UserTitle {
                    title: Some("title".into()),
                }),
            };
            match store.prepare(command) {
                Ok(job) => prepared.push(job),
                Err(StoreError::QueueFull) => break,
                Err(error) => panic!("{error:?}"),
            }
        }
        assert!(
            prepared.len() < 32,
            "result reservations must exhaust bytes before slots"
        );
        assert!(!prepared.is_empty());
        drop(prepared);
        store.create(document("budget-released")).await.unwrap();
        store.close().await.unwrap();
    }
    #[tokio::test]
    async fn prepared_deadline_includes_time_before_enqueue() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::initialize(dir.path().into(), "/workspace".into())
            .await
            .unwrap();
        let prepared = store
            .prepare(Command::Create(document("expired-before-queue")))
            .unwrap();
        tokio::time::sleep(Duration::from_millis(2050)).await;
        assert!(matches!(prepared.enqueue(None), Err(StoreError::Expired)));
        assert!(store
            .get("expired-before-queue".into())
            .await
            .unwrap()
            .is_none());
        store.close().await.unwrap();
    }
    #[tokio::test]
    async fn denied_execution_grant_never_changes_the_record() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::initialize(dir.path().into(), "/workspace".into())
            .await
            .unwrap();
        let prepared = store.prepare(Command::Create(document("denied"))).unwrap();
        let (ready, request) = oneshot::channel();
        let ticket = prepared.enqueue(Some(ready)).unwrap();
        drop(request.await.unwrap());
        assert!(matches!(receive(ticket).await, Err(StoreError::Conflict)));
        assert!(store.get("denied".into()).await.unwrap().is_none());
        store.close().await.unwrap();
    }
    #[tokio::test]
    async fn cancellation_can_win_the_same_claim_as_execution_grant() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::initialize(dir.path().into(), "/workspace".into())
            .await
            .unwrap();
        let prepared = store
            .prepare(Command::Create(document("cancel-before-grant")))
            .unwrap();
        let (ready, request) = oneshot::channel();
        let ticket = prepared.enqueue(Some(ready)).unwrap();
        let request = request.await.unwrap();
        drop(ticket);
        assert!(request.grant().is_err());
        assert!(store
            .get("cancel-before-grant".into())
            .await
            .unwrap()
            .is_none());
        store.close().await.unwrap();
    }
    #[tokio::test]
    async fn granted_execution_is_not_reported_as_queued_expiry() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::initialize(dir.path().into(), "/workspace".into())
            .await
            .unwrap();
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let prepared = store
            .prepare(Command::CreatePaused(
                document("granted"),
                entered_tx,
                release_rx,
            ))
            .unwrap();
        let (ready, request) = oneshot::channel();
        let ticket = prepared.enqueue(Some(ready)).unwrap();
        request.await.unwrap().grant().unwrap().execute().unwrap();
        entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let receipt = tokio::spawn(receive(ticket));
        tokio::time::sleep(Duration::from_millis(2050)).await;
        assert!(
            !receipt.is_finished(),
            "an executing grant must retain the real result"
        );
        release_tx.send(()).unwrap();
        assert!(matches!(receipt.await.unwrap(), Ok(Reply::Unit)));
        assert!(store.get("granted".into()).await.unwrap().is_some());
        store.close().await.unwrap();
    }
    #[tokio::test]
    async fn late_application_grant_cannot_execute_an_expired_preparation() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::initialize(dir.path().into(), "/workspace".into())
            .await
            .unwrap();
        let prepared = store
            .prepare(Command::Create(document("late-grant")))
            .unwrap();
        let (ready, request) = oneshot::channel();
        let ticket = prepared.enqueue(Some(ready)).unwrap();
        let request = request.await.unwrap();
        tokio::time::sleep(Duration::from_millis(2050)).await;
        assert!(request.grant().is_err());
        assert!(matches!(receive(ticket).await, Err(StoreError::Expired)));
        assert!(store.get("late-grant".into()).await.unwrap().is_none());
        store.close().await.unwrap();
    }
    #[tokio::test]
    async fn close_rejects_unqueued_preparations_without_late_writes() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::initialize(dir.path().into(), "/workspace".into())
            .await
            .unwrap();
        let prepared = store
            .prepare(Command::Create(document("closed-before-enqueue")))
            .unwrap();
        store.close().await.unwrap();
        assert!(matches!(
            prepared.enqueue(None),
            Err(StoreError::Unavailable)
        ));
        let reopened = SessionStore::open(dir.path().into(), "/workspace".into())
            .await
            .unwrap();
        assert!(reopened
            .get("closed-before-enqueue".into())
            .await
            .unwrap()
            .is_none());
        reopened.close().await.unwrap();
    }
    #[tokio::test]
    async fn executing_worker_retains_lane_and_lease_after_its_result_owner_is_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::initialize(dir.path().into(), "/workspace".into())
            .await
            .unwrap();
        store.create(document("retained")).await.unwrap();
        let prepared = store
            .prepare_internal(
                "retained".into(),
                "2026-01-01T00:00:00Z".into(),
                InternalMutation::UserTitle {
                    title: Some("retained title".into()),
                },
            )
            .unwrap();
        let lane = prepared.lane().unwrap();
        let held = lane.clone().lock_owned().await;
        let lease =
            Arc::new(crate::workspace_runtime::WorkspaceLease::acquire(dir.path()).unwrap());
        let resources = RuntimeWriteResources::new(held, Some(lease));
        let mut claimed = testing::hold_next_internal(&store, "retained");
        let (ticket, ready) = prepared.enqueue(resources).unwrap();
        ready.await.unwrap().grant().unwrap().execute().unwrap();
        tokio::time::timeout(Duration::from_secs(2), claimed.entered())
            .await
            .unwrap();
        drop(ticket);
        assert!(lane.clone().try_lock_owned().is_err());
        assert!(crate::workspace_runtime::WorkspaceLease::acquire(dir.path()).is_err());
        drop(claimed);
        assert_eq!(
            store.get("retained".into()).await.unwrap().unwrap()["label"],
            "retained title"
        );
        assert!(lane.try_lock_owned().is_ok());
        assert!(crate::workspace_runtime::WorkspaceLease::acquire(dir.path()).is_ok());
        store.close().await.unwrap();
    }
    #[tokio::test]
    async fn admission_rejects_overload_without_waiting_for_stalled_storage() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::initialize(dir.path().into(), "/workspace".into())
            .await
            .unwrap();
        let (paused, release) = pause(&store);
        let mut tickets = Vec::new();
        for i in 0..32 {
            tickets.push(
                store
                    .submit(Command::Create(document(&format!("queued-{i}"))))
                    .unwrap(),
            );
        }
        assert!(matches!(
            store.submit(Command::Create(document("excess"))),
            Err(StoreError::QueueFull)
        ));
        for _ in 0..8 {
            tickets.push(store.submit(Command::Get("missing".into())).unwrap());
        }
        assert!(matches!(
            store.submit(Command::Get("excess".into())),
            Err(StoreError::QueueFull)
        ));
        drop(tickets);
        release.send(()).unwrap();
        receive(paused).await.unwrap();
        store.close().await.unwrap();
        let reopened = SessionStore::open(dir.path().into(), "/workspace".into())
            .await
            .unwrap();
        assert!(reopened.get("queued-0".into()).await.unwrap().is_none());
    }
    #[tokio::test]
    async fn byte_admission_and_intent_bounds_apply_before_storage_execution() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::initialize(dir.path().into(), "/workspace".into())
            .await
            .unwrap();
        let (paused, release) = pause(&store);
        let mut tickets = Vec::new();
        let mut huge = document("huge");
        huge["extra"] = serde_json::json!("x".repeat(MAX_RECORD));
        assert!(matches!(
            store.submit(Command::Create(huge)),
            Err(StoreError::TooLarge)
        ));
        let mut accepted = 0;
        for i in 0..32 {
            let mut value = document(&format!("large-{i}"));
            value["extra"] = serde_json::json!("x".repeat(MAX_RECORD - 5000));
            match store.submit(Command::Patch {
                id: format!("large-{i}"),
                envelope: value,
            }) {
                Ok(ticket) => {
                    tickets.push(ticket);
                    accepted += 1;
                }
                Err(StoreError::QueueFull) => break,
                Err(e) => panic!("{e:?}"),
            }
        }
        assert!(
            accepted > 0 && accepted < 32,
            "request plus possible result memory must fit 32 MiB"
        );
        drop(tickets);
        release.send(()).unwrap();
        receive(paused).await.unwrap();
        store.close().await.unwrap();
    }
    #[tokio::test]
    async fn queue_expiry_and_cancellation_before_execution_make_no_durable_change() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::initialize(dir.path().into(), "/workspace".into())
            .await
            .unwrap();
        let (paused, release) = pause(&store);
        let cancelled = store
            .submit(Command::Create(document("cancelled")))
            .unwrap();
        drop(cancelled);
        let expired = store.submit(Command::Create(document("expired"))).unwrap();
        tokio::time::sleep(Duration::from_millis(2100)).await;
        release.send(()).unwrap();
        receive(paused).await.unwrap();
        assert!(matches!(receive(expired).await, Err(StoreError::Expired)));
        assert!(store.get("cancelled".into()).await.unwrap().is_none());
        assert!(store.get("expired".into()).await.unwrap().is_none());
    }
    #[tokio::test]
    async fn cancellation_after_execution_begins_does_not_claim_rollback() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::initialize(dir.path().into(), "/workspace".into())
            .await
            .unwrap();
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let ticket = store
            .submit(Command::CreatePaused(
                document("committed"),
                entered_tx,
                release_rx,
            ))
            .unwrap();
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        drop(ticket);
        release_tx.send(()).unwrap();
        store.close().await.unwrap();
        let reopened = SessionStore::open(dir.path().into(), "/workspace".into())
            .await
            .unwrap();
        assert_eq!(
            reopened.get("committed".into()).await.unwrap().unwrap()["metadataRevision"],
            "1"
        );
    }
    #[tokio::test]
    async fn queued_read_runs_after_eight_fifo_mutations() {
        // On a slow disk eight saves can take the whole time a queued read has.
        for _ in 0..5 {
            if read_ran_after_eight_mutations().await {
                return;
            }
        }
        panic!("this disk is too slow for eight saves in two seconds");
    }
    /// False when the queued read expired.
    async fn read_ran_after_eight_mutations() -> bool {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::initialize(dir.path().into(), "/workspace".into())
            .await
            .unwrap();
        let (paused, release) = pause(&store);
        let mut tickets = Vec::new();
        let ids: Vec<_> = (0..10).map(|i| format!("id-{i}")).collect();
        for id in &ids {
            tickets.push(store.submit(Command::Create(document(id))).unwrap());
        }
        let read = store.submit(Command::Exists(ids)).unwrap();
        release.send(()).unwrap();
        receive(paused).await.unwrap();
        match receive(read).await {
            Err(StoreError::Expired) => return false,
            Ok(Reply::Ids(found)) => {
                assert_eq!(found, (0..8).map(|i| format!("id-{i}")).collect::<Vec<_>>())
            }
            other => panic!("{other:?}"),
        };
        for ticket in tickets {
            match receive(ticket).await {
                Err(StoreError::Expired) => return false,
                result => result.unwrap(),
            };
        }
        true
    }
    #[tokio::test]
    async fn queued_deadline_returns_while_worker_is_still_stalled() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::initialize(dir.path().into(), "/workspace".into())
            .await
            .unwrap();
        let (paused, release) = pause(&store);
        let queued = store.submit(Command::Create(document("expired"))).unwrap();
        let result = tokio::time::timeout(Duration::from_millis(2500), receive(queued)).await;
        release.send(()).unwrap();
        receive(paused).await.unwrap();
        assert!(matches!(result, Ok(Err(StoreError::Expired))), "{result:?}");
        assert!(store.get("expired".into()).await.unwrap().is_none());
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn actual_pty_input_and_output_continue_during_storage_stall() {
        use std::io::{Read, Write};
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::initialize(dir.path().into(), "/workspace".into())
            .await
            .unwrap();
        let (paused, release) = pause(&store);
        let pair = portable_pty::native_pty_system()
            .openpty(portable_pty::PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            })
            .unwrap();
        #[cfg(unix)]
        let mut command = portable_pty::CommandBuilder::new("/bin/cat");
        #[cfg(windows)]
        let command = portable_pty::CommandBuilder::new("cmd.exe");
        command.cwd(dir.path());
        let mut child = pair.slave.spawn_command(command).unwrap();
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader().unwrap();
        let mut writer = pair.master.take_writer().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let reader_thread = std::thread::spawn(move || {
            let mut buf = [0; 4096];
            let mut captured = Vec::new();
            let result = loop {
                match reader.read(&mut buf) {
                    Ok(0) => break Ok(captured),
                    Ok(n) => {
                        captured.extend_from_slice(&buf[..n]);
                        if captured.windows(17).any(|s| s == b"independent-input")
                            || captured.len() > 16384
                        {
                            break Ok(captured);
                        }
                    }
                    Err(e) => break Err(e),
                }
            };
            let _ = tx.send(result);
        });
        writer.write_all(b"independent-input\n").unwrap();
        writer.flush().unwrap();
        let observed = rx.recv_timeout(Duration::from_secs(2));
        let _ = child.kill();
        let _ = child.wait();
        drop(writer);
        drop(pair.master);
        reader_thread.join().unwrap();
        release.send(()).unwrap();
        receive(paused).await.unwrap();
        let bytes = observed.unwrap().unwrap();
        assert!(bytes.windows(17).any(|s| s == b"independent-input"));
    }
    #[tokio::test]
    async fn malformed_creation_returns_error_without_killing_the_storage_worker() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::initialize(dir.path().into(), "/workspace".into())
            .await
            .unwrap();
        assert!(store
            .create(serde_json::json!(["not an object"]))
            .await
            .is_err());
        store.create(document("valid-after-error")).await.unwrap();
        assert!(store
            .get("valid-after-error".into())
            .await
            .unwrap()
            .is_some());
    }
    #[tokio::test]
    async fn cancelled_startup_after_ready_closes_the_unowned_worker() {
        let dir = tempfile::tempdir().unwrap();
        let mut startup =
            SessionStore::launch(dir.path().into(), "/workspace".into(), true).unwrap();
        (&mut startup.ready).await.unwrap().unwrap();
        let mut finished = startup.finished.clone();
        // This is the suspension window after the ready send succeeds but before
        // start transfers ownership into a returned SessionStore.
        drop(startup);
        let closed = tokio::time::timeout(Duration::from_secs(1), async {
            while !*finished.borrow_and_update() {
                finished.changed().await.unwrap();
            }
        })
        .await;
        assert!(
            closed.is_ok(),
            "cancelled startup left an unowned connection/worker alive"
        );
    }
    #[tokio::test]
    async fn cancellation_between_liveness_check_and_execution_claim_cannot_commit() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::initialize(dir.path().into(), "/workspace".into())
            .await
            .unwrap();
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let ticket = store
            .submit(Command::CreateAtCutoff(
                document("cancelled-at-cutoff"),
                entered_tx,
                release_rx,
            ))
            .unwrap();
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        drop(ticket);
        release_tx.send(()).unwrap();
        store.close().await.unwrap();
        let reopened = SessionStore::open(dir.path().into(), "/workspace".into())
            .await
            .unwrap();
        assert!(reopened
            .get("cancelled-at-cutoff".into())
            .await
            .unwrap()
            .is_none());
    }
    #[tokio::test]
    async fn live_result_retains_its_admission_reservation() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::initialize(dir.path().into(), "/workspace".into())
            .await
            .unwrap();
        let command = Command::Live {
            ids: vec![],
            response_bound: live_response_byte_bound(0),
        };
        let budget = command.size().unwrap() + command.result_bound();
        let response = store
            .encode_live(vec![], 0, |rows, generation| {
                assert!(rows.is_empty());
                assert_eq!(generation, 0);
                assert_eq!(store.shared.queue.lock().unwrap().bytes, budget);
                Ok(b"[]".to_vec())
            })
            .await
            .unwrap();
        let body = axum::body::Bytes::from_owner(response);
        let remaining = body.clone();
        drop(body);
        assert_eq!(store.shared.queue.lock().unwrap().bytes, budget);
        assert_eq!(remaining.as_ref(), b"[]");
        drop(remaining);
        assert_eq!(store.shared.queue.lock().unwrap().bytes, 0);

        let response = store
            .encode_live(vec![], 0, |_, _| Ok(b"[]".to_vec()))
            .await
            .unwrap();
        let (text, reservation) = response.into_text().unwrap();
        assert_eq!(text, "[]");
        assert_eq!(store.shared.queue.lock().unwrap().bytes, budget);
        drop((text, reservation));
        assert_eq!(store.shared.queue.lock().unwrap().bytes, 0);

        assert!(matches!(
            store
                .encode_live(vec![], 0, |_, _| Err(StoreError::Conflict))
                .await,
            Err(StoreError::Conflict)
        ));
        assert_eq!(store.shared.queue.lock().unwrap().bytes, 0);
        store.close().await.unwrap();
    }

    #[test]
    fn retention_reservation_covers_the_largest_page() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Database::create(&dir.path().join("v1.sqlite"), "/workspace").unwrap();
        for i in 0..100 {
            let id = format!("{}-{i:03}", "x".repeat(252));
            db.insert(super::super::tests::closed_document(&id))
                .unwrap();
        }
        let query = RetentionQuery {
            stage: crate::session_store::RetentionStage::Archive,
            before: i64::MAX,
            after: None,
            limit: 100,
        };
        let rows = db.retention(&query).unwrap();
        assert_eq!(rows.len(), 100);
        let encoded = serde_json::to_vec(&rows).unwrap().len();
        assert!(
            Command::Retention(query).result_bound() >= encoded,
            "reservation undercounts {encoded} encoded result bytes"
        );
    }
    #[tokio::test]
    async fn worker_cannot_claim_an_expired_mutation_when_caller_timer_is_unpolled() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::initialize(dir.path().into(), "/workspace".into())
            .await
            .unwrap();
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let mut ticket = store
            .submit(Command::CreateAtDeadlineBoundary(
                document("expired-at-claim"),
                entered_tx,
                release_rx,
            ))
            .unwrap();
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        tokio::time::sleep(Duration::from_millis(2100)).await;
        release_tx.send(()).unwrap();
        // Poll only delivery: do not run receive()'s timeout task, so the worker
        // itself must enforce expiry after a pause between its two predicates.
        let delivered = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                match ticket.receiver.try_recv() {
                    Ok(value) => break value,
                    Err(oneshot::error::TryRecvError::Empty) => tokio::task::yield_now().await,
                    Err(e) => panic!("{e:?}"),
                }
            }
        })
        .await
        .unwrap();
        assert!(matches!(delivered.result, Err(StoreError::Expired)));
        drop(delivered);
        assert!(store
            .get("expired-at-claim".into())
            .await
            .unwrap()
            .is_none());
    }
    #[tokio::test]
    async fn worker_commits_before_acknowledgement_and_reopens_without_json_mirror() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::initialize(dir.path().into(), "/workspace".into())
            .await
            .unwrap();
        store.create(document("one")).await.unwrap();
        assert_eq!(
            store.get("one".into()).await.unwrap().unwrap()["metadataRevision"],
            "1"
        );
        drop(store);
        // Opening the same persisted row verifies durability independently of an in-memory cache.
        let reopened = SessionStore::open(dir.path().into(), "/workspace".into())
            .await
            .unwrap();
        assert_eq!(
            reopened.get("one".into()).await.unwrap().unwrap()["id"],
            "one"
        );
        assert!(!dir.path().join("sessions").exists());
    }
    #[tokio::test]
    async fn recovery_commands_use_read_admission_and_reserve_complete_results() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::initialize(dir.path().into(), "/workspace".into())
            .await
            .unwrap();
        let mut held = Vec::new();
        let mut bytes = 0;
        for n in 0..8 {
            let command = if n % 2 == 0 {
                Command::PendingDeletions(None, 100)
            } else {
                Command::DeletionRecord("pending".into(), "created".into())
            };
            assert!(command.is_read());
            assert_eq!(
                command.result_bound(),
                if n % 2 == 0 {
                    256 * 1024
                } else {
                    MAX_RECORD + 4096
                }
            );
            bytes += command.size().unwrap() + command.result_bound();
            held.push(store.prepare(command).unwrap());
        }
        assert_eq!(store.shared.queue.lock().unwrap().bytes, bytes);
        assert!(matches!(
            store.prepare(Command::PendingDeletions(None, 100)),
            Err(StoreError::QueueFull)
        ));
        assert!(matches!(
            store.prepare(Command::DeletionRecord("pending".into(), "created".into())),
            Err(StoreError::QueueFull)
        ));
        drop(
            store
                .prepare(Command::Create(document("independent-mutation")))
                .unwrap(),
        );
        drop(held);
        assert_eq!(store.shared.queue.lock().unwrap().bytes, 0);
        assert!(store
            .pending_deletions(None, 100)
            .await
            .unwrap()
            .jobs
            .is_empty());
        store.close().await.unwrap();
    }
    #[tokio::test]
    async fn assessment_commands_keep_read_budget_result_reservation_and_queued_deadline() {
        use crate::taskmaster::assessment_sources::tests::original;
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::initialize(dir.path().into(), "/workspace".into())
            .await
            .unwrap();
        let epoch = store.opening_identity().await.unwrap().epoch;
        let make = || original(&epoch, "/workspace", &[]);
        let packet = make().into_sources();
        let mut held = Vec::new();
        let mut bytes = 0;
        for n in 0..8 {
            let command = if n % 2 == 0 {
                Command::CaptureAssessmentSources(make())
            } else {
                Command::ValidateAssessmentSources {
                    sources: packet.clone(),
                    assessment_id: packet.assessment_id().into(),
                    input_digest: packet.input_digest().into(),
                }
            };
            assert!(command.is_read());
            assert_eq!(
                command.result_bound(),
                if n % 2 == 0 { MAX_SOURCE_BYTES } else { 0 }
            );
            bytes += command.size().unwrap() + command.result_bound();
            held.push(store.prepare(command).unwrap());
        }
        assert_eq!(store.shared.queue.lock().unwrap().bytes, bytes);
        assert!(matches!(
            store.prepare(Command::CaptureAssessmentSources(make())),
            Err(StoreError::QueueFull)
        ));
        assert!(matches!(
            store.prepare(Command::ValidateAssessmentSources {
                sources: packet.clone(),
                assessment_id: "wrong".into(),
                input_digest: packet.input_digest().into()
            }),
            Err(StoreError::Conflict)
        ));
        drop(
            store
                .prepare(Command::Create(document("independent")))
                .unwrap(),
        );
        drop(held);
        assert_eq!(store.shared.queue.lock().unwrap().bytes, 0);
        let paused = testing::pause(&store);
        let queued = store
            .submit(Command::CaptureAssessmentSources(make()))
            .unwrap();
        assert!(matches!(receive(queued).await, Err(StoreError::Expired)));
        // Only the pause owns a read slot after expiry, even before execution resumes.
        assert_eq!(store.shared.queue.lock().unwrap().bytes, 0);
        drop(paused);
        assert_eq!(
            store.capture_assessment_sources(make()).await.unwrap(),
            packet
        );
        store.close().await.unwrap();
        assert!(matches!(
            store.capture_assessment_sources(make()).await,
            Err(StoreError::Unavailable)
        ));
    }
    #[tokio::test]
    async fn assessment_source_busy_and_corrupt_failures_do_not_change_saved_data() {
        use crate::taskmaster::assessment_sources::tests::original;
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::initialize(dir.path().into(), "/workspace".into())
            .await
            .unwrap();
        let epoch = store.opening_identity().await.unwrap().epoch;
        let make = || original(&epoch, "/workspace", &[]);
        let packet = make().into_sources();
        let before = serde_json::to_vec(&packet).unwrap();
        let path = dir.path().join("session-store/v1.sqlite");
        let other = Connection::open(&path).unwrap();
        other.execute_batch("BEGIN EXCLUSIVE").unwrap();
        assert!(matches!(
            store.capture_assessment_sources(make()).await,
            Err(StoreError::Busy)
        ));
        assert!(matches!(
            store
                .validate_assessment_sources(
                    packet.clone(),
                    packet.assessment_id().into(),
                    packet.input_digest().into()
                )
                .await,
            Err(StoreError::Busy)
        ));
        other.execute_batch("ROLLBACK").unwrap();
        drop(other);
        assert_eq!(
            store.capture_assessment_sources(make()).await.unwrap(),
            packet
        );
        store.close().await.unwrap();
        std::fs::write(&path, b"not sqlite").unwrap();
        assert!(matches!(
            SessionStore::open(dir.path().into(), "/workspace".into()).await,
            Err(StoreError::Corrupt)
        ));
        assert_eq!(serde_json::to_vec(&packet).unwrap(), before);
        assert!(!dir.path().join("recommendations").exists());
    }
    #[tokio::test]
    async fn observation_commands_use_bounded_read_slots_and_retire_on_queue_expiry() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::initialize(dir.path().into(), "/workspace".into())
            .await
            .unwrap();
        store
            .create(super::super::tests::closed_document("s"))
            .await
            .unwrap();
        let source = store
            .capture_observation_source("s".into(), "2026-01-01T00:00:00Z".into())
            .await
            .unwrap();
        let mut held = Vec::new();
        for _ in 0..8 {
            held.push(
                store
                    .prepare(Command::ValidateObservationSource(source.clone()))
                    .unwrap(),
            );
        }
        assert!(matches!(
            store.prepare(Command::ValidateObservationSource(source.clone())),
            Err(StoreError::QueueFull)
        ));
        assert!(matches!(
            store.prepare(Command::ValidateObservationOpening(
                store.shared.opening.get().unwrap().clone()
            )),
            Err(StoreError::QueueFull)
        ));
        assert!(matches!(
            store
                .capture_observation_source("bad/id".into(), "created".into())
                .await,
            Err(StoreError::Invalid(_))
        ));
        assert!(store
            .prepare(Command::Create(document("independent")))
            .is_ok());
        drop(held);
        let paused = testing::pause(&store);
        let queued = store
            .submit(Command::ValidateObservationSource(source.clone()))
            .unwrap();
        assert!(matches!(receive(queued).await, Err(StoreError::Expired)));
        assert_eq!(store.shared.queue.lock().unwrap().bytes, 0);
        drop(paused);
        store.validate_observation_source(source).await.unwrap();
        store.close().await.unwrap();
    }

    #[tokio::test]
    async fn worktree_transfer_worker_commands_honor_execution_grant_and_finish_lifecycle() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::initialize(dir.path().into(), "/workspace".into())
            .await
            .unwrap();
        let wt = crate::session_archive::ManagedWorktreeRecord {
            root: "/wt/worker".into(),
            common_dir: "/repo/.git".into(),
            branch: "feat/worker".into(),
            base_ref: "main".into(),
            cleanup_status: crate::session_archive::ManagedWorktreeCleanupStatus::Active,
            cleanup_note: None,
            hook_note: None,
            managed_hook_files: vec![],
        };
        store
            .create_with_worktree(super::super::tests::closed_document("pred"), wt.clone())
            .await
            .unwrap();

        assert!(store
            .has_competing_managed_worktree("other", std::path::Path::new("/wt/worker"))
            .await
            .unwrap());
        assert!(!store
            .has_competing_managed_worktree("pred", std::path::Path::new("/wt/worker"))
            .await
            .unwrap());

        let admission = super::org_parity::SqlWorktreeTransferAdmission {
            predecessor_id: "pred".into(),
            predecessor_created_at: "2026-01-01T00:00:00Z".into(),
            expected_predecessor_organization_revision: 1,
            expected_predecessor_managed_worktree: Some(wt.clone()),
            canonical_root: "/wt/worker".into(),
            successor_document: document("succ"),
            successor_managed_worktree: Some(wt.clone()),
            fenced_at: "2026-01-02T00:00:00Z".into(),
        };

        // Dropping ExecutionRequest rejects without writing successor or transfer_fences.
        let lane = store.session_lane("pred").unwrap().lock_owned().await;
        let to_lane = store.session_lane("succ").unwrap().lock_owned().await;
        let resources = RuntimeWriteResources::new(lane, None).with_secondary_lane(to_lane);
        let prepared = store.prepare_worktree_transfer(admission.clone()).unwrap();
        let (ticket, ready) = prepared.enqueue(resources).unwrap();
        let request = ready.await.unwrap();
        drop(request);
        assert!(matches!(ticket.finish().await, Err(StoreError::Conflict)));
        assert!(store.get("succ".into()).await.unwrap().is_none());

        // Granting ExecutionRequest commits atomically.
        let lane = store.session_lane("pred").unwrap().lock_owned().await;
        let to_lane = store.session_lane("succ").unwrap().lock_owned().await;
        let resources = RuntimeWriteResources::new(lane, None).with_secondary_lane(to_lane);
        let prepared = store.prepare_worktree_transfer(admission).unwrap();
        let (ticket, ready) = prepared.enqueue(resources).unwrap();
        let request = ready.await.unwrap();
        request.grant().unwrap().execute().unwrap();
        ticket.finish().await.unwrap();

        assert!(store.get("succ".into()).await.unwrap().is_some());
        assert!(matches!(
            store.finish_worktree_transfer("pred").await,
            Err(StoreError::Conflict)
        ));
        store.finish_worktree_transfer("succ").await.unwrap();

        let pred_view = match store
            .effective_organization("pred".into(), "2026-01-01T00:00:00Z".into(), false)
            .await
            .unwrap()
        {
            super::org_parity::EffectiveOrganizationLookup::Known(v) => v,
            _ => panic!("pred missing"),
        };
        assert!(pred_view.transfer_blocked);
        let succ_view = match store
            .effective_organization("succ".into(), "2026-01-01T00:00:00Z".into(), true)
            .await
            .unwrap()
        {
            super::org_parity::EffectiveOrganizationLookup::Known(v) => v,
            _ => panic!("succ missing"),
        };
        assert!(!succ_view.transfer_blocked);
        store.close().await.unwrap();
    }
}
