//! One in-memory observer per open workspace. Only the response owns a lease.
use super::{
    completion::{
        CompletionPacket, CompletionReviewOutcome, CompletionVerificationResult, PacketAttribution,
    },
    Recommendation, RecommendationStatus, RecommendationType,
};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, Weak},
    time::Duration,
};
use tokio::sync::watch;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Counts {
    pub(crate) completed: u32,
    passed: u32,
    failed: u32,
    not_run: u32,
    pub(crate) missing: u32,
    reviewed: u32,
    findings: u32,
}

#[derive(Clone, Default)]
pub(crate) struct Hub(Arc<Mutex<Option<Run>>>);
pub(crate) type Ticket = Arc<()>;

struct Run {
    ticket: Ticket,
    pending: HashMap<String, Observation>,
    counts: watch::Sender<Counts>,
}

#[derive(Default)]
struct Observation {
    revision: u64,
    fingerprint: String,
    target: Option<String>,
    reviewed: bool,
    findings: bool,
}

fn usable(packet: &CompletionPacket) -> bool {
    packet.subject.attribution == PacketAttribution::Unambiguous
        && packet.missing_evidence.is_empty()
        && packet.conflicting_evidence.is_empty()
}

impl Observation {
    fn matches(&self, item: &Recommendation) -> bool {
        match &item.completion_packet {
            None => self.revision == 0,
            Some(packet) => {
                packet.revision == self.revision && packet.evidence_fingerprint == self.fingerprint
            }
        }
    }
}

impl Hub {
    pub(crate) fn start(&self) -> Option<Lease> {
        let mut slot = self.0.lock().ok()?;
        if slot.is_some() {
            return None;
        }
        let ticket = Arc::new(());
        let (counts, updates) = watch::channel(Counts::default());
        *slot = Some(Run {
            ticket: ticket.clone(),
            pending: HashMap::new(),
            counts,
        });
        Some(Lease {
            hub: Arc::downgrade(&self.0),
            ticket,
            updates,
        })
    }

    pub(crate) fn ticket(&self) -> Option<Ticket> {
        Some(self.0.lock().ok()?.as_ref()?.ticket.clone())
    }

    fn observe(&self, item: &Recommendation, update: impl FnOnce(&mut Run)) {
        if item.recommendation_type != RecommendationType::ImproveWorkflow {
            return;
        }
        let Ok(mut slot) = self.0.lock() else { return };
        if let Some(run) = slot.as_mut() {
            update(run);
            // End the stream instead of silently sampling a subset of active work.
            if run.pending.len() > 256 {
                *slot = None;
            }
        }
    }

    pub(crate) fn report(&self, item: &Recommendation) {
        let Some(packet) = &item.completion_packet else {
            return;
        };
        self.observe(item, |run| {
            let mut observed = run.pending.remove(&item.id).unwrap_or_default();
            // Never import lineage from before this run.
            if packet.revision != observed.revision + 1 {
                return;
            }
            observed.target = None;
            observed.revision = packet.revision;
            observed
                .fingerprint
                .clone_from(&packet.evidence_fingerprint);
            if let Some(review) = packet.review.as_ref().filter(|r| {
                usable(packet) && r.independent && r.reviewer_session_id != packet.source_session_id
            }) {
                observed.reviewed = true;
                observed.findings |= review.outcome == CompletionReviewOutcome::Findings;
            }
            run.pending.insert(item.id.clone(), observed);
        });
    }

    pub(crate) fn accept(&self, ticket: Option<&Ticket>, item: &Recommendation) {
        self.observe(item, |run| {
            if !ticket.is_some_and(|t| Arc::ptr_eq(t, &run.ticket))
                || item.status != RecommendationStatus::Accepted
            {
                return;
            }
            let mut observed = run.pending.remove(&item.id).unwrap_or_default();
            if observed.matches(item) {
                observed.target.clone_from(&item.target_session_id);
                run.pending.insert(item.id.clone(), observed);
            }
        });
    }

    pub(crate) fn complete(&self, item: &Recommendation) {
        self.observe(item, |run| {
            let Some(observed) = run.pending.remove(&item.id) else {
                return;
            };
            if observed.target.is_none()
                || observed.target != item.target_session_id
                || !observed.matches(item)
            {
                return;
            }
            let packet = item.completion_packet.as_ref().filter(|p| usable(p));
            run.counts.send_modify(|counts| {
                counts.completed += 1;
                match packet
                    .and_then(|p| p.verification.as_ref())
                    .map(|v| v.result)
                {
                    Some(CompletionVerificationResult::Passed) => counts.passed += 1,
                    Some(CompletionVerificationResult::Failed) => counts.failed += 1,
                    Some(CompletionVerificationResult::NotRun) => counts.not_run += 1,
                    None => counts.missing += 1,
                }
                if packet.is_some() {
                    counts.reviewed += u32::from(observed.reviewed);
                    counts.findings += u32::from(observed.findings);
                }
            });
        });
    }
}

pub(crate) struct Lease {
    hub: Weak<Mutex<Option<Run>>>,
    ticket: Ticket,
    updates: watch::Receiver<Counts>,
}

impl Lease {
    pub(crate) fn matches(&self, hub: &Hub) -> bool {
        hub.ticket()
            .is_some_and(|ticket| Arc::ptr_eq(&ticket, &self.ticket))
    }

    pub(crate) fn counts(&self) -> Counts {
        *self.updates.borrow()
    }

    pub(crate) async fn next(&mut self) -> Option<Counts> {
        match tokio::time::timeout(Duration::from_secs(5), self.updates.changed()).await {
            Ok(Err(_)) => None,
            _ => Some(self.counts()),
        }
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let Some(hub) = self.hub.upgrade() else {
            return;
        };
        if let Ok(mut slot) = hub.lock() {
            if slot
                .as_ref()
                .is_some_and(|r| Arc::ptr_eq(&self.ticket, &r.ticket))
            {
                *slot = None;
            }
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::taskmaster::{
        completion::CompletionReview, completion_tests::test_packet,
        tests::test_assessment_recommendation,
    };

    fn accepted() -> Recommendation {
        let mut item = test_assessment_recommendation();
        item.status = RecommendationStatus::Accepted;
        item.target_session_id = Some("target".into());
        item
    }

    #[test]
    fn restart_excludes_queued_and_previously_accepted_work_and_old_packets() {
        let hub = Hub::default();
        let old = hub.start().unwrap();
        let stale = hub.ticket();
        let mut item = accepted();
        hub.accept(stale.as_ref(), &item);
        drop(old);
        let new = hub.start().unwrap();
        hub.complete(&item);
        hub.accept(stale.as_ref(), &item);
        hub.complete(&item);
        item.completion_packet = Some(test_packet());
        hub.accept(hub.ticket().as_ref(), &item);
        hub.complete(&item);
        item.completion_packet.as_mut().unwrap().revision = 2;
        hub.report(&item);
        hub.accept(hub.ticket().as_ref(), &item);
        hub.complete(&item);
        assert_eq!(new.counts(), Counts::default());
    }

    #[test]
    fn replacement_needs_new_ack_and_preserves_independent_findings_once() {
        let hub = Hub::default();
        let lease = hub.start().unwrap();
        let mut item = accepted();
        let mut packet = test_packet();
        packet.review = Some(CompletionReview {
            reviewer_session_id: "other".into(),
            reviewer_identity: "reviewer".into(),
            independent: true,
            outcome: CompletionReviewOutcome::Findings,
            applicable_revision: packet.subject.snapshot_id.clone(),
            observed_at: packet.observed_at.clone(),
        });
        packet.evidence_fingerprint = packet.computed_evidence_fingerprint();
        item.completion_packet = Some(packet.clone());
        hub.report(&item);
        hub.accept(hub.ticket().as_ref(), &item);
        packet.revision = 2;
        packet.packet_id = "replacement".into();
        packet.review = None;
        packet.verification.as_mut().unwrap().result = CompletionVerificationResult::Failed;
        packet.evidence_fingerprint = packet.computed_evidence_fingerprint();
        item.completion_packet = Some(packet);
        hub.report(&item);
        assert!(hub.0.lock().unwrap().as_ref().unwrap().pending[&item.id]
            .target
            .is_none());
        hub.accept(hub.ticket().as_ref(), &item);
        hub.complete(&item);
        hub.complete(&item);
        assert_eq!(
            lease.counts(),
            Counts {
                completed: 1,
                failed: 1,
                reviewed: 1,
                findings: 1,
                ..Counts::default()
            }
        );
    }

    #[test]
    fn capacity_ends_run_and_old_lease_cannot_clear_successor() {
        let hub = Hub::default();
        let old = hub.start().unwrap();
        let mut item = accepted();
        for id in 0..257 {
            item.id = id.to_string();
            hub.accept(hub.ticket().as_ref(), &item);
        }
        let new = hub.start().unwrap();
        drop(old);
        assert!(new.matches(&hub));
    }
}
