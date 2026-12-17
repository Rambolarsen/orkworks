//! Read-only retention preview; never grants a deletion or settings capability.
use super::brain_analysis_store::{
    BrainAnalysisFile, BrainAnalysisRunState, MAX_BRAIN_ANALYSIS_SNAPSHOTS,
};
use super::readiness_rubric::CONCEPT_IDS;
use chrono::{DateTime, Datelike, SecondsFormat, Utc};
use serde::Serialize;
use std::collections::HashSet;

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PreviewRow {
    id: String,
    completed_at: String,
    classification: &'static str,
    reason: &'static str,
    estimated_logical_bytes: usize,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PreviewCounts {
    eligible: usize,
    protected: usize,
    too_young: usize,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Preview {
    days: u16,
    outcome: &'static str,
    reason: Option<&'static str>,
    counts: Option<PreviewCounts>,
    rows: Vec<PreviewRow>,
    dangling_references: Option<usize>,
    recoverability: &'static str,
    diagnostics: &'static str,
    legacy_reports: &'static str,
}

impl Preview {
    pub(crate) fn unavailable(days: u16, reason: &'static str) -> Self {
        Self {
            days,
            outcome: "unavailable",
            reason: Some(reason),
            counts: None,
            rows: Vec::new(),
            dangling_references: None,
            recoverability: "unverified",
            diagnostics: "unavailable",
            legacy_reports: "unavailable",
        }
    }
}

pub(crate) fn off() -> Preview {
    Preview {
        days: 0,
        outcome: "off",
        reason: None,
        counts: None,
        rows: Vec::new(),
        dangling_references: None,
        recoverability: "unverified",
        diagnostics: "unavailable",
        legacy_reports: "unavailable",
    }
}

pub(crate) fn snapshot_id(id: &str) -> bool {
    canonical_uuid(id, "brain-snapshot-")
}

fn canonical_uuid(id: &str, prefix: &str) -> bool {
    id.strip_prefix(prefix).is_some_and(|value| {
        uuid::Uuid::parse_str(value).is_ok_and(|parsed| {
            parsed.get_version_num() == 4
                && parsed.get_variant() == uuid::Variant::RFC4122
                && parsed.to_string() == value
        })
    })
}

fn bounded_time(value: &str, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    if value.len() > 40 {
        return None;
    }
    let time = DateTime::parse_from_rfc3339(value)
        .ok()?
        .with_timezone(&Utc);
    ((1970..=9999).contains(&time.year()) && time <= now).then_some(time)
}

pub(super) fn classify(
    days: u16,
    now: DateTime<Utc>,
    report: BrainAnalysisFile,
    pins: HashSet<String>,
) -> Preview {
    if days == 0 {
        return off();
    }
    if days > 999 {
        return Preview::unavailable(days, "invalid_threshold");
    }
    let invalid = || Preview::unavailable(days, "invalid_history");
    if report.format_version != 1
        || report.snapshots.len() > MAX_BRAIN_ANALYSIS_SNAPSHOTS
        || pins.iter().any(|id| !snapshot_id(id))
    {
        return invalid();
    }
    let mut ids = HashSet::new();
    let mut times = Vec::with_capacity(report.snapshots.len());
    for snapshot in &report.snapshots {
        let Some(started) = bounded_time(&snapshot.started_at, now) else {
            return invalid();
        };
        let Some(completed) = bounded_time(&snapshot.completed_at, now) else {
            return invalid();
        };
        if snapshot.concepts.len() != CONCEPT_IDS.len() {
            return invalid();
        }
        let mut concept_ids = HashSet::new();
        let mut coverage = 0_u32;
        let mut sum = 0_u32;
        for concept in &snapshot.concepts {
            if !CONCEPT_IDS.contains(&concept.concept_id.as_str())
                || !concept_ids.insert(concept.concept_id.as_str())
                || concept.maturity.is_some_and(|rating| rating > 4)
            {
                return invalid();
            }
            if let Some(rating) = concept.maturity {
                coverage += 1;
                sum += u32::from(rating);
            }
        }
        let score = (coverage > 0).then(|| ((sum * 100 + coverage * 2) / (coverage * 4)) as u8);
        if !snapshot_id(&snapshot.id)
            || !ids.insert(snapshot.id.as_str())
            || started > completed
            || times.last().is_some_and(|last| *last > completed)
            || u32::from(snapshot.coverage) != coverage
            || snapshot.overall_score != score
        {
            return invalid();
        }
        times.push(completed);
    }
    let current = if let Some(run) = &report.current_run {
        if run.state == BrainAnalysisRunState::Running {
            return Preview::unavailable(days, "running");
        }
        let Some(start) = bounded_time(&run.started_at, now) else {
            return invalid();
        };
        let Some(end) = run
            .completed_at
            .as_deref()
            .and_then(|value| bounded_time(value, now))
        else {
            return invalid();
        };
        if !canonical_uuid(&run.id, "brain-run-")
            || start > end
            || run.state == BrainAnalysisRunState::Idle
            || times.last().is_some_and(|last| end < *last)
        {
            return invalid();
        }
        match (&run.state, run.snapshot_id.as_deref()) {
            (BrainAnalysisRunState::Succeeded, Some(id))
                if report.snapshots.last().is_some_and(|last| {
                    last.id == id
                        && bounded_time(&last.started_at, now) == Some(start)
                        && bounded_time(&last.completed_at, now) == Some(end)
                }) =>
            {
                Some(id)
            }
            (BrainAnalysisRunState::Succeeded, None)
                if run
                    .focus_concept_id
                    .as_deref()
                    .is_some_and(|concept| CONCEPT_IDS.contains(&concept))
                    && run.focus_snapshot_id.as_deref().is_some_and(snapshot_id)
                    && !times.last().is_some_and(|last| start < *last) =>
            {
                run.focus_snapshot_id
                    .as_deref()
                    .filter(|fid| ids.contains(*fid))
            }
            (BrainAnalysisRunState::Succeeded, _) | (_, Some(_)) => return invalid(),
            _ if times.last().is_some_and(|last| start < *last) => return invalid(),
            _ => None,
        }
    } else {
        None
    };
    let dangling = pins.iter().filter(|id| !ids.contains(id.as_str())).count();
    let count = report.snapshots.len();
    let baseline = report
        .snapshots
        .iter()
        .take(count.saturating_sub(1))
        .rposition(|snapshot| snapshot.overall_score.is_some());
    let mut counts = PreviewCounts {
        eligible: 0,
        protected: 0,
        too_young: 0,
    };
    let mut rows = Vec::with_capacity(count);
    for (index, (snapshot, completed)) in report.snapshots.iter().zip(times).enumerate() {
        let protection = if index + 1 == count {
            Some("latest")
        } else if index + 2 == count {
            Some("previous")
        } else if current == Some(snapshot.id.as_str()) {
            Some("current_run")
        } else if baseline == Some(index) {
            Some("baseline")
        } else if !snapshot.recommendation_ids.is_empty() || pins.contains(&snapshot.id) {
            Some("recommendation")
        } else {
            None
        };
        let (classification, reason) = if let Some(reason) = protection {
            counts.protected += 1;
            ("protected", reason)
        } else if now.signed_duration_since(completed) >= chrono::Duration::days(i64::from(days)) {
            counts.eligible += 1;
            ("eligible", "obsolete")
        } else {
            counts.too_young += 1;
            ("too_young", "too_young")
        };
        let Ok(encoded) = serde_json::to_vec(snapshot) else {
            return invalid();
        };
        rows.push(PreviewRow {
            id: snapshot.id.clone(),
            completed_at: completed.to_rfc3339_opts(SecondsFormat::Secs, true),
            classification,
            reason,
            estimated_logical_bytes: encoded.len(),
        });
    }
    Preview {
        days,
        outcome: "available",
        reason: None,
        counts: Some(counts),
        rows,
        dangling_references: Some(dangling),
        recoverability: "unverified",
        diagnostics: "unavailable",
        legacy_reports: "unavailable",
    }
}

use super::store::RecommendationStore;
use crate::{
    workspace_runtime::{WorkspaceIdentity, WorkspaceLease},
    AppState,
};
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

struct Selected {
    path: PathBuf,
    root: PathBuf,
    instance: u64,
    identity: Arc<WorkspaceIdentity>,
    lease: Arc<WorkspaceLease>,
    store: RecommendationStore,
}
impl Selected {
    fn capture(state: &AppState) -> Option<Self> {
        let guard = state.workspace.try_lock().ok()?;
        let workspace = guard.as_ref()?;
        Some(Self {
            path: workspace.path.clone(),
            root: workspace.metadata.root_path(),
            instance: workspace.workflow_observations.instance_id(),
            identity: workspace.adopted_identity.as_ref()?.clone(),
            lease: workspace.lease.as_ref()?.clone(),
            store: workspace.recommendation_store.clone(),
        })
    }
    fn current(&self, state: &AppState, generation: u64) -> bool {
        // Native identity check outside the application mutex. The following
        // check compares only the exact adopted memory owner and captured scope.
        if self.identity.revalidate().is_err() {
            return false;
        }
        state.workspace.try_lock().is_ok_and(|guard| {
            guard.as_ref().is_some_and(|workspace| {
                workspace.path == self.path
                    && workspace.metadata.root_path() == self.root
                    && workspace.workflow_observations.instance_id() == self.instance
                    && workspace
                        .adopted_identity
                        .as_ref()
                        .is_some_and(|v| Arc::ptr_eq(v, &self.identity))
                    && workspace
                        .lease
                        .as_ref()
                        .is_some_and(|v| Arc::ptr_eq(v, &self.lease))
                    && workspace.recommendation_store.same_owner(&self.store)
            })
        }) && state
            .brain_analysis
            .retention_preview_generation(&self.path, &self.root)
            == Some(generation)
    }
}

pub(crate) async fn preview(state: Arc<AppState>, days: u16) -> Preview {
    if days == 0 {
        return off();
    }
    if days > 999 {
        return Preview::unavailable(days, "invalid_threshold");
    }
    if !cfg!(any(target_os = "macos", target_os = "linux")) {
        return Preview::unavailable(days, "unsupported_platform");
    }
    let manager = state.clone();
    run_worker(
        &manager.brain_analysis,
        days,
        Duration::from_secs(5),
        move |deadline| collect(&state, days, deadline),
    )
    .await
}

async fn run_worker(
    manager: &super::brain_analysis::BrainAnalysisManager,
    days: u16,
    timeout: Duration,
    collect: impl FnOnce(Instant) -> Preview + Send + 'static,
) -> Preview {
    let Some(permit) = manager.try_retention_preview() else {
        return Preview::unavailable(days, "busy");
    };
    let deadline = Instant::now() + timeout;
    let worker = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let result = collect(deadline);
        if Instant::now() >= deadline {
            Preview::unavailable(days, "deadline")
        } else {
            result
        }
    });
    match tokio::time::timeout_at(tokio::time::Instant::from_std(deadline), worker).await {
        Ok(Ok(value)) => value,
        Ok(Err(_)) => Preview::unavailable(days, "capture_unavailable"),
        Err(_) => Preview::unavailable(days, "deadline"),
    }
}
fn collect(state: &AppState, days: u16, deadline: Instant) -> Preview {
    let Some(selected) = Selected::capture(state) else {
        return Preview::unavailable(days, "workspace_unavailable");
    };
    let Some(generation) = state
        .brain_analysis
        .retention_preview_generation(&selected.path, &selected.root)
    else {
        return Preview::unavailable(days, "running");
    };
    let Some(epoch) = selected.store.retention_preview_epoch() else {
        return Preview::unavailable(days, "capture_unavailable");
    };
    if Instant::now() >= deadline || selected.identity.revalidate().is_err() {
        return Preview::unavailable(days, "workspace_unavailable");
    }
    let now = Utc::now();
    let workspace_id = selected.path.display().to_string();
    let Ok((report, pins)) = selected.store.capture_retention_preview(
        &selected.root,
        &selected.lease,
        &workspace_id,
        deadline,
        || Instant::now() < deadline && selected.current(state, generation),
    ) else {
        return Preview::unavailable(days, "capture_unavailable");
    };
    let value = classify(days, now, report, pins);
    if Instant::now() >= deadline
        || !selected.current(state, generation)
        || selected.store.retention_preview_epoch() != Some(epoch)
    {
        return Preview::unavailable(days, "workspace_unavailable");
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::taskmaster::brain_analysis_store::{BrainAnalysisRunRecord, BrainAnalysisSnapshot};
    use chrono::Duration;

    fn now() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-12-10T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc)
    }
    fn snapshot(age: i64, scored: bool) -> BrainAnalysisSnapshot {
        let completed_at = now() - Duration::days(age);
        let concepts = CONCEPT_IDS
            .iter()
            .enumerate()
            .map(
                |(index, concept_id)| super::super::brain_analysis_store::ConceptRating {
                    concept_id: (*concept_id).into(),
                    maturity: (scored && index == 0).then_some(2),
                    rationale: "synthetic".into(),
                    next_step: None,
                    evidence_paths: vec![],
                },
            )
            .collect();
        BrainAnalysisSnapshot {
            id: format!("brain-snapshot-{}", uuid::Uuid::new_v4()),
            started_at: (completed_at - Duration::minutes(1)).to_rfc3339(),
            completed_at: completed_at.to_rfc3339(),
            provider: "codex".into(),
            model: "synthetic".into(),
            reasoning_effort: None,
            git_head: None,
            bundle_version: "fixture".into(),
            summary: "private report text".into(),
            concepts,
            coverage: u8::from(scored),
            overall_score: scored.then_some(50),
            recommendation_ids: vec![],
        }
    }
    fn report(rows: Vec<BrainAnalysisSnapshot>) -> BrainAnalysisFile {
        BrainAnalysisFile {
            snapshots: rows,
            ..BrainAnalysisFile::default()
        }
    }

    #[tokio::test]
    async fn retention_preview_timeout_keeps_worker_slot_until_settlement() {
        use crate::taskmaster::brain_analysis::BrainAnalysisManager;
        let manager = BrainAnalysisManager::new();
        let (release, wait) = std::sync::mpsc::channel();
        let (entered, ready) = tokio::sync::oneshot::channel();
        let manager = Arc::new(manager);
        let worker_manager = manager.clone();
        let request = tokio::spawn(async move {
            run_worker(
                &worker_manager,
                30,
                std::time::Duration::from_millis(100),
                move |_| {
                    let _ = entered.send(());
                    wait.recv().unwrap();
                    Preview::unavailable(30, "capture_unavailable")
                },
            )
            .await
        });
        ready.await.unwrap();
        let reply = request.await.unwrap();
        assert_eq!(reply.reason, Some("deadline"));
        assert!(manager.try_retention_preview().is_none());
        release.send(()).unwrap();
        let _permit = tokio::time::timeout(std::time::Duration::from_secs(2), async {
            loop {
                if let Some(permit) = manager.try_retention_preview() {
                    break permit;
                }
                tokio::time::sleep(std::time::Duration::from_millis(2)).await;
            }
        })
        .await
        .unwrap();
    }

    #[test]
    fn retention_preview_protects_latest_baseline_and_both_link_directions() {
        let a = snapshot(63, true);
        let b = snapshot(62, true);
        let mut c = snapshot(61, true);
        c.recommendation_ids.push("historical-card".into());
        let d = snapshot(40, true);
        let e = snapshot(39, false);
        let f = snapshot(4, true);
        let b_id = b.id.clone();
        let pins = HashSet::from([
            a.id.clone(),
            format!("brain-snapshot-{}", uuid::Uuid::new_v4()),
        ]);
        let preview = classify(30, now(), report(vec![a, b, c, d, e, f]), pins);
        assert_eq!(preview.outcome, "available");
        assert_eq!(
            preview.counts,
            Some(PreviewCounts {
                eligible: 1,
                protected: 5,
                too_young: 0
            })
        );
        assert_eq!(preview.dangling_references, Some(1));
        assert_eq!(
            preview
                .rows
                .iter()
                .filter(|r| r.classification == "eligible")
                .map(|r| r.id.as_str())
                .collect::<Vec<_>>(),
            vec![b_id.as_str()]
        );
        assert!(!serde_json::to_string(&preview)
            .unwrap()
            .contains("private report text"));
    }
    #[test]
    fn retention_preview_threshold_and_off_are_distinct() {
        let at = snapshot(30, false);
        let just_younger = snapshot(29, false);
        let rows = vec![
            at.clone(),
            just_younger,
            snapshot(2, false),
            snapshot(1, false),
        ];
        let preview = classify(30, now(), report(rows.clone()), HashSet::new());
        assert_eq!(
            preview.counts,
            Some(PreviewCounts {
                eligible: 1,
                protected: 2,
                too_young: 1
            })
        );
        assert_eq!(
            preview
                .rows
                .iter()
                .find(|r| r.id == at.id)
                .unwrap()
                .classification,
            "eligible"
        );
        let off = classify(0, now(), report(rows), HashSet::new());
        assert_eq!(off.outcome, "off");
        assert!(off.counts.is_none());
    }
    #[test]
    fn retention_preview_unknown_or_unsettled_history_never_projects_rows() {
        for rows in [
            vec![snapshot(-1, true)],
            {
                let mut a = snapshot(2, false);
                a.concepts.pop();
                vec![a]
            },
            {
                let mut a = snapshot(2, true);
                a.overall_score = None;
                vec![a]
            },
            vec![snapshot(1, true), snapshot(2, true)],
            {
                let a = snapshot(5, true);
                vec![a.clone(), a]
            },
            {
                let mut a = snapshot(5, true);
                a.id = "private path".into();
                vec![a]
            },
        ] {
            let p = classify(30, now(), report(rows), HashSet::new());
            assert_eq!(p.outcome, "unavailable");
            assert!(p.rows.is_empty());
        }
        let mut r = report(vec![snapshot(30, true)]);
        r.current_run = Some(BrainAnalysisRunRecord {
            id: format!("brain-run-{}", uuid::Uuid::new_v4()),
            state: BrainAnalysisRunState::Running,
            is_manual: true,
            provider: "codex".into(),
            model: "synthetic".into(),
            reasoning_effort: None,
            started_at: now().to_rfc3339(),
            completed_at: None,
            error: None,
            blocked_reason: None,
            snapshot_id: None,
            focus_concept_id: None,
            focus_snapshot_id: None,
            outcome_note: None,
            published_recommendation_ids: Vec::new(),
        });
        assert_eq!(
            classify(30, now(), r.clone(), HashSet::new()).outcome,
            "unavailable"
        );
        let run = r.current_run.as_mut().unwrap();
        run.state = BrainAnalysisRunState::Succeeded;
        run.snapshot_id = Some(r.snapshots[0].id.clone());
        run.started_at = r.snapshots[0].started_at.clone();
        run.completed_at = Some(r.snapshots[0].completed_at.clone());
        assert_eq!(
            classify(30, now(), r.clone(), HashSet::new()).outcome,
            "available"
        );
        r.current_run.as_mut().unwrap().completed_at = Some(now().to_rfc3339());
        assert_eq!(
            classify(30, now(), r, HashSet::new()).outcome,
            "unavailable"
        );

        // A succeeded focused run leaves snapshot_id None and protects its focus_snapshot_id.
        let mut focused_report = report(vec![
            snapshot(60, true),
            snapshot(45, true),
            snapshot(5, true),
        ]);
        let focused_snap_id = focused_report.snapshots[0].id.clone();
        focused_report.current_run = Some(BrainAnalysisRunRecord {
            id: format!("brain-run-{}", uuid::Uuid::new_v4()),
            state: BrainAnalysisRunState::Succeeded,
            is_manual: true,
            provider: "codex".into(),
            model: "synthetic".into(),
            reasoning_effort: None,
            started_at: now().to_rfc3339(),
            completed_at: Some(now().to_rfc3339()),
            error: None,
            blocked_reason: None,
            snapshot_id: None,
            focus_concept_id: Some("context-discovery".into()),
            focus_snapshot_id: Some(focused_snap_id.clone()),
            outcome_note: None,
            published_recommendation_ids: Vec::new(),
        });
        let preview = classify(30, now(), focused_report, HashSet::new());
        assert_eq!(preview.outcome, "available");
        assert_eq!(preview.rows[0].id, focused_snap_id);
        assert_eq!(preview.rows[0].classification, "protected");
        assert_eq!(preview.rows[0].reason, "current_run");
    }
}
