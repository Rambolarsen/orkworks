//! Final completion: every durable stage bit plus the recommendation-journal gate.
use super::*;
use crate::session_application::session_actions::PreservedWorktreeNotice;

/// The tombstone and its job are gone. `detached` reports that the original
/// owner changed before its remembered runtime could be forgotten. SQL held the
/// last record of a preserved worktree, so the notice is handed over here.
#[derive(Debug)]
#[must_use]
pub(crate) struct DeletionCompletion {
    pub(crate) detached: bool,
    pub(crate) preserved_worktree: Option<PreservedWorktreeNotice>,
}

/// Result of one resume. Pending jobs keep their progress for a later one.
/// `stopped` is a queue read that ended the resume early. It never replaces the
/// rest: completed jobs already lost their only durable record of a kept path.
#[derive(Debug, Default)]
#[must_use]
pub(crate) struct DeletionRecovery {
    pub(crate) completed: usize,
    pub(crate) pending: usize,
    pub(crate) preserved_worktrees: Vec<PreservedWorktreeNotice>,
    pub(crate) stopped: Option<StoreError>,
}

impl SessionWrites {
    /// Run the stages this job has not durably recorded, then complete it. Every
    /// stage recaptures the exact job, so an error leaves a retryable tombstone.
    /// A failed stage does not skip the rest: a recommendation journal left here
    /// would hold up every other deletion.
    pub(crate) async fn finish_deletion(
        self: &Arc<Self>,
        id: String,
        created: String,
    ) -> Result<DeletionCompletion, StoreError> {
        let progress = self
            .store
            .deletion_record(id.clone(), created.clone())
            .await?
            .ok_or(StoreError::Missing)?
            .job
            .progress;
        let mut failed = None;
        for stage in [
            Stage::Replay,
            Stage::Workflow,
            Stage::Images,
            Stage::Settings,
            Stage::Recommendations,
        ] {
            if progress & stage.bit() != 0 {
                continue;
            }
            if let Err(error) = self.run_stage(&id, &created, stage).await {
                failed.get_or_insert(error);
            }
        }
        if let Some(error) = failed {
            return Err(error);
        }
        self.capture_deletion(id, created).await?.complete().await
    }

    /// Finish an admitted deletion now. False leaves its job for a later resume:
    /// the next deletion that is held up, or the next open of the workspace.
    pub(crate) async fn settle_deletion(self: &Arc<Self>, id: &str, created: &str) -> bool {
        let done = self.finish_deletion(id.into(), created.into()).await;
        let Err(error) = done else {
            return true;
        };
        // Another job may hold the journal this one needs.
        tracing::warn!(session_id=%id,%error,"deletion cleanup held up; resuming every pending one");
        let _ = self.resume_pending_deletions().await;
        let record = self.store.deletion_record(id.into(), created.into()).await;
        matches!(record, Ok(None))
    }

    async fn run_stage(
        self: &Arc<Self>,
        id: &str,
        created: &str,
        stage: Stage,
    ) -> Result<(), StoreError> {
        let view = self.capture_deletion(id.into(), created.into()).await?;
        let receipt = match stage {
            Stage::Workflow => view.remove_workflow_evidence().await?,
            stage => view.remove(stage).await?,
        };
        receipt.files.map_err(StoreError::Io)?;
        receipt.progress.ok_or(StoreError::Unavailable)?.map(|_| ())
    }

    /// Resume every job left by an earlier process or a failed stage. A job that
    /// cannot finish yet stays pending and the ones behind it still run. Jobs
    /// ahead of a journal's owner can only finish after it, so passes repeat
    /// while any job advances; progress only grows, which bounds them.
    pub(crate) async fn resume_pending_deletions(self: &Arc<Self>) -> DeletionRecovery {
        let mut recovery = DeletionRecovery::default();
        loop {
            match self.resume_pass(&mut recovery).await {
                Ok(true) if recovery.pending > 0 => {}
                Ok(_) => return recovery,
                Err(error) => {
                    recovery.stopped = Some(error);
                    return recovery;
                }
            }
        }
    }

    /// Visit each pending job once. True when any job completed or advanced.
    async fn resume_pass(
        self: &Arc<Self>,
        recovery: &mut DeletionRecovery,
    ) -> Result<bool, StoreError> {
        let mut advanced = false;
        recovery.pending = 0;
        let mut cursor = None;
        loop {
            let page = self.store.pending_deletions(cursor, 100).await?;
            for job in page.jobs {
                match self
                    .finish_deletion(job.id.clone(), job.created_at.clone())
                    .await
                {
                    Ok(done) => {
                        advanced = true;
                        recovery.completed += 1;
                        recovery.preserved_worktrees.extend(done.preserved_worktree);
                    }
                    // Another owner finished this exact job after discovery.
                    Err(StoreError::Missing) => {}
                    Err(error) => {
                        recovery.pending += 1;
                        let now = self
                            .store
                            .deletion_record(job.id.clone(), job.created_at.clone())
                            .await;
                        advanced |=
                            matches!(now, Ok(Some(now)) if now.job.progress != job.progress);
                        tracing::warn!(session_id=%job.id,created=%job.created_at,%error,"deletion cleanup incomplete; job remains pending");
                    }
                }
            }
            cursor = page.cursor;
            if cursor.is_none() {
                return Ok(advanced);
            }
        }
    }

    /// Drop the exact closed runtime of a completed deletion from live memory, so
    /// it cannot present the deleted session again. False means the owner changed.
    fn forget_deleted_runtime(&self, id: &str, memory: &Memory) -> bool {
        let forgotten = self.organization_sessions(id, Some(memory), true, |_, sessions, pids| {
            let closed = session_actions::runtime_closed(sessions.get(id), pids.contains_key(id));
            if closed {
                sessions.remove(id);
            }
            closed
        }) == Some(true);
        if forgotten {
            crate::session_application::SessionApplication::new(self.state.clone())
                .clear_forgotten_session_tracking(id);
        }
        forgotten
    }
}

impl CapturedDeletion {
    /// Remove the job and tombstone once all stages are durable. The lane,
    /// organization reservation, lease and recommendation operation are held
    /// until SQL settles, including when the caller is gone.
    pub(crate) async fn complete(self) -> Result<DeletionCompletion, StoreError> {
        let claim = Arc::new(Claim {
            state: AtomicU8::new(0),
            deadline: Instant::now() + Duration::from_secs(2),
        });
        let _cancel = CancelOnDrop(claim.clone());
        let lane = self.owner.store.runtime_lane(&self.id)?;
        let handle = tokio::runtime::Handle::current();
        let job_claim = claim.clone();
        let (sent, mut received) = oneshot::channel();
        tokio::task::spawn_blocking(move || {
            let result = (|| {
                let _lane = handle
                    .block_on(tokio::time::timeout_at(
                        job_claim.deadline.into(),
                        lane.lock_owned(),
                    ))
                    .map_err(|_| StoreError::Expired)?;
                let record = handle
                    .block_on(
                        self.owner
                            .store
                            .deletion_record(self.id.clone(), self.created.clone()),
                    )?
                    .ok_or(StoreError::Missing)?;
                let required = crate::session_store::DELETE_PROGRESS_ALL_REQUIRED;
                if record.identity != self.identity || record.job.progress & required != required {
                    return Err(StoreError::Conflict);
                }
                let (_reservation, _lease, recommendations) = self
                    .owner
                    .organization_current(&self.id, Some(&self.memory), true, |ws, h, pid| {
                        if !session_actions::runtime_closed(h.as_deref(), pid)
                            || !Stage::Recommendations.current(
                                &self.workflow,
                                &self.recommendation_store,
                                ws,
                            )
                        {
                            return Err(StoreError::Conflict);
                        }
                        let lease = ws.lease.clone().ok_or(StoreError::Conflict)?;
                        let reservation = ws
                            .metadata
                            .organization
                            .reserve(&self.id)
                            .ok_or(StoreError::Conflict)?;
                        let recommendations = self
                            .recommendations
                            .as_ref()
                            .as_ref()
                            .map_err(recommendation_error)
                            .and_then(|bound| {
                                bound
                                    .claim_sql_cleanup()
                                    .map_err(|error| recommendation_error(&error))
                            })
                            .map_err(StoreError::Io)?;
                        job_claim.admit()?;
                        Ok((reservation, lease, recommendations))
                    })
                    .ok_or(StoreError::Conflict)??;
                #[cfg(test)]
                enter_replay_gate(&self.owner.replay_admitted);
                recommendations
                    .require_no_pending_journal()
                    .map_err(|error| StoreError::Io(recommendation_error(&error)))?;
                let preserved_worktree = handle
                    .block_on(self.owner.store.complete_delete(self.identity.clone()))?
                    .map(|worktree| PreservedWorktreeNotice {
                        preserved_worktree_path: worktree.root,
                        reason: worktree.cleanup_note.unwrap_or_else(|| {
                            "This managed worktree was kept when its session was deleted.".into()
                        }),
                    });
                if let Some(kept) = &preserved_worktree {
                    // The caller may be gone, and SQL no longer names the path.
                    tracing::warn!(session_id=%self.id,path=%kept.preserved_worktree_path,reason=%kept.reason,"deleted session left its managed worktree on disk");
                }
                let detached = !self.owner.forget_deleted_runtime(&self.id, &self.memory);
                if !detached {
                    self.owner.state.updates.sessions_changed();
                }
                Ok(DeletionCompletion {
                    detached,
                    preserved_worktree,
                })
            })();
            if let Err(error) = &result {
                tracing::warn!(session_id=%self.id,created=%self.created,%error,"deletion not completed; job remains pending");
            }
            let _ = sent.send(result);
        });
        tokio::select! { biased;
            result=&mut received=>result.map_err(|_|StoreError::Unavailable)?,
            _=tokio::time::sleep_until(claim.deadline.into())=>{
                if claim.cancel() { Err(StoreError::Expired) }
                else { received.await.map_err(|_|StoreError::Unavailable)? }
            }
        }
    }
}
