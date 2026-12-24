//! Recovery discovery only: a page or record never grants external cleanup.
use super::*;
use serde::Serialize;
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, Serialize)]
pub(crate) struct DeletionCursor {
    epoch: String,
    workspace: String,
    id: String,
}
#[derive(Debug, Serialize)]
pub(crate) struct DeletionJob {
    pub(crate) id: String,
    pub(crate) created_at: String,
    pub(crate) progress: u8,
}
#[derive(Debug, Serialize)]
pub(crate) struct DeletionPage {
    pub(crate) jobs: Vec<DeletionJob>,
    pub(crate) cursor: Option<DeletionCursor>,
}
/// Identification only: construction requires an exact SQL tombstone/header read.
/// Deliberately not Deserialize; journal bytes cannot mint a selected SQL identity.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SqlDeletionIdentity {
    database_epoch: String,
    workspace_sha256: String,
    session_id: String,
    created_at: String,
}
impl SqlDeletionIdentity {
    pub(super) fn matches_scope(&self, epoch: &str, workspace: &str) -> bool {
        self.database_epoch == epoch
            && self.workspace_sha256 == hex::encode(Sha256::digest(workspace.as_bytes()))
    }
    pub(super) fn created_at(&self) -> &str {
        &self.created_at
    }

    pub(crate) fn session_id(&self) -> &str {
        &self.session_id
    }
    pub(crate) fn journal_name(&self) -> String {
        let mut hash = Sha256::new();
        hash.update(b"orkworks/sql-recommendation-delete/v1\0");
        for field in [
            &self.database_epoch,
            &self.workspace_sha256,
            &self.session_id,
            &self.created_at,
        ] {
            // Private construction bounds these UTF-8 values to at most 256 bytes.
            hash.update((field.len() as u32).to_be_bytes());
            hash.update(field.as_bytes());
        }
        format!("sql-delete-v1-{}", hex::encode(hash.finalize()))
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct DeletionRecord {
    pub(crate) identity: SqlDeletionIdentity,
    pub(crate) job: DeletionJob,
    pub(crate) document: serde_json::Value,
}
fn valid_identity(id: &str, created: &str) -> bool {
    !id.is_empty()
        && id.len() <= 256
        && !created.is_empty()
        && created.len() <= 256
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
}
/// Workspace journal evidence only. No variant certifies erasure or permits retry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CleanupStatus {
    NoRecordedJob,
    Pending,
    Unavailable,
}

impl Database {
    pub(super) fn cleanup_status(&self, original: &OpeningIdentity) -> Result<CleanupStatus> {
        let _budget = queries::ReadBudget::new(&self.conn);
        let tx = self.conn.unchecked_transaction()?;
        if self.opening_identity()? != *original {
            return Err(StoreError::Conflict);
        }
        // A single bound job establishes pending work. Do not load a session
        // document, enumerate the queue or infer completion from progress bits.
        let first: Option<(String, String, u8, Option<i64>)> = tx
            .query_row(
                "SELECT j.id,j.created_at,j.progress,s.deleted FROM deletion_jobs j
             LEFT JOIN sessions s ON s.id=j.id AND s.created_at=j.created_at
             ORDER BY j.id LIMIT 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()?;
        let status = match first {
            None => CleanupStatus::NoRecordedJob,
            Some((id, created, progress, Some(1)))
                if valid_identity(&id, &created)
                    && progress & !org_parity_protection::DELETE_PROGRESS_ALL_REQUIRED == 0 =>
            {
                CleanupStatus::Pending
            }
            _ => return Err(StoreError::Corrupt),
        };
        tx.commit()?;
        Ok(status)
    }

    /// Remove an exact fully settled job with its tombstone. The caller owns the
    /// external gates; a missing stage bit or a changed scope refuses here. The
    /// custody row goes too, so a worktree still on disk is returned.
    pub(super) fn complete_delete(
        &mut self,
        original: &SqlDeletionIdentity,
    ) -> Result<Option<crate::session_archive::ManagedWorktreeRecord>> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (epoch, stored): (String, String) = tx.query_row(
            "SELECT epoch,workspace FROM store_header WHERE singleton=1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if stored != self.workspace || !original.matches_scope(&epoch, &stored) {
            return Err(StoreError::Conflict);
        }
        let preserved = org_parity::decode_organization_row_on_conn(
            &tx,
            original.session_id(),
            original.created_at(),
        )?
        .and_then(|organization| organization.managed_worktree)
        .filter(|worktree| worktree.cleanup_status.protects_from_deletion());
        org_parity_protection::complete_manual_delete_in(
            &tx,
            original.session_id(),
            original.created_at(),
        )?;
        tx.commit()?;
        self.record_committed_write();
        Ok(preserved)
    }

    /// Mark only Workflow completion, against the original scope and exact job.
    /// Read-modify-write preserves any same-job stage bits advanced meanwhile.
    pub(super) fn record_workflow_cleanup(&mut self, original: &SqlDeletionIdentity) -> Result<u8> {
        let workspace = &self.workspace;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (epoch, stored): (String, String) = tx.query_row(
            "SELECT epoch,workspace FROM store_header WHERE singleton=1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if stored != *workspace || !original.matches_scope(&epoch, &stored) {
            return Err(StoreError::Conflict);
        }
        let progress:Option<u8>=tx.query_row(
            "SELECT j.progress FROM deletion_jobs j JOIN sessions s ON s.id=j.id AND s.created_at=j.created_at WHERE j.id=?1 AND j.created_at=?2 AND s.deleted=1",
            rusqlite::params![original.session_id(),original.created_at()],|r|r.get(0)).optional()?;
        let progress =
            progress.ok_or(StoreError::Conflict)? | org_parity_protection::DELETE_PROGRESS_WORKFLOW;
        let document =
            read_document(&tx, original.session_id(), true)?.ok_or(StoreError::Conflict)?;
        let record: crate::metadata::session_transactions::RevisionedSession =
            serde_json::from_value(document)?;
        if record.metadata.id != original.session_id()
            || record.metadata.created_at != original.created_at()
            || recorded_state(&record.metadata) != "closed"
        {
            return Err(StoreError::Conflict);
        }
        tx.execute(
            "UPDATE deletion_jobs SET progress=?3 WHERE id=?1 AND created_at=?2",
            rusqlite::params![original.session_id(), original.created_at(), progress],
        )?;
        tx.commit()?;
        self.record_committed_write();
        Ok(progress)
    }
    // Keyset discovery is intentionally not a snapshot. Completion does not
    // invalidate continuation; restart from None for a new pass to find jobs
    // inserted behind the cursor. Every effect still needs its original owner.
    pub(super) fn pending_deletions(
        &self,
        after: Option<DeletionCursor>,
        limit: usize,
    ) -> Result<DeletionPage> {
        if !(1..=100).contains(&limit) {
            return Err(StoreError::Invalid("invalid deletion page limit".into()));
        }
        let _budget = queries::ReadBudget::new(&self.conn);
        let tx = self.conn.unchecked_transaction()?;
        let (epoch, workspace): (String, String) = tx.query_row(
            "SELECT epoch,workspace FROM store_header WHERE singleton=1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if uuid::Uuid::parse_str(&epoch).is_err() {
            return Err(StoreError::Corrupt);
        }
        let workspace = hex::encode(Sha256::digest(workspace.as_bytes()));
        if let Some(c) = &after {
            if c.epoch != epoch || c.workspace != workspace || !valid_identity(&c.id, "cursor") {
                return Err(StoreError::Conflict);
            }
        }
        let predicate = if after.is_some() {
            "j.id>?1"
        } else {
            "j.id>=?1"
        };
        let sql = format!("SELECT j.id,j.created_at,j.progress,s.deleted FROM deletion_jobs j LEFT JOIN sessions s ON s.id=j.id AND s.created_at=j.created_at WHERE {predicate} ORDER BY j.id LIMIT ?2");
        let mut statement = tx.prepare(&sql)?;
        let mut rows = statement.query(rusqlite::params![
            after.as_ref().map(|c| c.id.as_str()).unwrap_or(""),
            (limit + 1) as i64
        ])?;
        let mut jobs = Vec::with_capacity(limit);
        let mut more = false;
        while let Some(row) = rows.next()? {
            let job = DeletionJob {
                id: row.get(0)?,
                created_at: row.get(1)?,
                progress: row.get(2)?,
            };
            if row.get::<_, Option<i64>>(3)? != Some(1) || !valid_identity(&job.id, &job.created_at)
            {
                return Err(StoreError::Corrupt);
            }
            if jobs.len() == limit {
                more = true;
                break;
            }
            jobs.push(job);
        }
        let cursor = if more {
            Some(DeletionCursor {
                epoch,
                workspace,
                id: jobs.last().ok_or(StoreError::Corrupt)?.id.clone(),
            })
        } else {
            None
        };
        drop(rows);
        drop(statement);
        tx.commit()?;
        let page = DeletionPage { jobs, cursor };
        if serde_json::to_vec(&page)?.len() > 256 * 1024 {
            return Err(StoreError::TooLarge);
        }
        Ok(page)
    }
    pub(super) fn deletion_record(
        &self,
        id: &str,
        created: &str,
    ) -> Result<Option<DeletionRecord>> {
        if !valid_identity(id, created) {
            return Err(StoreError::Invalid("invalid creation identity".into()));
        }
        let _budget = queries::ReadBudget::new(&self.conn);
        let tx = self.conn.unchecked_transaction()?;
        let job: Option<(u8, Option<i64>)> = tx.query_row(
            "SELECT j.progress,s.deleted FROM deletion_jobs j LEFT JOIN sessions s ON s.id=j.id AND s.created_at=j.created_at WHERE j.id=?1 AND j.created_at=?2",
            rusqlite::params![id, created], |r| Ok((r.get(0)?, r.get(1)?)),
        ).optional()?;
        let Some((progress, deleted)) = job else {
            return Ok(None);
        };
        if deleted != Some(1) {
            return Err(StoreError::Corrupt);
        }
        let document = read_document(&tx, id, true)?.ok_or(StoreError::Corrupt)?;
        let record: crate::metadata::session_transactions::RevisionedSession =
            serde_json::from_value(document.clone())?;
        if record.metadata.created_at != created || recorded_state(&record.metadata) != "closed" {
            return Err(StoreError::Corrupt);
        }
        let (epoch, workspace): (String, String) = tx
            .query_row(
                "SELECT epoch,workspace FROM store_header WHERE singleton=1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .ok_or(StoreError::Corrupt)?;
        if workspace != self.workspace {
            return Err(StoreError::Conflict);
        }
        if uuid::Uuid::parse_str(&epoch)
            .map_err(|_| StoreError::Corrupt)?
            .to_string()
            != epoch
        {
            return Err(StoreError::Corrupt);
        }
        let identity = SqlDeletionIdentity {
            database_epoch: epoch,
            workspace_sha256: hex::encode(Sha256::digest(workspace.as_bytes())),
            session_id: id.into(),
            created_at: created.into(),
        };
        tx.commit()?;
        let record = DeletionRecord {
            identity,
            job: DeletionJob {
                id: id.into(),
                created_at: created.into(),
                progress,
            },
            document,
        };
        if serde_json::to_vec(&record)?.len() > MAX_RECORD + 4096 {
            return Err(StoreError::TooLarge);
        }
        Ok(Some(record))
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::closed_document;
    use super::super::*;
    const CREATED: &str = "2026-01-01T00:00:00Z";

    fn tombstone(db: &mut Database, id: &str) {
        db.insert(closed_document(id)).unwrap();
        db.begin_delete(testing_delete_request(id, CREATED, "0", "0"))
            .unwrap();
    }

    #[tokio::test]
    async fn cleanup_status_survives_hidden_session_and_two_restarts_without_advancing() {
        use super::CleanupStatus::*;
        use org_parity_protection::{
            DELETE_PROGRESS_ALL_REQUIRED, DELETE_PROGRESS_WORKTREE_SETTLED,
        };
        let dir = tempfile::tempdir().unwrap();
        let mut store = SessionStore::initialize(dir.path().into(), "/workspace".into())
            .await
            .unwrap();
        assert_eq!(store.cleanup_status().await, NoRecordedJob);
        store.create(closed_document("pending")).await.unwrap();
        store
            .begin_delete("pending".into(), CREATED.into(), "1".into(), "0".into())
            .await
            .unwrap();
        assert_eq!(store.cleanup_status().await, Pending);
        store
            .deletion_progress(
                "pending".into(),
                CREATED.into(),
                DELETE_PROGRESS_WORKTREE_SETTLED,
            )
            .await
            .unwrap();
        for _ in 0..2 {
            store.close().await.unwrap();
            assert_eq!(store.cleanup_status().await, Unavailable);
            store = SessionStore::open(dir.path().into(), "/workspace".into())
                .await
                .unwrap();
            assert!(store.get("pending".into()).await.unwrap().is_none());
            assert_eq!(store.cleanup_status().await, Pending);
            let page = store.pending_deletions(None, 1).await.unwrap();
            assert_eq!(page.jobs[0].progress, DELETE_PROGRESS_WORKTREE_SETTLED);
        }
        store
            .deletion_progress(
                "pending".into(),
                CREATED.into(),
                DELETE_PROGRESS_ALL_REQUIRED,
            )
            .await
            .unwrap();
        assert_eq!(store.cleanup_status().await, Pending);
        store
            .testing_finish_deletion("pending".into(), CREATED.into())
            .await
            .unwrap();
        assert_eq!(store.cleanup_status().await, NoRecordedJob);
        store.close().await.unwrap();
    }

    #[tokio::test]
    async fn cleanup_status_rejects_unbound_jobs_and_changed_empty_store() {
        use super::CleanupStatus::*;
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::initialize(dir.path().into(), "/workspace".into())
            .await
            .unwrap();
        store.create(closed_document("pending")).await.unwrap();
        store
            .begin_delete("pending".into(), CREATED.into(), "1".into(), "0".into())
            .await
            .unwrap();
        let conn = rusqlite::Connection::open(dir.path().join("session-store/v1.sqlite")).unwrap();
        conn.execute("UPDATE deletion_jobs SET progress=128", [])
            .unwrap();
        assert_eq!(store.cleanup_status().await, Unavailable);
        conn.execute_batch("UPDATE deletion_jobs SET progress=0; UPDATE sessions SET deleted=0;")
            .unwrap();
        assert_eq!(store.cleanup_status().await, Unavailable);
        conn.execute_batch(
            "DELETE FROM deletion_jobs; UPDATE store_header SET workspace='/other';",
        )
        .unwrap();
        assert_eq!(store.cleanup_status().await, Unavailable);
        conn.execute("UPDATE store_header SET workspace='/workspace',epoch='12345678-1234-4234-8234-123456789abc'", []).unwrap();
        assert_eq!(store.cleanup_status().await, Unavailable);
        store.close().await.unwrap();
    }

    #[test]
    fn selected_identity_binds_header_and_creation_and_survives_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v1.sqlite");
        let mut db = Database::create(&path, "/workspace").unwrap();
        tombstone(&mut db, "pending");
        db.conn
            .execute(
                "UPDATE store_header SET epoch='12345678-1234-4234-8234-123456789abc'",
                [],
            )
            .unwrap();
        let selected = db.deletion_record("pending", CREATED).unwrap().unwrap();
        assert_eq!(
            serde_json::to_value(&selected.identity).unwrap(),
            serde_json::json!({
                "databaseEpoch":"12345678-1234-4234-8234-123456789abc",
                "workspaceSha256":"c52ddf65534b7b46035084358ab7902be4bfef220bdb503ac7039cc861905b05",
                "sessionId":"pending", "createdAt":CREATED
            })
        );
        assert_eq!(
            selected.identity.journal_name(),
            "sql-delete-v1-b47b479b96e9e4f461380776d59519029ef4270108905cdb28c0c35d26fe92a7"
        );
        drop(db);
        let db = Database::open(&path, "/workspace").unwrap();
        assert_eq!(
            selected.identity,
            db.deletion_record("pending", CREATED)
                .unwrap()
                .unwrap()
                .identity
        );
        assert!(db.deletion_record("pending", "other").unwrap().is_none());
        assert!(db.deletion_record("missing", CREATED).unwrap().is_none());
        let mut other = Database::create(&dir.path().join("other.sqlite"), "/workspace").unwrap();
        tombstone(&mut other, "pending");
        assert_ne!(
            selected.identity,
            other
                .deletion_record("pending", CREATED)
                .unwrap()
                .unwrap()
                .identity
        );
    }

    #[test]
    fn selected_identity_uses_utf8_byte_lengths_in_literal_name_vector() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Database::create(&dir.path().join("v1.sqlite"), "/ø/工作").unwrap();
        let mut value = closed_document("pending");
        value["createdAt"] = serde_json::json!("é🙂");
        db.insert(value).unwrap();
        db.begin_delete(testing_delete_request("pending", "é🙂", "0", "0"))
            .unwrap();
        db.conn
            .execute(
                "UPDATE store_header SET epoch='12345678-1234-4234-8234-123456789abc'",
                [],
            )
            .unwrap();
        let selected = db.deletion_record("pending", "é🙂").unwrap().unwrap();
        assert_eq!(
            selected.identity.journal_name(),
            "sql-delete-v1-aa386cd9d0afe0af7ac27b550672a368db4102edd924d3e200fbd3ece033f8bf"
        );
    }

    #[test]
    fn selected_identity_rejects_noncanonical_epoch_without_rewriting_header() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Database::create(&dir.path().join("v1.sqlite"), "/workspace").unwrap();
        tombstone(&mut db, "pending");
        for epoch in [
            "12345678-1234-4234-8234-123456789ABC",
            "12345678123442348234123456789abc",
            "{12345678-1234-4234-8234-123456789abc}",
            "invalid",
        ] {
            db.conn
                .execute("UPDATE store_header SET epoch=?1", [epoch])
                .unwrap();
            assert!(
                matches!(
                    db.deletion_record("pending", CREATED),
                    Err(StoreError::Corrupt)
                ),
                "{epoch}"
            );
            assert_eq!(
                db.conn
                    .query_row("SELECT epoch FROM store_header", [], |r| r
                        .get::<_, String>(0))
                    .unwrap(),
                epoch
            );
        }
    }

    #[test]
    fn selected_identity_rejects_changed_workspace_and_leaves_job_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Database::create(&dir.path().join("v1.sqlite"), "/workspace").unwrap();
        tombstone(&mut db, "pending");
        db.conn
            .execute("UPDATE store_header SET workspace='/foreign'", [])
            .unwrap();
        assert!(matches!(
            db.deletion_record("pending", CREATED),
            Err(StoreError::Conflict)
        ));
        assert_eq!(
            db.conn
                .query_row(
                    "SELECT progress FROM deletion_jobs WHERE id='pending'",
                    [],
                    |r| r.get::<_, u8>(0)
                )
                .unwrap(),
            32
        );
    }

    #[test]
    fn recovery_reopens_progress_without_resurrecting_hidden_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v1.sqlite");
        let mut db = Database::create(&path, "/workspace").unwrap();
        tombstone(&mut db, "pending");
        db.deletion_progress("pending", CREATED, 37).unwrap();
        drop(db);
        let db = Database::open(&path, "/workspace").unwrap();
        let page = db.pending_deletions(None, 50).unwrap();
        assert!(page.cursor.is_none());
        assert_eq!(page.jobs.len(), 1);
        assert_eq!(page.jobs[0].id, "pending");
        assert_eq!(page.jobs[0].created_at, CREATED);
        assert_eq!(page.jobs[0].progress, 37);
        let selected = db.deletion_record("pending", CREATED).unwrap().unwrap();
        assert_eq!(selected.job.progress, 37);
        assert_eq!(selected.document["futureExtension"]["nested"][2], "keep");
        assert!(db.get("pending").unwrap().is_none());
        assert!(db.organization_state("pending").unwrap().is_none());
        assert!(db.exists(&["pending".into()]).unwrap().is_empty());
        assert!(db.history(HistoryQuery::default()).unwrap().rows.is_empty());
        for stage in [RetentionStage::Archive, RetentionStage::Delete] {
            let query = RetentionQuery {
                stage,
                before: i64::MAX,
                after: None,
                limit: 100,
            };
            assert!(db.retention(&query).unwrap().is_empty());
        }
    }

    #[test]
    fn recovery_pages_survive_completion_and_reopen_but_reject_another_store() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v1.sqlite");
        let mut db = Database::create(&path, "/workspace").unwrap();
        for id in ["a", "b", "c"] {
            tombstone(&mut db, id);
        }
        let first = db.pending_deletions(None, 1).unwrap();
        assert_eq!(first.jobs[0].id, "a");
        let cursor = first.cursor.unwrap();
        // This insertion sorts behind the traversal and needs a new pass.
        tombstone(&mut db, "0");
        db.testing_finish_deletion("a", CREATED).unwrap();
        drop(db);
        let mut db = Database::open(&path, "/workspace").unwrap();
        let next = db.pending_deletions(Some(cursor.clone()), 1).unwrap();
        assert_eq!(next.jobs[0].id, "b");
        db.testing_finish_deletion("b", CREATED).unwrap();
        let last = db.pending_deletions(next.cursor, 1).unwrap();
        assert_eq!(last.jobs[0].id, "c");
        assert!(last.cursor.is_none());
        let restarted = db.pending_deletions(None, 1).unwrap();
        assert_eq!(restarted.jobs[0].id, "0");
        let other = Database::create(&dir.path().join("other.sqlite"), "/workspace").unwrap();
        assert!(matches!(
            other.pending_deletions(Some(cursor), 1),
            Err(StoreError::Conflict)
        ));
        for limit in [0, 101, usize::MAX] {
            assert!(matches!(
                db.pending_deletions(None, limit),
                Err(StoreError::Invalid(_))
            ));
        }
    }

    #[test]
    fn recovery_selected_read_is_exact_and_does_not_adopt_reused_identity() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Database::create(&dir.path().join("v1.sqlite"), "/workspace").unwrap();
        tombstone(&mut db, "reused");
        assert!(db.deletion_record("reused", "other").unwrap().is_none());
        assert!(db.deletion_record("missing", CREATED).unwrap().is_none());
        db.testing_finish_deletion("reused", CREATED).unwrap();
        let mut replacement = closed_document("reused");
        replacement["createdAt"] = serde_json::json!("2026-02-01T00:00:00Z");
        db.insert(replacement).unwrap();
        assert!(db.deletion_record("reused", CREATED).unwrap().is_none());
        assert!(db
            .deletion_record("reused", "2026-02-01T00:00:00Z")
            .unwrap()
            .is_none());
        db.begin_delete(testing_delete_request(
            "reused",
            "2026-02-01T00:00:00Z",
            "0",
            "0",
        ))
        .unwrap();
        assert!(db.deletion_record("reused", CREATED).unwrap().is_none());
        assert!(db
            .deletion_record("reused", "2026-02-01T00:00:00Z")
            .unwrap()
            .is_some());
    }

    #[test]
    fn recovery_reports_inconsistent_jobs_and_canonical_identity() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Database::create(&dir.path().join("v1.sqlite"), "/workspace").unwrap();
        tombstone(&mut db, "broken");
        db.conn
            .execute("UPDATE sessions SET deleted=0 WHERE id='broken'", [])
            .unwrap();
        assert!(matches!(
            db.pending_deletions(None, 1),
            Err(StoreError::Corrupt)
        ));
        assert!(matches!(
            db.deletion_record("broken", CREATED),
            Err(StoreError::Corrupt)
        ));
        db.conn.execute("UPDATE sessions SET deleted=1,metadata=json_set(metadata,'$.createdAt','other') WHERE id='broken'", []).unwrap();
        assert!(matches!(
            db.deletion_record("broken", CREATED),
            Err(StoreError::Corrupt)
        ));
        db.conn.pragma_update(None, "foreign_keys", false).unwrap();
        db.conn
            .execute("DELETE FROM sessions WHERE id='broken'", [])
            .unwrap();
        assert!(matches!(
            db.pending_deletions(None, 1),
            Err(StoreError::Corrupt)
        ));
        assert!(matches!(
            db.deletion_record("broken", CREATED),
            Err(StoreError::Corrupt)
        ));
    }

    #[tokio::test]
    async fn recovery_worker_exposes_tombstones_after_close_and_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::initialize(dir.path().into(), "/workspace".into())
            .await
            .unwrap();
        store.create(closed_document("pending")).await.unwrap();
        store
            .begin_delete("pending".into(), CREATED.into(), "1".into(), "0".into())
            .await
            .unwrap();
        store
            .deletion_progress("pending".into(), CREATED.into(), 35)
            .await
            .unwrap();
        store.close().await.unwrap();
        let store = SessionStore::open(dir.path().into(), "/workspace".into())
            .await
            .unwrap();
        let page = store.pending_deletions(None, 1).await.unwrap();
        assert_eq!(page.jobs[0].progress, 35);
        assert_eq!(
            store
                .deletion_record("pending".into(), CREATED.into())
                .await
                .unwrap()
                .unwrap()
                .job
                .progress,
            35
        );
        store.close().await.unwrap();
        assert!(matches!(
            store.pending_deletions(None, 1).await,
            Err(StoreError::Unavailable)
        ));
    }
    #[test]
    fn recovery_bounds_maximum_escaped_pages_and_selected_payloads() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Database::create(&dir.path().join("v1.sqlite"), "/workspace").unwrap();
        let created = "\u{1}".repeat(256);
        for n in 0..101 {
            let id = format!("{n:03}{}", "x".repeat(253));
            let mut value = closed_document(&id);
            value["createdAt"] = serde_json::json!(created);
            if n == 0 {
                value["futureExtension"] = serde_json::json!("x".repeat(MAX_RECORD - 10000));
            }
            db.insert(value).unwrap();
            db.begin_delete(testing_delete_request(&id, &created, "0", "0"))
                .unwrap();
        }
        let page = db.pending_deletions(None, 100).unwrap();
        assert_eq!(page.jobs.len(), 100);
        assert!(page.cursor.is_some());
        assert!(serde_json::to_vec(&page).unwrap().len() < 256 * 1024);
        let record = db
            .deletion_record(&page.jobs[0].id, &created)
            .unwrap()
            .unwrap();
        assert_eq!(
            record.document["futureExtension"].as_str().unwrap().len(),
            MAX_RECORD - 10000
        );
        assert!(serde_json::to_vec(&record).unwrap().len() < MAX_RECORD + 4096);
        assert_eq!(
            db.pending_deletions(page.cursor, 100).unwrap().jobs.len(),
            1
        );
    }

    #[test]
    fn recovery_pages_seek_the_job_index_without_reading_session_payloads() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Database::create(&dir.path().join("v1.sqlite"), "/workspace").unwrap();
        let mut statement = db.conn.prepare("EXPLAIN QUERY PLAN SELECT j.id,j.created_at,j.progress,s.deleted FROM deletion_jobs j LEFT JOIN sessions s ON s.id=j.id AND s.created_at=j.created_at WHERE j.id>?1 ORDER BY j.id LIMIT ?2").unwrap();
        let plan = statement
            .query_map(rusqlite::params!["a", 101], |r| r.get::<_, String>(3))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap()
            .join("\n");
        assert!(plan.contains("SEARCH j USING INDEX"), "{plan}");
        assert!(plan.contains("SEARCH s USING INDEX"), "{plan}");
        assert!(!plan.contains("TEMP B-TREE"), "{plan}");
        drop(statement);
        // Deny any canonical payload read. Discovery must still work; selected
        // reads are the only recovery operation allowed to load that payload.
        db.conn
            .authorizer(Some(|ctx: rusqlite::hooks::AuthContext<'_>| {
                if matches!(
                    ctx.action,
                    rusqlite::hooks::AuthAction::Read {
                        table_name: "sessions",
                        column_name: "metadata"
                    }
                ) {
                    rusqlite::hooks::Authorization::Deny
                } else {
                    rusqlite::hooks::Authorization::Allow
                }
            }))
            .unwrap();
        assert!(db.pending_deletions(None, 100).unwrap().jobs.is_empty());
    }
    #[test]
    fn recovery_busy_is_an_error_and_preserves_the_pending_job() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v1.sqlite");
        let mut db = Database::create(&path, "/workspace").unwrap();
        tombstone(&mut db, "pending");
        let blocker = Connection::open(&path).unwrap();
        blocker.execute_batch("BEGIN EXCLUSIVE").unwrap();
        assert!(matches!(
            db.pending_deletions(None, 1),
            Err(StoreError::Busy)
        ));
        assert!(matches!(
            db.deletion_record("pending", CREATED),
            Err(StoreError::Busy)
        ));
        blocker.execute_batch("ROLLBACK").unwrap();
        assert_eq!(db.pending_deletions(None, 1).unwrap().jobs.len(), 1);
        assert_eq!(
            db.deletion_record("pending", CREATED)
                .unwrap()
                .unwrap()
                .job
                .progress,
            32
        );
    }
}
