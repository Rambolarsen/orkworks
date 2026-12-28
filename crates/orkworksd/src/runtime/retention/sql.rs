//! Automatic archive, cleanup and evidence trim of a workspace that keeps its sessions
//! in SQLite. Each session is decided from its own record, and then goes through the
//! same steps as an archive or delete that the user asks for. A session that cannot be
//! read, or that changes in between, is left for the next pass.
use super::{may_idle, protected_observation_ids, warning_is_due, watch_idle_session, IdleClock};
use crate::session_application::session_actions::SessionAction;
use crate::session_application::sql_writes::SessionWrites;
use crate::session_store::{RetentionRow, RetentionStage, StoreError};
use crate::{AppState, RetentionConfig};
use chrono::{DateTime, Utc};
use std::sync::Arc;
use std::time::Duration;

pub(super) async fn clean_up(
    state: &Arc<AppState>,
    writes: &Arc<SessionWrites>,
    now: DateTime<Utc>,
    close_wait: Duration,
) {
    if let Err(error) = expire(state, writes, RetentionStage::Archive, now).await {
        tracing::warn!(
            temporary = error.is_temporary(),
            "retention: closed sessions could not be listed"
        );
        return;
    }
    archive_idle(state, writes, now, close_wait).await;
    if let Err(error) = expire(state, writes, RetentionStage::Delete, now).await {
        tracing::warn!(
            temporary = error.is_temporary(),
            "retention: archived sessions could not be listed"
        );
    }
}

/// The age at which `stage` takes a session, or `None` while it is off.
fn age_limit(config: &RetentionConfig, stage: RetentionStage) -> Option<chrono::Duration> {
    let days = match stage {
        RetentionStage::Archive => config.auto_archive_after_days,
        RetentionStage::Delete => config.delete_archived_after_days,
    };
    (config.applied && days > 0).then(|| chrono::Duration::days(i64::from(days)))
}

/// An error means that the sessions could not be listed.
async fn expire(
    state: &Arc<AppState>,
    writes: &Arc<SessionWrites>,
    stage: RetentionStage,
    now: DateTime<Utc>,
) -> Result<(), StoreError> {
    let mut after: Option<RetentionRow> = None;
    loop {
        let limit = age_limit(&*state.retention_config.read().await, stage);
        let Some(limit) = limit else {
            return Ok(());
        };
        let page = writes.retention_page(stage, now - limit, after).await?;
        for row in &page {
            if !writes.is_open() {
                return Ok(());
            }
            let done = match stage {
                RetentionStage::Archive => archive_closed(state, writes, &row.id, now).await,
                RetentionStage::Delete => delete_archived(state, writes, &row.id, now).await,
            };
            if let Err(error) = done {
                tracing::warn!(
                    ?stage,
                    temporary = error.is_temporary(),
                    "retention: session left as it is"
                );
            }
        }
        after = page.last().cloned();
        if after.is_none() {
            return Ok(());
        }
    }
}

async fn archive_closed(
    state: &AppState,
    writes: &Arc<SessionWrites>,
    id: &str,
    now: DateTime<Utc>,
) -> Result<(), StoreError> {
    let captured = writes.capture_organization(id.into()).await?;
    let stage = RetentionStage::Archive;
    let limit = age_limit(&*state.retention_config.read().await, stage);
    let Some(limit) = limit else {
        return Ok(());
    };
    if captured.is_expired(stage, now, limit)? {
        let archived = captured.apply_with_timeout(SessionAction::Archive, Duration::ZERO);
        archived.await?;
        tracing::info!("retention: auto-archived closed session");
    }
    Ok(())
}

async fn delete_archived(
    state: &AppState,
    writes: &Arc<SessionWrites>,
    id: &str,
    now: DateTime<Utc>,
) -> Result<(), StoreError> {
    let captured = writes.capture_organization(id.into()).await?;
    let stage = RetentionStage::Delete;
    // Held until the session is deleted, so that a change of the settings is either
    // seen here or comes after.
    let config = state.retention_config.read().await;
    let Some(limit) = age_limit(&config, stage) else {
        return Ok(());
    };
    if !captured.is_expired(stage, now, limit)? {
        return Ok(());
    }
    let deleted = captured.begin_delete_with_timeout(Duration::ZERO).await?;
    drop(config);
    tracing::info!("retention: deleted expired archived session");
    // Files that cannot be removed yet stay with their pending deletion.
    writes
        .settle_deletion(&deleted.id, &deleted.created_at)
        .await;
    Ok(())
}

async fn archive_idle(
    state: &Arc<AppState>,
    writes: &Arc<SessionWrites>,
    now: DateTime<Utc>,
    close_wait: Duration,
) {
    let clock = {
        let config = state.retention_config.read().await;
        if age_limit(&config, RetentionStage::Archive).is_none()
            || !config.auto_archive_active_sessions
        {
            return;
        }
        IdleClock::new(config.auto_archive_after_days, now)
    };
    let running: Vec<String> = {
        let sessions = state.sessions.lock().unwrap();
        let running = sessions.iter().filter(|(_, handle)| {
            handle.info.lifecycle == "alive" || handle.runtime.auto_archive_warned_at.is_some()
        });
        running.map(|(id, _)| id.clone()).collect()
    };
    for id in running {
        if !writes.is_open() {
            return;
        }
        if let Err(error) = watch(state, writes, &id, clock, close_wait).await {
            // A warning stays only while the reason not to act may pass by itself.
            if !error.is_temporary() {
                clear_warning(state, &id);
            }
            tracing::warn!(
                temporary = error.is_temporary(),
                "retention: idle session left as it is"
            );
        }
    }
}

fn clear_warning(state: &AppState, id: &str) {
    let mut sessions = state.sessions.lock().unwrap();
    let handle = sessions.get_mut(id);
    if handle.is_some_and(|handle| handle.runtime.clear_auto_archive_warning()) {
        state.updates.sessions_changed();
    }
}

/// Warns about one idle session, takes the warning back, or archives the session once
/// the warning has run out.
async fn watch(
    state: &AppState,
    writes: &Arc<SessionWrites>,
    id: &str,
    clock: IdleClock,
    close_wait: Duration,
) -> Result<(), StoreError> {
    let captured = writes.capture_organization(id.into()).await?;
    let is_protected = captured.is_protected();
    let record = captured.metadata()?;
    let seen = record.clone();
    let (changed, due) = captured
        .with_runtime(move |handle| {
            if is_protected || !may_idle(handle, &seen) {
                return (handle.runtime.clear_auto_archive_warning(), None);
            }
            let watched = watch_idle_session(clock, handle, &seen.last_activity);
            (watched.changed, watched.due)
        })
        .await?;
    if changed {
        state.updates.sessions_changed();
    }
    let Some(warned_at) = due else {
        return Ok(());
    };
    // Typing in the session, or a change of the settings, takes the warning back.
    let may_stop = move |handle: &crate::SessionHandle| {
        may_idle(handle, &record) && warning_is_due(handle, warned_at, clock.now)
    };
    captured.archive_running(close_wait, may_stop).await?;
    tracing::info!("retention: auto-archived idle session after closing it");
    Ok(())
}

/// Only for a blocking thread that holds no application guard.
pub(super) fn trim_evidence(writes: &SessionWrites, now: DateTime<Utc>) -> Vec<String> {
    let protected = |ws: &crate::WorkspaceState| {
        protected_observation_ids(ws).map_err(|error| StoreError::Io(std::io::Error::other(error)))
    };
    match writes.trim_evidence(now, protected) {
        Ok(removed) => {
            if !removed.is_empty() {
                tracing::info!(removed = removed.len(), "trimmed repeated evidence");
            }
            removed
        }
        Err(error) => {
            tracing::warn!(
                temporary = error.is_temporary(),
                "repeated evidence was not trimmed"
            );
            Vec::new()
        }
    }
}

#[cfg(test)]
#[path = "sql_tests.rs"]
mod tests;
