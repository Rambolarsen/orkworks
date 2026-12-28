//! Private offline integrated recovery, preservation, archive/retention protection,
//! recorded-facts/availability honesty, worker stall-isolation, and 724/10k/100k
//! backup+restore+query qualification suite (ADR 0103 / #1247).
//!
//! Strictly offline/private qualification. No production startup wiring,
//! live-user cutover, automatic retention change, or process/native-resume
//! adoption belongs here.

use super::activation::{
    encode_activation_marker, inspect_workspace_storage_format, FormatActivationMarker,
    WorkspaceStorageInspection, ACTIVATION_MARKER_FILE, FINAL_DATABASE_FILE, FORMAT_VERSION_SQLITE,
    SESSION_STORE_DIR,
};
use super::backup::{
    capture_workspace_backup, restore_workspace_backup_isolated, validate_workspace_backup,
    BackupPurpose, WorkspaceBackupError,
};
use super::org_parity::{SchemaV3ParityStore, ORDINARY_ORG_PARITY_SCHEMA_VERSION};
use super::org_parity_qualification::{
    populate_synthetic_scale_store, run_scale_qualification_tier,
    run_scale_qualification_tier_with_read_budget_clock, QualificationRunConfig,
    ScaleQualificationReport, SyntheticScaleConfig, SyntheticScaleFixture,
};
use super::StoreError;
use crate::workspace_runtime::WorkspaceLease;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::path::Path;
use std::time::Instant;

const IMAGE_OWNER_TAG: &str = "orkworks-image-context-v1";
const INTEGRATED_IMAGE_SESSION_ID: &str = "11111111-1111-4111-8111-111111111111";

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct IntegratedRecoveryScaleReport {
    pub(crate) history_count: usize,
    pub(crate) live_count: usize,
    pub(crate) sqlite_bytes: u64,
    pub(crate) bundle_entry_count: usize,
    pub(crate) bundle_total_object_bytes: u64,
    pub(crate) populate_ms: f64,
    pub(crate) backup_capture_ms: f64,
    pub(crate) backup_validate_ms: f64,
    pub(crate) isolated_restore_ms: f64,
    pub(crate) restored_query_report: ScaleQualificationReport,
    pub(crate) all_within_budget: bool,
}

#[derive(Debug)]
pub(crate) enum IntegratedQualificationError {
    Store(StoreError),
    Backup(WorkspaceBackupError),
    Io(std::io::Error),
    InvalidState(String),
}

impl From<StoreError> for IntegratedQualificationError {
    fn from(err: StoreError) -> Self {
        Self::Store(err)
    }
}

impl From<WorkspaceBackupError> for IntegratedQualificationError {
    fn from(err: WorkspaceBackupError) -> Self {
        Self::Backup(err)
    }
}

impl From<std::io::Error> for IntegratedQualificationError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err)
    }
}

impl From<rusqlite::Error> for IntegratedQualificationError {
    fn from(err: rusqlite::Error) -> Self {
        Self::Store(StoreError::from(err))
    }
}

fn seed_format2_external_payloads(
    workspace_root: &Path,
    expected_workspace: &str,
    live_ids: &[String],
) -> std::io::Result<()> {
    std::fs::write(
        workspace_root.join("workspace.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "schema": 1,
            "workspace": expected_workspace,
            "qualification": "1247"
        }))
        .map_err(std::io::Error::other)?,
    )?;
    std::fs::write(
        workspace_root.join("origin.json"),
        serde_json::to_vec(&serde_json::json!({ "workspace": expected_workspace }))
            .map_err(std::io::Error::other)?,
    )?;

    let events_dir = workspace_root.join("events");
    std::fs::create_dir_all(&events_dir)?;
    for id in live_ids {
        std::fs::write(
            events_dir.join(format!("{id}.ndjson")),
            format!("{{\"event\":\"session_start\",\"sessionId\":\"{id}\"}}\n"),
        )?;
        std::fs::write(
            events_dir.join(format!("{id}.terminal")),
            format!("terminal replay payload for {id}\r\n"),
        )?;
    }

    let image_bundle = workspace_root
        .join("session-images")
        .join(INTEGRATED_IMAGE_SESSION_ID);
    std::fs::create_dir_all(&image_bundle)?;
    std::fs::write(
        image_bundle.join("owner.json"),
        serde_json::to_vec(&serde_json::json!({
            "owner": IMAGE_OWNER_TAG,
            "session": INTEGRATED_IMAGE_SESSION_ID
        }))
        .map_err(std::io::Error::other)?,
    )?;
    std::fs::write(image_bundle.join("0.png"), b"png-qualification-payload")?;

    let obs_dir = workspace_root.join("workflow-observations");
    std::fs::create_dir_all(&obs_dir)?;
    std::fs::write(obs_dir.join("sequence"), b"1")?;
    std::fs::write(obs_dir.join("obs.ndjson"), b"{\"seq\":1}\n")?;
    Ok(())
}

fn prepare_format2_scale_workspace(
    workspace_root: &Path,
    expected_workspace: &str,
    scale_config: &SyntheticScaleConfig,
    activated_at: &str,
) -> std::result::Result<(SyntheticScaleFixture, u64), IntegratedQualificationError> {
    let store_dir = workspace_root.join(SESSION_STORE_DIR);
    std::fs::create_dir_all(&store_dir)?;
    let db_path = store_dir.join(FINAL_DATABASE_FILE);

    let fixture = populate_synthetic_scale_store(&db_path, expected_workspace, scale_config)?;
    let import_digest = hex::encode(Sha256::digest(
        format!(
            "orkworks-1247-scale:{expected_workspace}:{}:{}",
            scale_config.history_count, scale_config.live_count
        )
        .as_bytes(),
    ));

    let epoch = {
        let store = SchemaV3ParityStore::open(&db_path, expected_workspace)?;
        store.conn().execute(
            "UPDATE store_header SET import_digest = ?1 WHERE singleton = 1",
            [&import_digest],
        )?;
        let header = store.header_snapshot()?;
        header.epoch
    };

    let marker = FormatActivationMarker {
        format_version: FORMAT_VERSION_SQLITE,
        schema_version: ORDINARY_ORG_PARITY_SCHEMA_VERSION,
        workspace: expected_workspace.to_owned(),
        epoch,
        import_digest,
        activated_at: activated_at.to_owned(),
    };
    let marker_bytes = encode_activation_marker(&marker)
        .map_err(|err| IntegratedQualificationError::InvalidState(format!("{err:?}")))?;
    std::fs::write(workspace_root.join(ACTIVATION_MARKER_FILE), marker_bytes)?;

    seed_format2_external_payloads(workspace_root, expected_workspace, &fixture.live_ids)?;

    let sqlite_bytes = std::fs::metadata(&db_path)?.len();
    match inspect_workspace_storage_format(workspace_root, expected_workspace) {
        WorkspaceStorageInspection::Format2SqliteReady { .. } => Ok((fixture, sqlite_bytes)),
        other => Err(IntegratedQualificationError::InvalidState(format!(
            "prepared scale workspace failed startup inspection: {other:?}"
        ))),
    }
}

/// Runs a full offline integrated Format-2 scale tier:
/// 1. Populates a realistic Format-2 workspace (`session-store/v1.sqlite`, `format.json`,
///    `events/`, `session-images/`, `workflow-observations/`, `workspace.json`, `origin.json`).
/// 2. Captures a sealed `recoverable-workspace` backup (`#1250`), runs inert validation
///    (verifying zero `-wal`/`-shm` creation), and restores into a disjoint isolated directory.
/// 3. Runs the 8-workload bounded query qualification suite (`#1241`/`#1244`/`#1247`) directly
///    against the restored isolated workspace.
pub(crate) fn run_integrated_backup_restore_scale_tier(
    scratch_root: &Path,
    expected_workspace: &str,
    scale_config: &SyntheticScaleConfig,
    run_config: &QualificationRunConfig,
    use_wall_clock_read_budget: bool,
) -> std::result::Result<IntegratedRecoveryScaleReport, IntegratedQualificationError> {
    let source_ws = scratch_root.join(format!("source-{}", scale_config.history_count));
    let backup_parent = scratch_root.join(format!("backup-{}", scale_config.history_count));
    let isolated_dest = scratch_root.join(format!("restored-{}", scale_config.history_count));
    std::fs::create_dir_all(&source_ws)?;
    std::fs::create_dir_all(&backup_parent)?;

    let populate_start = Instant::now();
    let (fixture, sqlite_bytes) = prepare_format2_scale_workspace(
        &source_ws,
        expected_workspace,
        scale_config,
        "2026-02-01T00:00:00Z",
    )?;
    let populate_ms = populate_start.elapsed().as_secs_f64() * 1000.0;

    let lease = WorkspaceLease::acquire(&source_ws)?;

    let backup_start = Instant::now();
    let captured = capture_workspace_backup(
        &source_ws,
        expected_workspace,
        &lease,
        &backup_parent,
        BackupPurpose::RecoverableWorkspace,
        "2026-02-02T00:00:00Z",
    )?;
    let backup_capture_ms = backup_start.elapsed().as_secs_f64() * 1000.0;

    let validate_start = Instant::now();
    let validated = validate_workspace_backup(&captured.bundle_dir, expected_workspace)?;
    let backup_validate_ms = validate_start.elapsed().as_secs_f64() * 1000.0;
    if validated.seal_sha256 != captured.seal_sha256 {
        return Err(IntegratedQualificationError::InvalidState(
            "revalidated seal SHA mismatch".into(),
        ));
    }
    let bundle_sql_dir = captured
        .bundle_dir
        .join(super::backup::BUNDLE_OBJECTS_DIR)
        .join(SESSION_STORE_DIR);
    if bundle_sql_dir.join("v1.sqlite-wal").exists()
        || bundle_sql_dir.join("v1.sqlite-shm").exists()
    {
        return Err(IntegratedQualificationError::InvalidState(
            "inert validation unexpectedly created SQLite WAL/SHM sidecars in bundle".into(),
        ));
    }

    let restore_start = Instant::now();
    let restored = restore_workspace_backup_isolated(
        &captured.bundle_dir,
        expected_workspace,
        &isolated_dest,
    )?;
    let isolated_restore_ms = restore_start.elapsed().as_secs_f64() * 1000.0;
    if restored.action_grants_restored || restored.live_runtime_authority_granted {
        return Err(IntegratedQualificationError::InvalidState(
            "isolated restore unexpectedly granted runtime/action authority".into(),
        ));
    }
    if !matches!(
        restored.inspection,
        WorkspaceStorageInspection::Format2SqliteReady { .. }
    ) {
        return Err(IntegratedQualificationError::InvalidState(format!(
            "restored workspace failed inspection: {:?}",
            restored.inspection
        )));
    }

    let restored_db = isolated_dest
        .join(SESSION_STORE_DIR)
        .join(FINAL_DATABASE_FILE);
    let restored_query_report = if use_wall_clock_read_budget {
        run_scale_qualification_tier(&restored_db, expected_workspace, &fixture, run_config)?
    } else {
        let frozen_clock = Instant::now();
        run_scale_qualification_tier_with_read_budget_clock(
            &restored_db,
            expected_workspace,
            &fixture,
            run_config,
            move || move || frozen_clock,
        )?
    };

    let all_within_budget = restored_query_report.all_within_budget;
    Ok(IntegratedRecoveryScaleReport {
        history_count: scale_config.history_count,
        live_count: scale_config.live_count,
        sqlite_bytes,
        bundle_entry_count: captured.manifest.entries.len(),
        bundle_total_object_bytes: captured.manifest.total_object_bytes,
        populate_ms,
        backup_capture_ms,
        backup_validate_ms,
        isolated_restore_ms,
        restored_query_report,
        all_within_budget,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codex_session_store::SavedSessionProbe;
    use crate::harness::registry::HarnessCatalog;
    use crate::harness::{ResumeMemory, ResumeState, ResumeStrategy};
    use crate::metadata::session_transactions::RevisionedSession;
    use crate::metadata::{PlanReference, PlanSource};
    use crate::session_archive::{ManagedHookFileRecord, ManagedWorktreeCleanupStatus};
    use crate::session_location::WorktreeBinding;
    use crate::session_store::activation::{
        assess_maintenance_recovery, complete_interrupted_activation,
        detect_unexpected_legacy_writes, discard_owned_staging, publish_staged_activation,
        publish_staged_activation_with_faults, ActivationError, MaintenanceBlockKind,
        MaintenanceRecoveryAssessment, PublishBoundary,
    };
    use crate::session_store::backup::{
        replace_workspace_from_backup, BackupFormatSummary, BUNDLE_OBJECTS_DIR,
    };
    use crate::session_store::detail::{
        DetailAvailabilityInput, DetailAvailabilityResolver, LocalDetailAvailabilityResolver,
        RecordedFacts, ResourceAvailability,
    };
    use crate::session_store::org_parity::{OrganizationMutation, OrganizationMutationIntent};
    use crate::session_store::org_parity_protection::{
        advance_manual_delete_progress, begin_manual_delete, classify_stage1a_auto_archive,
        classify_stage2_auto_delete, complete_manual_delete, evaluate_workspace_gc_protection,
        list_pending_deletions, ManualDeleteRequest, ManualDeleteWorktreeOutcome,
        SchemaV3RetentionPolicy, WorkspaceGcProtectionDecision, DELETE_PROGRESS_EXTERNAL_PAYLOADS,
        DELETE_PROGRESS_RECOMMENDATIONS, DELETE_PROGRESS_WORKTREE_SETTLED,
    };
    use crate::session_store::org_parity_qualification::{
        explain_history_query_plan, explain_live_lookup_plan, query_history_page,
        read_live_summaries, read_off_page_detail, SchemaV3HistoryQuery,
    };
    use crate::session_store::HISTORY_PAGE_MAX_BYTES;
    use chrono::{DateTime, Utc};
    use std::collections::BTreeSet;
    use std::sync::Arc;

    const WORKSPACE: &str = "/workspace/recovery-qualification-1247";
    const CREATED_OLD: &str = "2026-01-01T00:00:00Z";
    const ACTIVITY_OLD: &str = "2026-01-02T00:00:00Z";
    const ARCHIVED_OLD: &str = "2026-01-05T00:00:00Z";
    const ACTIVITY_RECENT: &str = "2026-02-20T00:00:00Z";
    const ACTIVATED_AT: &str = "2026-02-21T00:00:00Z";
    const BACKUP_AT: &str = "2026-02-22T00:00:00Z";
    const RESTORE_AT: &str = "2026-02-23T00:00:00Z";
    const RETENTION_NOW: &str = "2026-03-01T00:00:00Z";

    fn legacy_session_doc(
        id: &str,
        status: &str,
        last_activity: &str,
        title: &str,
        summary: &str,
    ) -> serde_json::Value {
        let mut meta = crate::test_support::test_session_metadata(
            id,
            title,
            WORKSPACE,
            status,
            CREATED_OLD,
            last_activity,
        );
        meta.harness = "codex".into();
        meta.model = "gpt-5.4".into();
        meta.summary = Some(summary.into());
        meta.repo_root = Some(WORKSPACE.into());
        meta.branch = Some("feat/historical-branch".into());
        if status == "ended" {
            meta.lifecycle = "dead".into();
            meta.lifecycle_phase = "ended".into();
            meta.terminal_outcome = Some("ended".into());
        } else {
            meta.lifecycle = "alive".into();
            meta.lifecycle_phase = "active".into();
        }
        let mut doc = serde_json::to_value(meta).unwrap();
        doc["metadataRevision"] = serde_json::json!("1");
        doc
    }

    fn valid_recommendation_json(id: &str, session_id: &str) -> Vec<u8> {
        use crate::taskmaster::{
            Recommendation, RecommendationConfidence, RecommendationStatus, RecommendationType,
            TargetSurface, WorkflowImprovement, WorkflowObservationEvidence,
        };
        use crate::workflow_observations::{Impact, ObservationKind, ObservationSource};
        let rec = Recommendation {
            assessment: None,
            brain_analysis: None,
            id: id.into(),
            workspace_id: WORKSPACE.into(),
            chain_id: "chain-1247".into(),
            chain_depth: 0,
            recommendation_type: RecommendationType::ImproveWorkflow,
            status: RecommendationStatus::Proposed,
            priority: Impact::High,
            title: "Verify backup recovery".into(),
            summary: "Preserve recommendations across recovery".into(),
            reason: vec!["Qualification".into()],
            evidence: vec![WorkflowObservationEvidence {
                observation_id: format!("obs-{id}"),
                sequence: 1,
                session_id: session_id.into(),
                kind: ObservationKind::Obstacle,
                description: "Recovery qualification evidence".into(),
                evidence: "Repeated recovery check".into(),
                problem_area: None,
                reported_impact: Impact::High,
                source: ObservationSource::Peon,
                confidence: 0.9,
                observed_at: ACTIVITY_RECENT.into(),
            }],
            repository_evidence: vec![],
            knowledge_evidence: vec![],
            source_session_ids: vec![session_id.into()],
            target_session_id: None,
            suggested_harness_id: None,
            suggested_model: None,
            suggested_working_directory: None,
            suggested_prompt: None,
            confidence: RecommendationConfidence::High,
            requires_approval: false,
            dedupe_key: format!("improve_workflow:v1:tooling:v1:obstacle:{id}"),
            created_at: CREATED_OLD.into(),
            updated_at: ACTIVITY_RECENT.into(),
            expires_at: None,
            workflow_improvement: WorkflowImprovement {
                proposed_improvement: "Keep recovery evidence durable".into(),
                target_surface: TargetSurface::Tooling,
                observation_ids: vec![format!("obs-{id}")],
                recurrence_count: 1,
                affected_session_ids: vec![session_id.into()],
                impact: Impact::High,
                expected_benefit: "Consistent recovery".into(),
                supersedes_recommendation_id: None,
                dismissal_watermark: None,
            },
            completion_packet: None,
            audit: None,
            rollup_member_ids: Vec::new(),
            rollup_member_dedupe_keys: Vec::new(),
            rollup_generation: None,
            rolled_up_by: None,
            proposed_change: None,
        };
        serde_json::to_vec(&rec).unwrap()
    }

    fn seed_rich_format1_workspace(root: &Path) {
        std::fs::create_dir_all(root.join("sessions")).unwrap();
        std::fs::create_dir_all(root.join("session-state")).unwrap();

        // 1. Old ended session eligible for Stage 1A auto-archive.
        std::fs::write(
            root.join("sessions/s-old-closed.json"),
            serde_json::to_vec_pretty(&legacy_session_doc(
                "s-old-closed",
                "ended",
                ACTIVITY_OLD,
                "Old closed session",
                "needle_cutover_closed_summary",
            ))
            .unwrap(),
        )
        .unwrap();

        // 2. Old archived & favorited session with retained_dirty managed worktree.
        std::fs::write(
            root.join("sessions/s-fav-archived.json"),
            serde_json::to_vec_pretty(&legacy_session_doc(
                "s-fav-archived",
                "ended",
                ACTIVITY_OLD,
                "Favorited archived session",
                "needle_favorited_worktree_summary",
            ))
            .unwrap(),
        )
        .unwrap();
        std::fs::write(
            root.join("session-state/s-fav-archived.json"),
            serde_json::to_vec(&serde_json::json!({
                "version": 2,
                "sessionId": "s-fav-archived",
                "createdAt": CREATED_OLD,
                "state": "archived",
                "favorited": true,
                "archivedAt": ARCHIVED_OLD,
                "restoredAt": null,
                "managedWorktree": {
                    "root": "/work/trees/s-fav-archived",
                    "commonDir": "/work/repo/.git",
                    "branch": "feat/retained-dirty",
                    "baseRef": "main",
                    "cleanupStatus": "retained_dirty",
                    "cleanupNote": "uncommitted user edits",
                    "hookNote": "installed",
                    "managedHookFiles": [
                        {"relativePath": ".claude/settings.local.json", "sha256": "deadbeef"}
                    ]
                },
                "revision": 3,
                "changedAt": ARCHIVED_OLD
            }))
            .unwrap(),
        )
        .unwrap();

        // 3. Old archived (non-favorited, no worktree) session eligible for Stage 2 delete.
        std::fs::write(
            root.join("sessions/s-old-archived.json"),
            serde_json::to_vec_pretty(&legacy_session_doc(
                "s-old-archived",
                "ended",
                ACTIVITY_OLD,
                "Old archived session",
                "plain archived record",
            ))
            .unwrap(),
        )
        .unwrap();
        std::fs::write(
            root.join("session-state/s-old-archived.json"),
            serde_json::to_vec(&serde_json::json!({
                "version": 2,
                "sessionId": "s-old-archived",
                "createdAt": CREATED_OLD,
                "state": "archived",
                "favorited": false,
                "archivedAt": ARCHIVED_OLD,
                "restoredAt": null,
                "managedWorktree": null,
                "revision": 1,
                "changedAt": ARCHIVED_OLD
            }))
            .unwrap(),
        )
        .unwrap();

        // 4. Recent closed session (used for post-cutover manual delete admission).
        std::fs::write(
            root.join("sessions/s-delete-me.json"),
            serde_json::to_vec_pretty(&legacy_session_doc(
                "s-delete-me",
                "ended",
                ACTIVITY_RECENT,
                "Session slated for manual delete",
                "manual delete target",
            ))
            .unwrap(),
        )
        .unwrap();

        // External payloads and related durable namespaces.
        seed_format2_external_payloads(root, WORKSPACE, &["s-fav-archived".into()]).unwrap();
        std::fs::create_dir_all(root.join("recommendations")).unwrap();
        let rollup_id = "rollup:1247abcdef012345";
        let rollup_name = crate::taskmaster::store::recommendation_filename(rollup_id);
        std::fs::write(
            root.join("recommendations").join(&rollup_name),
            valid_recommendation_json(rollup_id, "s-fav-archived"),
        )
        .unwrap();
    }

    #[test]
    fn full_format1_cutover_post_cutover_backup_isolated_restore_and_damaged_replacement_e2e() {
        let ws_dir = tempfile::tempdir().unwrap();
        let backup_parent = tempfile::tempdir().unwrap();
        let isolated_parent = tempfile::tempdir().unwrap();
        let preservation_parent = tempfile::tempdir().unwrap();

        seed_rich_format1_workspace(ws_dir.path());
        let lease = WorkspaceLease::acquire(ws_dir.path()).unwrap();

        // Step 1: Pre-cutover Format-1 complete backup.
        let pre_cutover_backup = capture_workspace_backup(
            ws_dir.path(),
            WORKSPACE,
            &lease,
            backup_parent.path(),
            BackupPurpose::RecoverableWorkspace,
            ACTIVATED_AT,
        )
        .unwrap();
        assert!(matches!(
            pre_cutover_backup.manifest.format,
            BackupFormatSummary::LegacyFormat1 {
                session_files: 4,
                organization_files: 2,
            }
        ));

        // Step 2: Atomic Format-2 staged import & activation.
        publish_staged_activation(&lease, ws_dir.path(), WORKSPACE, ACTIVATED_AT).unwrap();
        assert!(matches!(
            inspect_workspace_storage_format(ws_dir.path(), WORKSPACE),
            WorkspaceStorageInspection::Format2SqliteReady { .. }
        ));

        // Step 3: Post-cutover SQLite mutations (new live session, Favorite toggle,
        // manual delete admission + partial external cleanup progress) + post-cutover replay.
        let db_path = ws_dir
            .path()
            .join(SESSION_STORE_DIR)
            .join(FINAL_DATABASE_FILE);
        {
            let mut store = SchemaV3ParityStore::open(&db_path, WORKSPACE).unwrap();
            store
                .insert_session(legacy_session_doc(
                    "s-post-cutover-live",
                    "running",
                    ACTIVITY_RECENT,
                    "Post-cutover live session",
                    "needle_post_cutover_live_summary",
                ))
                .unwrap();
            store
                .insert_session(legacy_session_doc(
                    "s-post-cutover-closed",
                    "ended",
                    ACTIVITY_RECENT,
                    "Post-cutover closed session",
                    "needle_post_cutover_closed_summary",
                ))
                .unwrap();
            store
                .apply_organization_mutation(OrganizationMutation {
                    id: "s-post-cutover-live".into(),
                    created_at: CREATED_OLD.into(),
                    expected_revision: 0,
                    now: BACKUP_AT.into(),
                    intent: OrganizationMutationIntent::SetFavorited { favorited: true },
                })
                .unwrap();

            let admitted = begin_manual_delete(
                &mut store,
                ManualDeleteRequest {
                    id: "s-delete-me".into(),
                    created_at: CREATED_OLD.into(),
                    expected_metadata_revision: "1".into(),
                    expected_organization_revision: 0,
                    runtime_active: false,
                    now: BACKUP_AT.into(),
                    worktree_outcome: Some(ManualDeleteWorktreeOutcome::NoManagedWorktree),
                },
            )
            .unwrap();
            assert_eq!(admitted.progress, DELETE_PROGRESS_WORKTREE_SETTLED);
            let next_progress = advance_manual_delete_progress(
                &mut store,
                "s-delete-me",
                CREATED_OLD,
                DELETE_PROGRESS_EXTERNAL_PAYLOADS,
            )
            .unwrap();
            assert_eq!(
                next_progress,
                DELETE_PROGRESS_WORKTREE_SETTLED | DELETE_PROGRESS_EXTERNAL_PAYLOADS
            );
        }
        std::fs::write(
            ws_dir.path().join("events/s-post-cutover-live.terminal"),
            b"post-cutover replay bytes\r\n",
        )
        .unwrap();

        // Step 4: Complete Format-2 backup (database + external payloads + active deletion job).
        let format2_backup = capture_workspace_backup(
            ws_dir.path(),
            WORKSPACE,
            &lease,
            backup_parent.path(),
            BackupPurpose::RecoverableWorkspace,
            BACKUP_AT,
        )
        .unwrap();
        assert!(matches!(
            format2_backup.manifest.format,
            BackupFormatSummary::Format2Sqlite {
                total_sessions: 6,
                organization_count: 3,
                deletion_job_count: 1,
                ..
            }
        ));

        // Step 5: Isolated restore and full relationship/query/payload verification.
        let isolated_dest = isolated_parent.path().join("isolated-restored");
        let isolated = restore_workspace_backup_isolated(
            &format2_backup.bundle_dir,
            WORKSPACE,
            &isolated_dest,
        )
        .unwrap();
        assert!(!isolated.action_grants_restored);
        assert!(!isolated.live_runtime_authority_granted);
        assert!(matches!(
            isolated.inspection,
            WorkspaceStorageInspection::Format2SqliteReady { .. }
        ));

        {
            let restored_db = isolated_dest
                .join(SESSION_STORE_DIR)
                .join(FINAL_DATABASE_FILE);
            let store = SchemaV3ParityStore::open(&restored_db, WORKSPACE).unwrap();

            // Live summary lookup returns post-cutover live session without full scan.
            let live_plan = explain_live_lookup_plan(&store).unwrap().join("\n");
            assert!(!live_plan.contains("SCAN s "));
            let live = read_live_summaries(&store, &["s-post-cutover-live".into()]).unwrap();
            assert_eq!(live.rows.len(), 1);
            assert_eq!(live.rows[0].id, "s-post-cutover-live");
            assert!(live.rows[0].favorited);

            // Cross-state Favorites page uses index (no full scan) and includes both pre-cutover
            // archived favorite and post-cutover live favorite while hiding tombstoned s-delete-me.
            let fav_query = SchemaV3HistoryQuery {
                favorited_only: true,
                limit: Some(50),
                ..Default::default()
            };
            let fav_plan = explain_history_query_plan(&store, &fav_query)
                .unwrap()
                .join("\n");
            assert!(!fav_plan.contains("SCAN s "));
            let fav_page = query_history_page(&store, fav_query).unwrap();
            let fav_ids: BTreeSet<String> = fav_page.rows.iter().map(|r| r.id.clone()).collect();
            assert_eq!(
                fav_ids,
                BTreeSet::from(["s-fav-archived".into(), "s-post-cutover-live".into()])
            );

            // FTS5 search finds post-cutover closed session summary (proving FTS5 survived
            // post-cutover write -> backup -> isolated restore).
            let search_page = query_history_page(
                &store,
                SchemaV3HistoryQuery {
                    text: "needle_post_cutover_closed_summary".into(),
                    limit: Some(50),
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(search_page.rows.len(), 1);
            assert_eq!(search_page.rows[0].id, "s-post-cutover-closed");

            // Pending deletion job and its exact progress survived backup + restore.
            let jobs = list_pending_deletions(&store, 10).unwrap();
            assert_eq!(jobs.len(), 1);
            assert_eq!(jobs[0].id, "s-delete-me");
            assert_eq!(
                jobs[0].progress,
                DELETE_PROGRESS_WORKTREE_SETTLED | DELETE_PROGRESS_EXTERNAL_PAYLOADS
            );
            // Tombstoned session is hidden from normal detail reads.
            assert!(read_off_page_detail(&store, "s-delete-me", false)
                .unwrap()
                .is_none());

            // Managed worktree custody metadata survived cutover + backup + restore.
            let fav_detail = read_off_page_detail(&store, "s-fav-archived", false)
                .unwrap()
                .unwrap();
            let wt = fav_detail.organization.managed_worktree_custody.unwrap();
            assert_eq!(
                wt.cleanup_status,
                ManagedWorktreeCleanupStatus::RetainedDirty
            );
            assert_eq!(wt.root, "/work/trees/s-fav-archived");
            assert_eq!(
                wt.managed_hook_files,
                vec![ManagedHookFileRecord {
                    relative_path: ".claude/settings.local.json".into(),
                    sha256: "deadbeef".into(),
                }]
            );
        }

        // External payloads survived completely alongside SQLite.
        assert_eq!(
            std::fs::read(isolated_dest.join("events/s-post-cutover-live.terminal")).unwrap(),
            b"post-cutover replay bytes\r\n"
        );
        assert_eq!(
            std::fs::read(
                isolated_dest
                    .join("session-images")
                    .join(INTEGRATED_IMAGE_SESSION_ID)
                    .join("0.png")
            )
            .unwrap(),
            b"png-qualification-payload"
        );
        let rollup_name =
            crate::taskmaster::store::recommendation_filename("rollup:1247abcdef012345");
        assert!(isolated_dest
            .join("recommendations")
            .join(&rollup_name)
            .exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let img_dir_mode = std::fs::metadata(isolated_dest.join("session-images"))
                .unwrap()
                .permissions()
                .mode();
            let img_file_mode = std::fs::metadata(
                isolated_dest
                    .join("session-images")
                    .join(INTEGRATED_IMAGE_SESSION_ID)
                    .join("0.png"),
            )
            .unwrap()
            .permissions()
            .mode();
            assert_eq!(img_dir_mode & 0o777, 0o700);
            assert_eq!(img_file_mode & 0o777, 0o600);
        }

        // Step 6: Corrupt the original Format-2 workspace -> verify fail-closed -> recover via
        // preservation-only capture + restore-fence replacement.
        std::fs::write(&db_path, b"corrupted-sqlite-bytes").unwrap();
        std::fs::remove_file(ws_dir.path().join(ACTIVATION_MARKER_FILE)).unwrap();
        std::fs::write(ws_dir.path().join("incident.log"), b"crash-evidence").unwrap();
        assert!(matches!(
            inspect_workspace_storage_format(ws_dir.path(), WORKSPACE),
            WorkspaceStorageInspection::BlockedNeedsMaintenance {
                kind: MaintenanceBlockKind::MissingActivationMarker,
                ..
            }
        ));

        let replaced = replace_workspace_from_backup(
            &format2_backup.bundle_dir,
            WORKSPACE,
            ws_dir.path(),
            &lease,
            preservation_parent.path(),
            RESTORE_AT,
        )
        .unwrap();
        assert!(matches!(
            replaced.inspection,
            WorkspaceStorageInspection::Format2SqliteReady { .. }
        ));
        // Damaged destination bytes were preserved in the sealed PreservationOnly bundle.
        assert_eq!(
            std::fs::read(
                replaced
                    .preservation_backup
                    .bundle_dir
                    .join(BUNDLE_OBJECTS_DIR)
                    .join("incident.log")
            )
            .unwrap(),
            b"crash-evidence"
        );
        assert_eq!(
            std::fs::read(
                replaced
                    .preservation_backup
                    .bundle_dir
                    .join(BUNDLE_OBJECTS_DIR)
                    .join(SESSION_STORE_DIR)
                    .join(FINAL_DATABASE_FILE)
            )
            .unwrap(),
            b"corrupted-sqlite-bytes"
        );
        // Recovered destination no longer has incident.log and passes full reopen.
        assert!(!ws_dir.path().join("incident.log").exists());
        let recovered_store = SchemaV3ParityStore::open(&db_path, WORKSPACE).unwrap();
        let recovered_live =
            read_live_summaries(&recovered_store, &["s-post-cutover-live".into()]).unwrap();
        assert_eq!(recovered_live.rows.len(), 1);
    }

    fn init_temp_git_repo(repo_dir: &Path, initial_branch: &str) {
        let repo = git2::Repository::init(repo_dir).unwrap();
        let mut cfg = repo.config().unwrap();
        cfg.set_str("user.name", "OrkWorks Qualification").unwrap();
        cfg.set_str("user.email", "qual@orkworks.local").unwrap();

        std::fs::create_dir_all(repo_dir.join("docs/superpowers/plans")).unwrap();
        std::fs::write(
            repo_dir.join("docs/superpowers/plans/session-plan.md"),
            "# Qualification Plan\n\nKeep recorded facts intact.\n",
        )
        .unwrap();

        let mut index = repo.index().unwrap();
        index
            .add_path(Path::new("docs/superpowers/plans/session-plan.md"))
            .unwrap();
        index.write().unwrap();
        let tree_oid = index.write_tree().unwrap();
        let tree = repo.find_tree(tree_oid).unwrap();
        let sig = git2::Signature::now("OrkWorks Qualification", "qual@orkworks.local").unwrap();
        let commit_oid = repo
            .commit(Some("HEAD"), &sig, &sig, "initial commit", &tree, &[])
            .unwrap();
        let commit = repo.find_commit(commit_oid).unwrap();
        repo.branch(initial_branch, &commit, true).unwrap();
        repo.set_head(&format!("refs/heads/{initial_branch}"))
            .unwrap();
    }

    #[test]
    fn recorded_facts_survive_repo_branch_change_and_missing_worktree_plan_replay_native_after_restore(
    ) {
        let repo_dir = tempfile::tempdir().unwrap();
        let ws_dir = tempfile::tempdir().unwrap();
        let backup_parent = tempfile::tempdir().unwrap();
        let restore_parent = tempfile::tempdir().unwrap();

        init_temp_git_repo(repo_dir.path(), "feat/original-branch");
        let canonical_repo = crate::session_location::canonical_git_path(repo_dir.path()).unwrap();
        let repo_str = canonical_repo.to_string_lossy().to_string();

        // Seed Format-1 workspace with a session referencing the repo, plan, replay, and native ID.
        let session_id = "s-facts-1248";
        let native_uuid = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
        std::fs::create_dir_all(ws_dir.path().join("sessions")).unwrap();
        std::fs::create_dir_all(ws_dir.path().join("events")).unwrap();
        std::fs::write(
            ws_dir.path().join(format!("events/{session_id}.terminal")),
            b"recorded terminal replay\r\n",
        )
        .unwrap();

        let mut meta = crate::test_support::test_session_metadata(
            session_id,
            "Historical facts session",
            &repo_str,
            "ended",
            CREATED_OLD,
            ACTIVITY_RECENT,
        );
        meta.harness = "codex".into();
        meta.model = "gpt-5.4".into();
        meta.lifecycle = "dead".into();
        meta.lifecycle_phase = "ended".into();
        meta.terminal_outcome = Some("ended".into());
        meta.repo_root = Some(repo_str.clone());
        meta.branch = Some("feat/original-branch".into());
        meta.cwd = repo_str.clone();
        meta.summary = Some("Preserved summary across repo drift".into());
        meta.worktree_binding = Some(WorktreeBinding {
            root: repo_str.clone(),
            common_dir: canonical_repo.join(".git").to_string_lossy().to_string(),
        });
        meta.plan_path = Some(PlanReference {
            relative_path: "docs/superpowers/plans/session-plan.md".into(),
            worktree_root: Some(repo_str.clone()),
            source: PlanSource::UserSelected,
        });
        meta.resume = Some(ResumeMemory {
            state: ResumeState::Available,
            preferred_strategy: ResumeStrategy::Exact,
            harness_session_id: Some(native_uuid.into()),
            latest_fallback: false,
            last_seen_at: Some(ACTIVITY_RECENT.into()),
        });
        let mut doc = serde_json::to_value(&meta).unwrap();
        doc["metadataRevision"] = serde_json::json!("1");
        std::fs::write(
            ws_dir.path().join(format!("sessions/{session_id}.json")),
            serde_json::to_vec_pretty(&doc).unwrap(),
        )
        .unwrap();

        // Cut over to Format-2 -> backup -> restore into isolated workspace.
        let lease = WorkspaceLease::acquire(ws_dir.path()).unwrap();
        publish_staged_activation(&lease, ws_dir.path(), &repo_str, ACTIVATED_AT).unwrap();
        let backup = capture_workspace_backup(
            ws_dir.path(),
            &repo_str,
            &lease,
            backup_parent.path(),
            BackupPurpose::RecoverableWorkspace,
            BACKUP_AT,
        )
        .unwrap();
        let isolated = restore_parent.path().join("isolated-1248");
        restore_workspace_backup_isolated(&backup.bundle_dir, &repo_str, &isolated).unwrap();

        let restored_db = isolated.join(SESSION_STORE_DIR).join(FINAL_DATABASE_FILE);
        let store = SchemaV3ParityStore::open(&restored_db, &repo_str).unwrap();
        let detail = read_off_page_detail(&store, session_id, false)
            .unwrap()
            .unwrap();
        let parsed: RevisionedSession = serde_json::from_value(detail.document).unwrap();
        let catalog: HarnessCatalog = {
            let builtins = crate::harness::definition::BuiltinDocument::parse(
                crate::harness::definition::EMBEDDED_BUILTINS,
            )
            .unwrap();
            let user = crate::harness::definition::HarnessUserDocument::default();
            let registry = crate::harness::registry::resolve_document(&builtins, &user).unwrap();
            Arc::new(std::sync::RwLock::new(Arc::new(registry)))
        };

        // Phase A: Before repo/external mutations, everything is Available on original branch.
        let resolver_found = LocalDetailAvailabilityResolver::with_codex_probe(
            catalog.clone(),
            None,
            Arc::new(|_| SavedSessionProbe::Found),
        );
        let before = resolver_found.resolve(&DetailAvailabilityInput {
            metadata: parsed.metadata.clone(),
            organization_state: "closed".into(),
            metadata_root: isolated.clone(),
            workspace_root: canonical_repo.clone(),
            managed_worktree_removed: Some(false),
        });
        assert_eq!(before.worktree, ResourceAvailability::Available);
        assert_eq!(before.plan, ResourceAvailability::Available);
        assert_eq!(before.replay, ResourceAvailability::Available);
        assert_eq!(before.native_resume, ResourceAvailability::Available);
        assert_eq!(
            before.current_branch.as_deref(),
            Some("feat/original-branch")
        );

        // Phase B: Switch repo to a new branch and delete plan + replay; switch native probe to Missing.
        {
            let repo = git2::Repository::open(&canonical_repo).unwrap();
            let head_commit = repo.head().unwrap().peel_to_commit().unwrap();
            repo.branch("feat/later-branch", &head_commit, true)
                .unwrap();
            repo.set_head("refs/heads/feat/later-branch").unwrap();
        }
        std::fs::remove_file(canonical_repo.join("docs/superpowers/plans/session-plan.md"))
            .unwrap();
        std::fs::remove_file(isolated.join(format!("events/{session_id}.terminal"))).unwrap();

        let resolver_missing = LocalDetailAvailabilityResolver::with_codex_probe(
            catalog.clone(),
            None,
            Arc::new(|_| SavedSessionProbe::Missing),
        );
        let after_drift = resolver_missing.resolve(&DetailAvailabilityInput {
            metadata: parsed.metadata.clone(),
            organization_state: "closed".into(),
            metadata_root: isolated.clone(),
            workspace_root: canonical_repo.clone(),
            managed_worktree_removed: Some(false),
        });
        assert_eq!(after_drift.worktree, ResourceAvailability::Available);
        assert_eq!(
            after_drift.current_branch.as_deref(),
            Some("feat/later-branch")
        );
        assert_eq!(after_drift.plan, ResourceAvailability::Missing);
        assert_eq!(after_drift.replay, ResourceAvailability::Missing);
        assert_eq!(after_drift.native_resume, ResourceAvailability::Missing);

        // Recorded historical facts from SQLite are completely unchanged by later repo/external drift.
        let recorded = RecordedFacts::from_metadata(&parsed.metadata);
        assert_eq!(recorded.branch.as_deref(), Some("feat/original-branch"));
        assert_eq!(recorded.repository.as_deref(), Some(repo_str.as_str()));
        assert_eq!(recorded.model, "gpt-5.4");
        assert_eq!(
            recorded.summary.as_deref(),
            Some("Preserved summary across repo drift")
        );
        assert_eq!(recorded.native_id.as_deref(), Some(native_uuid));

        // Phase C: Unavailable native store + removed managed worktree stay explicit without erasing facts.
        let resolver_unavailable = LocalDetailAvailabilityResolver::with_codex_probe(
            catalog,
            None,
            Arc::new(|_| SavedSessionProbe::Unavailable),
        );
        let after_removed = resolver_unavailable.resolve(&DetailAvailabilityInput {
            metadata: parsed.metadata.clone(),
            organization_state: "closed".into(),
            metadata_root: isolated.clone(),
            workspace_root: canonical_repo.clone(),
            managed_worktree_removed: Some(true),
        });
        assert_eq!(after_removed.worktree, ResourceAvailability::Missing);
        assert_eq!(after_removed.current_branch, None);
        assert_eq!(
            after_removed.native_resume,
            ResourceAvailability::Unavailable
        );

        // Phase D: Physically deleting the repo/worktree directory on disk also resolves
        // worktree to Missing when managed_worktree_removed is false, without altering recorded facts.
        drop(repo_dir);
        let after_disk_delete = resolver_unavailable.resolve(&DetailAvailabilityInput {
            metadata: parsed.metadata.clone(),
            organization_state: "closed".into(),
            metadata_root: isolated,
            workspace_root: canonical_repo,
            managed_worktree_removed: Some(false),
        });
        assert_eq!(after_disk_delete.worktree, ResourceAvailability::Missing);
        assert_eq!(after_disk_delete.current_branch, None);
        assert_eq!(
            RecordedFacts::from_metadata(&parsed.metadata)
                .branch
                .as_deref(),
            Some("feat/original-branch")
        );
    }

    #[test]
    fn archive_protection_retention_policies_manual_delete_and_stale_revisions_hold_after_restore()
    {
        let ws_dir = tempfile::tempdir().unwrap();
        let backup_parent = tempfile::tempdir().unwrap();
        let restore_parent = tempfile::tempdir().unwrap();

        seed_rich_format1_workspace(ws_dir.path());
        let lease = WorkspaceLease::acquire(ws_dir.path()).unwrap();
        publish_staged_activation(&lease, ws_dir.path(), WORKSPACE, ACTIVATED_AT).unwrap();
        let backup = capture_workspace_backup(
            ws_dir.path(),
            WORKSPACE,
            &lease,
            backup_parent.path(),
            BackupPurpose::RecoverableWorkspace,
            BACKUP_AT,
        )
        .unwrap();
        let isolated = restore_parent.path().join("isolated-retention");
        restore_workspace_backup_isolated(&backup.bundle_dir, WORKSPACE, &isolated).unwrap();

        let restored_db = isolated.join(SESSION_STORE_DIR).join(FINAL_DATABASE_FILE);
        let mut store = SchemaV3ParityStore::open(&restored_db, WORKSPACE).unwrap();
        let now = DateTime::parse_from_rfc3339(RETENTION_NOW)
            .unwrap()
            .with_timezone(&Utc);
        let live_ids = BTreeSet::new();

        // 1. Default 0/0 retention policy produces zero archive/delete candidates.
        let default_policy = SchemaV3RetentionPolicy::default();
        let s1_default =
            classify_stage1a_auto_archive(&store, default_policy, now, &live_ids).unwrap();
        let s2_default =
            classify_stage2_auto_delete(&store, default_policy, now, &live_ids).unwrap();
        assert!(s1_default.direct_candidates.is_empty());
        assert!(s1_default.deferred_worktree_candidates.is_empty());
        assert!(s2_default.candidates.is_empty());
        assert!(!s2_default.raw_replay_expiry_enabled);
        assert!(s2_default.protects_all_archived_replays);

        // 2. Applied retention policy archives old closed sessions and deletes eligible old
        //    archived sessions while strictly protecting favorited & managed-worktree sessions.
        let applied_policy = SchemaV3RetentionPolicy {
            applied: true,
            auto_archive_after_days: 14,
            delete_archived_after_days: 30,
        };
        let s1 = classify_stage1a_auto_archive(&store, applied_policy, now, &live_ids).unwrap();
        assert_eq!(s1.direct_candidates.len(), 1);
        assert_eq!(s1.direct_candidates[0].id, "s-old-closed");
        assert_eq!(s1.skipped_not_expired, 1); // s-delete-me has recent activity

        let s2 = classify_stage2_auto_delete(&store, applied_policy, now, &live_ids).unwrap();
        assert_eq!(s2.candidates.len(), 1);
        assert_eq!(s2.candidates[0].id, "s-old-archived");
        assert_eq!(s2.skipped_favorited, 1); // s-fav-archived protected
        assert!(!s2.raw_replay_expiry_enabled);
        assert!(s2.protects_all_archived_replays);

        // 3. Workspace GC protection stays Protected while favorited/archived/worktree records exist.
        assert!(matches!(
            evaluate_workspace_gc_protection(&restored_db, WORKSPACE),
            WorkspaceGcProtectionDecision::Protected {
                favorited_count: 1,
                archived_count: 2,
                protected_worktree_count: 1,
                protected_transfer_fence_count: 0,
            }
        ));

        // 4. Stale organization revision and stale manual-delete revisions fail with Conflict.
        let stale_org = store.apply_organization_mutation(OrganizationMutation {
            id: "s-fav-archived".into(),
            created_at: CREATED_OLD.into(),
            expected_revision: 1, // actual revision is 3
            now: RETENTION_NOW.into(),
            intent: OrganizationMutationIntent::SetFavorited { favorited: false },
        });
        assert!(matches!(stale_org, Err(StoreError::Conflict)));

        let stale_delete = begin_manual_delete(
            &mut store,
            ManualDeleteRequest {
                id: "s-old-archived".into(),
                created_at: CREATED_OLD.into(),
                expected_metadata_revision: "99".into(), // actual is "1"
                expected_organization_revision: 1,
                runtime_active: false,
                now: RETENTION_NOW.into(),
                worktree_outcome: Some(ManualDeleteWorktreeOutcome::NoManagedWorktree),
            },
        );
        assert!(matches!(stale_delete, Err(StoreError::Conflict)));

        // 5. Full manual delete lifecycle (close-first -> progress -> completion) removes row+job.
        begin_manual_delete(
            &mut store,
            ManualDeleteRequest {
                id: "s-old-archived".into(),
                created_at: CREATED_OLD.into(),
                expected_metadata_revision: "1".into(),
                expected_organization_revision: 1,
                runtime_active: false,
                now: RETENTION_NOW.into(),
                worktree_outcome: Some(ManualDeleteWorktreeOutcome::NoManagedWorktree),
            },
        )
        .unwrap();
        advance_manual_delete_progress(
            &mut store,
            "s-old-archived",
            CREATED_OLD,
            DELETE_PROGRESS_EXTERNAL_PAYLOADS | DELETE_PROGRESS_RECOMMENDATIONS,
        )
        .unwrap();
        complete_manual_delete(&mut store, "s-old-archived", CREATED_OLD).unwrap();
        assert!(list_pending_deletions(&store, 10).unwrap().is_empty());
        assert!(read_off_page_detail(&store, "s-old-archived", false)
            .unwrap()
            .is_none());
    }

    #[test]
    fn interrupted_cutover_post_cutover_marker_loss_and_corrupt_store_fail_closed_and_recover_via_backup(
    ) {
        let backup_parent = tempfile::tempdir().unwrap();
        let preservation_parent = tempfile::tempdir().unwrap();

        // Case A: Interrupted import-only cutover (v1.sqlite published, format.json absent,
        // zero post-cutover SQL writes) blocks normal open and recovers via explicit completion.
        let import_ws = tempfile::tempdir().unwrap();
        seed_rich_format1_workspace(import_ws.path());
        let import_lease = WorkspaceLease::acquire(import_ws.path()).unwrap();
        let err = publish_staged_activation_with_faults(
            &import_lease,
            import_ws.path(),
            WORKSPACE,
            ACTIVATED_AT,
            |boundary| {
                if boundary == PublishBoundary::AfterPublishDatabaseBeforeMarker {
                    Err(ActivationError::InvalidMarker("simulated crash".into()))
                } else {
                    Ok(())
                }
            },
        );
        assert!(err.is_err());
        assert!(matches!(
            inspect_workspace_storage_format(import_ws.path(), WORKSPACE),
            WorkspaceStorageInspection::BlockedNeedsMaintenance {
                kind: MaintenanceBlockKind::MissingActivationMarker,
                ..
            }
        ));
        assert!(matches!(
            assess_maintenance_recovery(import_ws.path(), WORKSPACE),
            MaintenanceRecoveryAssessment::ImportOnlyRecoverable { .. }
        ));
        complete_interrupted_activation(&import_lease, import_ws.path(), WORKSPACE, ACTIVATED_AT)
            .unwrap();
        assert!(matches!(
            inspect_workspace_storage_format(import_ws.path(), WORKSPACE),
            WorkspaceStorageInspection::Format2SqliteReady { .. }
        ));

        // Case B: Post-cutover SQLite write + format.json loss forbids discard/JSON fallback
        // (RequiresBackupRestore) and recovers cleanly via sealed Format-2 backup replacement.
        let db_path = import_ws
            .path()
            .join(SESSION_STORE_DIR)
            .join(FINAL_DATABASE_FILE);
        {
            let mut store = SchemaV3ParityStore::open(&db_path, WORKSPACE).unwrap();
            store
                .insert_session(legacy_session_doc(
                    "s-post-cutover-only",
                    "ended",
                    ACTIVITY_RECENT,
                    "Post-cutover session",
                    "must survive marker loss via backup",
                ))
                .unwrap();
        }
        let format2_backup = capture_workspace_backup(
            import_ws.path(),
            WORKSPACE,
            &import_lease,
            backup_parent.path(),
            BackupPurpose::RecoverableWorkspace,
            BACKUP_AT,
        )
        .unwrap();

        // Simulate marker deletion after post-cutover writes.
        std::fs::remove_file(import_ws.path().join(ACTIVATION_MARKER_FILE)).unwrap();
        assert!(matches!(
            assess_maintenance_recovery(import_ws.path(), WORKSPACE),
            MaintenanceRecoveryAssessment::RequiresBackupRestore { .. }
        ));
        assert!(complete_interrupted_activation(
            &import_lease,
            import_ws.path(),
            WORKSPACE,
            RESTORE_AT
        )
        .is_err());

        let recovered = replace_workspace_from_backup(
            &format2_backup.bundle_dir,
            WORKSPACE,
            import_ws.path(),
            &import_lease,
            preservation_parent.path(),
            RESTORE_AT,
        )
        .unwrap();
        assert!(matches!(
            recovered.inspection,
            WorkspaceStorageInspection::Format2SqliteReady { .. }
        ));
        {
            let store = SchemaV3ParityStore::open(&db_path, WORKSPACE).unwrap();
            assert!(read_off_page_detail(&store, "s-post-cutover-only", false)
                .unwrap()
                .is_some());
        }

        // Case C: Unexpected legacy JSON write after activation is diagnosed without mutating SQL,
        // and corrupting v1.sqlite while format.json remains fails closed with DatabaseCorruptOrUnsupported.
        std::fs::write(
            import_ws.path().join("sessions/s-rogue-legacy.json"),
            serde_json::to_vec(&legacy_session_doc(
                "s-rogue-legacy",
                "ended",
                RESTORE_AT,
                "Rogue legacy writer",
                "must never be imported",
            ))
            .unwrap(),
        )
        .unwrap();
        let diag = detect_unexpected_legacy_writes(import_ws.path(), WORKSPACE).unwrap();
        assert!(!diag.is_clean());
        assert!(diag
            .changed_or_added_paths
            .iter()
            .any(|p| p == "sessions/s-rogue-legacy.json"));
        {
            let store = SchemaV3ParityStore::open(&db_path, WORKSPACE).unwrap();
            assert!(read_off_page_detail(&store, "s-rogue-legacy", false)
                .unwrap()
                .is_none());
        }

        std::fs::write(&db_path, b"not-a-sqlite-file").unwrap();
        assert!(matches!(
            inspect_workspace_storage_format(import_ws.path(), WORKSPACE),
            WorkspaceStorageInspection::BlockedNeedsMaintenance {
                kind: MaintenanceBlockKind::DatabaseCorruptOrUnsupported,
                ..
            }
        ));
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn stalled_storage_worker_surfaces_explicit_errors_while_five_concurrent_ptys_stay_responsive(
    ) {
        use crate::session_store::SessionStore;
        use std::io::{Read, Write};
        use std::time::Duration;

        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(
            SessionStore::initialize(dir.path().into(), WORKSPACE.into())
                .await
                .unwrap(),
        );

        // Pause the storage worker so storage requests queue and hit explicit QueueFull / Expired.
        let pause_guard = crate::session_store::test_worker::pause(&store);

        // Saturate all 32 mutation queue slots plus 8 overflow writes, and wait until all 8
        // immediate QueueFull rejections are observed BEFORE launching the 5 PTYs so the
        // queue is provably full throughout the entire PTY echo benchmark.
        let (done_tx, mut done_rx) = tokio::sync::mpsc::unbounded_channel();
        let mut queued_handles = Vec::with_capacity(40);
        for idx in 0..40usize {
            let doc = legacy_session_doc(
                &format!("stalled-{idx:02}"),
                "ended",
                ACTIVITY_RECENT,
                "Stalled write",
                "must fail visibly",
            );
            let store_clone = Arc::clone(&store);
            let tx = done_tx.clone();
            queued_handles.push(tokio::spawn(async move {
                let res = store_clone.create(doc).await;
                let _ = tx.send(res);
            }));
        }
        drop(done_tx);

        let mut queue_full_count = 0usize;
        let mut expired_count = 0usize;
        tokio::time::timeout(Duration::from_secs(2), async {
            while queue_full_count < 8 {
                match done_rx.recv().await {
                    Some(Err(StoreError::QueueFull)) => queue_full_count += 1,
                    Some(Err(StoreError::Expired)) => expired_count += 1,
                    Some(Ok(())) => panic!("stalled storage write unexpectedly succeeded"),
                    Some(Err(other)) => panic!("unexpected stalled storage error: {other:?}"),
                    None => break,
                }
            }
        })
        .await
        .expect("expected 8 immediate QueueFull rejections once all 32 mutation slots saturated");
        assert_eq!(queue_full_count, 8);

        // Spawn 5 real independent PTYs (matching #1247's fixed-5-active-session workload)
        // via spawn_blocking so Tokio worker threads stay free, and measure key-to-echo latency
        // while the storage worker is completely stalled with a saturated mutation queue.
        let mut pty_handles = Vec::with_capacity(5);
        for pty_idx in 0..5usize {
            let cwd = dir.path().to_path_buf();
            pty_handles.push(tokio::task::spawn_blocking(move || -> Vec<f64> {
                let pair = portable_pty::native_pty_system()
                    .openpty(portable_pty::PtySize {
                        rows: 24,
                        cols: 80,
                        pixel_width: 0,
                        pixel_height: 0,
                    })
                    .unwrap();
                let mut cmd = portable_pty::CommandBuilder::new("/bin/cat");
                cmd.cwd(&cwd);
                let mut child = pair.slave.spawn_command(cmd).unwrap();
                drop(pair.slave);

                let mut reader = pair.master.try_clone_reader().unwrap();
                let mut writer = pair.master.take_writer().unwrap();
                let (byte_tx, byte_rx) = std::sync::mpsc::channel::<u8>();
                let reader_thread = std::thread::spawn(move || {
                    let mut buf = [0u8; 256];
                    while let Ok(n) = reader.read(&mut buf) {
                        if n == 0 {
                            break;
                        }
                        for &b in &buf[..n] {
                            if byte_tx.send(b).is_err() {
                                return;
                            }
                        }
                    }
                });

                let mut latencies_ms = Vec::with_capacity(40);
                for round in 0..40usize {
                    let marker = b'a' + ((pty_idx + round) % 26) as u8;
                    let start = Instant::now();
                    writer.write_all(&[marker, b'\n']).unwrap();
                    writer.flush().unwrap();
                    let deadline = Instant::now() + Duration::from_secs(2);
                    let mut echoed = false;
                    while Instant::now() < deadline {
                        if let Ok(ch) = byte_rx.recv_timeout(Duration::from_millis(50)) {
                            if ch == marker {
                                echoed = true;
                                break;
                            }
                        }
                    }
                    assert!(echoed, "PTY {pty_idx} round {round} failed to echo");
                    latencies_ms.push(start.elapsed().as_secs_f64() * 1000.0);
                }

                let _ = child.kill();
                let _ = child.wait();
                drop(writer);
                drop(pair.master);
                let _ = reader_thread.join();
                latencies_ms
            }));
        }

        let mut all_latencies_ms = Vec::with_capacity(200);
        for handle in pty_handles {
            all_latencies_ms.extend(handle.await.unwrap());
        }
        all_latencies_ms.sort_by(|a, b| a.total_cmp(b));
        let p95 = all_latencies_ms[((all_latencies_ms.len() as f64) * 0.95).ceil() as usize - 1];
        let p99 = all_latencies_ms[((all_latencies_ms.len() as f64) * 0.99).ceil() as usize - 1];
        assert_eq!(all_latencies_ms.len(), 200);
        assert!(
            p95 <= 200.0,
            "5-PTY echo p95 unexpectedly stalled during storage outage: p95={p95:.2}ms p99={p99:.2}ms"
        );

        // Keep pause_guard held until all 32 remaining queued writes visibly expire (zero silent
        // writes, zero fixed-sleep race).
        tokio::time::timeout(Duration::from_secs(10), async {
            while let Some(res) = done_rx.recv().await {
                match res {
                    Err(StoreError::QueueFull) => queue_full_count += 1,
                    Err(StoreError::Expired) => expired_count += 1,
                    Ok(()) => panic!("queued write succeeded while worker was paused"),
                    Err(other) => panic!("unexpected stalled storage error: {other:?}"),
                }
            }
        })
        .await
        .expect("remaining queued writes must expire while worker stays paused");
        for handle in queued_handles {
            handle.await.unwrap();
        }
        assert_eq!(queue_full_count, 8);
        assert_eq!(expired_count, 32);

        // Release stall and verify the worker stays healthy and accepts subsequent writes.
        drop(pause_guard);
        store
            .create(legacy_session_doc(
                "recovered-after-stall",
                "ended",
                RESTORE_AT,
                "Post-stall write",
                "worker recovered",
            ))
            .await
            .unwrap();
        assert!(store
            .get("recovered-after-stall".into())
            .await
            .unwrap()
            .is_some());
        store.close().await.unwrap();
    }

    #[test]
    fn integrated_724_tier_backup_restore_and_post_restore_queries_meet_budgets() {
        let scratch = tempfile::tempdir().unwrap();
        let report = run_integrated_backup_restore_scale_tier(
            scratch.path(),
            WORKSPACE,
            &SyntheticScaleConfig {
                history_count: 724,
                live_count: 5,
            },
            &QualificationRunConfig {
                reads_per_workload: 20,
                runs: 2,
            },
            !cfg!(debug_assertions),
        )
        .unwrap();

        assert_eq!(report.history_count, 724);
        assert_eq!(report.live_count, 5);
        assert!(report.sqlite_bytes > 0);
        assert!(report.bundle_entry_count >= 15);
        assert_eq!(report.restored_query_report.workloads.len(), 8);
        for w in &report.restored_query_report.workloads {
            assert_eq!(
                w.failures, 0,
                "post-restore 724 tier workload {} had failures: {:?}",
                w.name, w.failure_samples
            );
            assert!(
                w.max_encoded_bytes <= w.max_bytes_bound,
                "workload {} exceeded surface bound {}",
                w.name,
                w.max_bytes_bound
            );
            assert!(w.max_encoded_bytes <= HISTORY_PAGE_MAX_BYTES);
        }
        #[cfg(not(debug_assertions))]
        assert!(
            report.all_within_budget,
            "integrated 724 tier exceeded budget: {}",
            serde_json::to_string_pretty(&report).unwrap()
        );
    }

    #[test]
    #[ignore = "full 724/10k/100k integrated backup+restore+query qualification matrix (3 runs x 200 reads); run with --release --ignored --nocapture"]
    fn offline_integrated_724_10k_100k_backup_restore_and_query_matrix() {
        let scratch = tempfile::tempdir().unwrap();
        let mut reports = Vec::new();
        for history_count in [724usize, 10_000usize, 100_000usize] {
            let report = run_integrated_backup_restore_scale_tier(
                scratch.path(),
                WORKSPACE,
                &SyntheticScaleConfig {
                    history_count,
                    live_count: 5,
                },
                &QualificationRunConfig {
                    reads_per_workload: 200,
                    runs: 3,
                },
                true,
            )
            .unwrap();
            assert!(
                report.all_within_budget,
                "integrated matrix tier {history_count} exceeded budget: {}",
                serde_json::to_string_pretty(&report).unwrap()
            );
            reports.push(report);
        }
        println!("{}", serde_json::to_string_pretty(&reports).unwrap());
    }

    #[tokio::test]
    async fn unified_cutover_worker_protocol2_http_backup_restore_reopen_e2e() {
        use crate::http::session_history_handlers::{
            get_session_detail_with_availability, list_history, DetailHandlerState,
        };
        use crate::session_store::org_parity::EffectiveOrganizationLookup;
        use crate::session_store::SessionStore;
        use axum::{body::Body, http::Request, routing::get, Router};
        use http_body_util::BodyExt;
        use tower::ServiceExt;

        let ws_dir = tempfile::tempdir().unwrap();
        let backup_parent = tempfile::tempdir().unwrap();
        let restore_parent = tempfile::tempdir().unwrap();

        // 1. Seed Format-1 workspace and atomically activate Format-2 (schema-3).
        seed_rich_format1_workspace(ws_dir.path());
        let lease = Arc::new(WorkspaceLease::acquire(ws_dir.path()).unwrap());
        publish_staged_activation(&lease, ws_dir.path(), WORKSPACE, ACTIVATED_AT).unwrap();

        // 2. Open the activated Format-2 workspace directly through the unified schema-3 SessionStore worker.
        let store = Arc::new(
            SessionStore::open_activated_workspace(
                ws_dir.path().to_path_buf(),
                WORKSPACE.into(),
                Arc::clone(&lease),
            )
            .await
            .unwrap(),
        );

        // 3. Serve staged protocol-2 HTTP routes backed by the unified schema-3 SessionStore worker.
        let catalog: HarnessCatalog = {
            let builtins = crate::harness::definition::BuiltinDocument::parse(
                crate::harness::definition::EMBEDDED_BUILTINS,
            )
            .unwrap();
            let user = crate::harness::definition::HarnessUserDocument::default();
            let registry = crate::harness::registry::resolve_document(&builtins, &user).unwrap();
            Arc::new(std::sync::RwLock::new(Arc::new(registry)))
        };
        let resolver: Arc<dyn DetailAvailabilityResolver> =
            Arc::new(LocalDetailAvailabilityResolver::with_codex_probe(
                catalog.clone(),
                None,
                Arc::new(|_| SavedSessionProbe::Missing),
            ));
        let router = Router::new()
            .route("/sessions/history", get(list_history))
            .route("/sessions/:id", get(get_session_detail_with_availability))
            .with_state(DetailHandlerState {
                store: Arc::clone(&store),
                resolver,
            });

        let hist_resp = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/sessions/history?state=archived")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(hist_resp.status(), axum::http::StatusCode::OK);
        let hist_bytes = hist_resp.into_body().collect().await.unwrap().to_bytes();
        let hist_json: serde_json::Value = serde_json::from_slice(&hist_bytes).unwrap();
        let hist_ids: BTreeSet<String> = hist_json["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["id"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(
            hist_ids,
            BTreeSet::from(["s-fav-archived".into(), "s-old-archived".into()])
        );

        let detail_resp = router
            .oneshot(
                Request::builder()
                    .uri("/sessions/s-fav-archived")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(detail_resp.status(), axum::http::StatusCode::OK);
        let detail_bytes = detail_resp.into_body().collect().await.unwrap().to_bytes();
        let detail_json: serde_json::Value = serde_json::from_slice(&detail_bytes).unwrap();
        assert_eq!(detail_json["organization"]["state"], "archived");
        assert_eq!(detail_json["organization"]["revision"], "3");
        assert_eq!(detail_json["recorded"]["branch"], "feat/historical-branch");
        assert_eq!(detail_json["availability"]["replay"], "available");

        // 4. Exercise schema-3 worker mutations: Favorite, Restore, new session create, and
        //    backward-compatible Archive (preserving Favorite set earlier).
        let fav_rec = store
            .apply_organization_mutation(OrganizationMutation {
                id: "s-old-closed".into(),
                created_at: CREATED_OLD.into(),
                expected_revision: 0,
                now: BACKUP_AT.into(),
                intent: OrganizationMutationIntent::SetFavorited { favorited: true },
            })
            .await
            .unwrap();
        assert_eq!(fav_rec.revision, 1);
        assert!(fav_rec.favorited);

        // Legacy prepare_organization Archive on s-old-closed must preserve favorited=true.
        let prepared = store
            .prepare_organization(OrganizationMutation {
                id: "s-old-closed".into(),
                created_at: CREATED_OLD.into(),
                expected_revision: 1,
                now: CREATED_OLD.into(),
                intent: OrganizationMutationIntent::Archive { cleanup: None },
            })
            .unwrap();
        let lane = prepared.lane().unwrap().lock_owned().await;
        let (ticket, request) = prepared
            .enqueue(crate::session_store::RuntimeWriteResources::new(
                lane,
                Some(Arc::clone(&lease)),
            ))
            .unwrap();
        request.await.unwrap().grant().unwrap().execute().unwrap();
        let completion = ticket.finish().await.unwrap();
        assert!(matches!(
            completion.change,
            crate::session_store::OrganizationChange::Revision(ref rev) if rev == "2"
        ));

        // Verify effective_organization through worker preserves Favorite + archived state + worktree custody.
        let eff_closed = store
            .effective_organization("s-old-closed".into(), CREATED_OLD.into(), false)
            .await
            .unwrap();
        match eff_closed {
            EffectiveOrganizationLookup::Known(view) => {
                assert!(view.favorited);
                assert_eq!(view.revision, 2);
                assert_eq!(
                    view.effective_state,
                    crate::session_archive::SessionState::Archived
                );
                assert!(view.stored_archived_at.is_some());
            }
            other => panic!("expected Known effective org, got {other:?}"),
        }

        let eff_fav = store
            .effective_organization("s-fav-archived".into(), CREATED_OLD.into(), false)
            .await
            .unwrap();
        match eff_fav {
            EffectiveOrganizationLookup::Known(view) => {
                assert!(view.favorited);
                assert_eq!(view.revision, 3);
                assert!(view.managed_worktree_custody.is_some());
            }
            other => panic!("expected Known effective org, got {other:?}"),
        }

        // Create a new post-cutover session through the unified schema-3 worker.
        store
            .create(legacy_session_doc(
                "s-worker-created",
                "ended",
                ACTIVITY_RECENT,
                "Worker created session",
                "needle_worker_schema3_unified",
            ))
            .await
            .unwrap();

        // 5. Close worker cleanly while retaining the workspace lease, capture complete Format-2
        //    backup, restore into isolated workspace, and reopen via SessionStore::open_activated_workspace.
        store.close().await.unwrap();
        let backup = capture_workspace_backup(
            ws_dir.path(),
            WORKSPACE,
            &lease,
            backup_parent.path(),
            BackupPurpose::RecoverableWorkspace,
            BACKUP_AT,
        )
        .unwrap();
        let isolated = restore_parent.path().join("isolated-unified");
        restore_workspace_backup_isolated(&backup.bundle_dir, WORKSPACE, &isolated).unwrap();

        let restored_lease = Arc::new(WorkspaceLease::acquire(&isolated).unwrap());
        let reopened = Arc::new(
            SessionStore::open_activated_workspace(
                isolated.clone(),
                WORKSPACE.into(),
                Arc::clone(&restored_lease),
            )
            .await
            .unwrap(),
        );

        // Verify worker mutations, Favorite preservation, and HTTP search survived backup + restore.
        let reopened_router = Router::new()
            .route("/sessions/history", get(list_history))
            .with_state(Arc::clone(&reopened));
        let search_resp = reopened_router
            .oneshot(
                Request::builder()
                    .uri("/sessions/history?q=needle_worker_schema3_unified")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(search_resp.status(), axum::http::StatusCode::OK);
        let search_bytes = search_resp.into_body().collect().await.unwrap().to_bytes();
        let search_json: serde_json::Value = serde_json::from_slice(&search_bytes).unwrap();
        assert_eq!(search_json["rows"].as_array().unwrap().len(), 1);
        assert_eq!(search_json["rows"][0]["id"], "s-worker-created");

        let reopened_eff = reopened
            .effective_organization("s-old-closed".into(), CREATED_OLD.into(), false)
            .await
            .unwrap();
        match reopened_eff {
            EffectiveOrganizationLookup::Known(view) => {
                assert!(view.favorited);
                assert_eq!(view.revision, 2);
                assert_eq!(
                    view.effective_state,
                    crate::session_archive::SessionState::Archived
                );
            }
            other => panic!("expected Known effective org after restore, got {other:?}"),
        }
        reopened.close().await.unwrap();
    }

    #[tokio::test]
    async fn open_activated_workspace_fails_closed_on_unactivated_fenced_foreign_lease_and_bad_schema(
    ) {
        use crate::session_store::activation::RESTORE_FENCE_FILE;
        use crate::session_store::SessionStore;

        // 1. Clean Format-1 workspace is refused (Unavailable), never auto-creating SQLite.
        let f1_dir = tempfile::tempdir().unwrap();
        seed_rich_format1_workspace(f1_dir.path());
        let f1_lease = Arc::new(WorkspaceLease::acquire(f1_dir.path()).unwrap());
        assert!(matches!(
            SessionStore::open_activated_workspace(
                f1_dir.path().to_path_buf(),
                WORKSPACE.into(),
                Arc::clone(&f1_lease),
            )
            .await,
            Err(StoreError::Unavailable)
        ));
        assert!(!f1_dir.path().join(SESSION_STORE_DIR).exists());

        // 2. Foreign lease (bound to a different directory) is refused with Conflict.
        let active_dir = tempfile::tempdir().unwrap();
        seed_rich_format1_workspace(active_dir.path());
        let active_lease = Arc::new(WorkspaceLease::acquire(active_dir.path()).unwrap());
        publish_staged_activation(&active_lease, active_dir.path(), WORKSPACE, ACTIVATED_AT)
            .unwrap();
        assert!(matches!(
            SessionStore::open_activated_workspace(
                active_dir.path().to_path_buf(),
                WORKSPACE.into(),
                Arc::clone(&f1_lease),
            )
            .await,
            Err(StoreError::Conflict)
        ));

        // 3. Active restore-fence.json blocks opening (Unavailable).
        let fence_path = active_dir.path().join(RESTORE_FENCE_FILE);
        std::fs::write(&fence_path, b"{\"fenceVersion\":1}").unwrap();
        assert!(matches!(
            SessionStore::open_activated_workspace(
                active_dir.path().to_path_buf(),
                WORKSPACE.into(),
                Arc::clone(&active_lease),
            )
            .await,
            Err(StoreError::Unavailable)
        ));
        std::fs::remove_file(&fence_path).unwrap();

        // 4. Foreign workspace mismatch against valid format.json is refused with Conflict.
        assert!(matches!(
            SessionStore::open_activated_workspace(
                active_dir.path().to_path_buf(),
                "/foreign/workspace".into(),
                Arc::clone(&active_lease),
            )
            .await,
            Err(StoreError::Conflict)
        ));

        // 5. Reserved schema-2 database alongside valid format.json is refused with Unsupported.
        let db_path = active_dir
            .path()
            .join(SESSION_STORE_DIR)
            .join(FINAL_DATABASE_FILE);
        {
            let conn = rusqlite::Connection::open(&db_path).unwrap();
            conn.pragma_update(None, "user_version", 2_i64).unwrap();
            conn.execute("UPDATE store_header SET schema_version = 2", [])
                .unwrap();
        }
        assert!(matches!(
            SessionStore::open_activated_workspace(
                active_dir.path().to_path_buf(),
                WORKSPACE.into(),
                Arc::clone(&active_lease),
            )
            .await,
            Err(StoreError::Unsupported)
        ));

        // 6. Legacy schema-1 database whose user_version/schema_version were bumped to 3
        //    (missing schema-3 organization/favorited columns) is refused with Unsupported.
        std::fs::remove_file(&db_path).unwrap();
        crate::session_store::org_parity::create_legacy_schema_v1_fixture(&db_path, WORKSPACE);
        {
            let conn = rusqlite::Connection::open(&db_path).unwrap();
            conn.pragma_update(None, "user_version", 3_i64).unwrap();
            conn.execute("UPDATE store_header SET schema_version = 3", [])
                .unwrap();
        }
        assert!(matches!(
            SessionStore::open_activated_workspace(
                active_dir.path().to_path_buf(),
                WORKSPACE.into(),
                Arc::clone(&active_lease),
            )
            .await,
            Err(StoreError::Unsupported)
        ));
    }

    async fn activated_workspace() -> (tempfile::TempDir, Arc<WorkspaceLease>) {
        let dir = tempfile::tempdir().unwrap();
        seed_rich_format1_workspace(dir.path());
        let lease = Arc::new(WorkspaceLease::acquire(dir.path()).unwrap());
        publish_staged_activation(&lease, dir.path(), WORKSPACE, ACTIVATED_AT).unwrap();
        (dir, lease)
    }

    #[tokio::test]
    async fn activated_open_recovers_interrupted_transactions_only_after_marker_and_fence_checks() {
        use crate::session_store::activation::RESTORE_FENCE_FILE;
        use crate::session_store::SessionStore;

        let (dir, lease) = activated_workspace().await;
        let db_path = dir.path().join(SESSION_STORE_DIR).join(FINAL_DATABASE_FILE);
        let journal_path = dir.path().join(SESSION_STORE_DIR).join("v1.sqlite-journal");
        let committed = std::fs::read(&db_path).unwrap();
        let open = || {
            SessionStore::open_activated_workspace(
                dir.path().to_path_buf(),
                WORKSPACE.into(),
                Arc::clone(&lease),
            )
        };

        // Freeze the files a crash would leave once SQLite has begun overwriting pages.
        let (torn, hot_journal) = {
            let conn = rusqlite::Connection::open(&db_path).unwrap();
            conn.pragma_update(None, "journal_mode", "DELETE").unwrap();
            conn.pragma_update(None, "synchronous", "EXTRA").unwrap();
            conn.pragma_update(None, "cache_size", 1).unwrap();
            conn.execute_batch(
                "BEGIN IMMEDIATE; UPDATE sessions SET title='uncommitted';
                 CREATE TABLE spill(value BLOB);
                 WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<200)
                 INSERT INTO spill SELECT randomblob(4000) FROM n;",
            )
            .unwrap();
            let files = (
                std::fs::read(&db_path).unwrap(),
                std::fs::read(&journal_path).unwrap(),
            );
            conn.execute_batch("ROLLBACK").unwrap();
            files
        };
        assert_ne!(torn, committed);
        assert_ne!(hot_journal[0], 0, "journal header must have been synced");
        let crash = |journal: &[u8], db: &[u8]| {
            std::fs::write(&db_path, db).unwrap();
            std::fs::write(&journal_path, journal).unwrap();
        };

        // A restore fence or a foreign marker leaves the evidence untouched.
        crash(&hot_journal, &torn);
        assert!(matches!(
            assess_maintenance_recovery(dir.path(), WORKSPACE),
            MaintenanceRecoveryAssessment::RecoverableByOpening { .. }
        ));
        assert!(discard_owned_staging(&lease, dir.path(), WORKSPACE).is_err());
        let fence = dir.path().join(RESTORE_FENCE_FILE);
        std::fs::write(&fence, b"{\"fenceVersion\":1}").unwrap();
        assert!(matches!(open().await, Err(StoreError::Unavailable)));
        std::fs::remove_file(&fence).unwrap();
        assert!(SessionStore::open_activated_workspace(
            dir.path().to_path_buf(),
            "/foreign/workspace".into(),
            Arc::clone(&lease),
        )
        .await
        .is_err());
        // Any other unexpected file still needs maintenance, even beside a journal.
        let stray = dir.path().join(SESSION_STORE_DIR).join("staging.sqlite");
        std::fs::write(&stray, b"stray").unwrap();
        assert!(matches!(open().await, Err(StoreError::Unavailable)));
        assert!(matches!(
            assess_maintenance_recovery(dir.path(), WORKSPACE),
            MaintenanceRecoveryAssessment::RequiresBackupRestore { .. }
        ));
        std::fs::remove_file(&stray).unwrap();
        assert_eq!(std::fs::read(&journal_path).unwrap(), hot_journal);
        assert_eq!(std::fs::read(&db_path).unwrap(), torn);

        // Hot journal: rolled back. Empty or unsynced header: the database was never touched.
        for (journal, db) in [
            (hot_journal.as_slice(), torn.as_slice()),
            (&[][..], committed.as_slice()),
            (&[0; 512][..], committed.as_slice()),
        ] {
            crash(journal, db);
            let store = open().await.unwrap();
            store.close().await.unwrap();
            assert!(!journal_path.exists());
            let conn = rusqlite::Connection::open(&db_path).unwrap();
            let leaked: i64 = conn
                .query_row(
                    "SELECT (SELECT COUNT(*) FROM sessions WHERE title='uncommitted')
                          + (SELECT COUNT(*) FROM sqlite_schema WHERE name='spill')",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(leaked, 0);
        }

        // A symlinked journal is never followed.
        #[cfg(unix)]
        {
            let outside = dir.path().join("outside-journal");
            std::fs::write(&outside, &hot_journal).unwrap();
            std::os::unix::fs::symlink(&outside, &journal_path).unwrap();
            assert!(matches!(open().await, Err(StoreError::Unavailable)));
            assert_eq!(std::fs::read(&outside).unwrap(), hot_journal);
            // Nor is one that another path still owns.
            std::fs::remove_file(&journal_path).unwrap();
            std::fs::hard_link(&outside, &journal_path).unwrap();
            assert!(matches!(open().await, Err(StoreError::Unavailable)));
            assert!(matches!(
                assess_maintenance_recovery(dir.path(), WORKSPACE),
                MaintenanceRecoveryAssessment::RequiresBackupRestore { .. }
            ));
            assert_eq!(std::fs::read(&outside).unwrap(), hot_journal);
        }
    }

    #[tokio::test]
    async fn worker_cleanup_stages_survive_backup_without_completing_manual_delete() {
        use crate::session_store::{CleanupStatus, SessionStore};

        let (dir, lease) = activated_workspace().await;
        let db_path = dir.path().join(SESSION_STORE_DIR).join(FINAL_DATABASE_FILE);
        let backups = tempfile::tempdir().unwrap();
        let store = SessionStore::open_activated_workspace(
            dir.path().to_path_buf(),
            WORKSPACE.into(),
            Arc::clone(&lease),
        )
        .await
        .unwrap();
        store
            .begin_delete(
                "s-old-closed".into(),
                CREATED_OLD.into(),
                "1".into(),
                "0".into(),
            )
            .await
            .unwrap();
        // Admission settled custody. Then replay, workflow, images, settings and
        // recommendations, as the owner records them.
        let mut progress = DELETE_PROGRESS_WORKTREE_SETTLED;
        for stage in [0x01, 0x02, 0x04, 0x08, 0x10] {
            progress |= stage;
            store
                .deletion_progress("s-old-closed".into(), CREATED_OLD.into(), progress)
                .await
                .unwrap();
            assert_eq!(store.cleanup_status().await, CleanupStatus::Pending);
        }
        store.close().await.unwrap();

        capture_workspace_backup(
            dir.path(),
            WORKSPACE,
            &lease,
            backups.path(),
            BackupPurpose::RecoverableWorkspace,
            BACKUP_AT,
        )
        .unwrap();

        let mut parity = SchemaV3ParityStore::open(&db_path, WORKSPACE).unwrap();
        // Recording the last stage never completes the job by itself.
        assert_eq!(
            list_pending_deletions(&parity, 10).unwrap()[0].progress,
            progress
        );
        complete_manual_delete(&mut parity, "s-old-closed", CREATED_OLD).unwrap();
    }
}
