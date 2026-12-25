//! Session actions in a workspace that keeps its sessions in SQLite. The rules are
//! those of `session_actions`; the store is read before any application guard.
use super::session_actions::{
    PreservedWorktreeNotice, SessionAction, SessionActionOutcome, SessionActionRequest,
};
use super::sql_writes::organization::CapturedOrganization;
use super::sql_writes::SessionWrites;
use super::{SessionApplication, SessionError};
use crate::session_archive::{ManagedWorktreeCleanupStatus, OrganizationProjection, SessionState};
use crate::session_store::StoreError;
use std::sync::Arc;
use std::time::Duration;

const CHANGED: &str = "Session changed; refresh and try again";
const BUSY: &str = "A session action is already running";
const UNFINISHED: &str = "Close must finish before deleting a session";

/// Why the store refused, in words the desktop can show.
fn refused(error: StoreError) -> SessionError {
    match error {
        StoreError::Missing => SessionError::NotFound,
        StoreError::Conflict => SessionError::ConflictWithMessage(CHANGED),
        error => {
            let is_temporary = error.is_temporary();
            tracing::warn!(%error, "session action refused by the store");
            SessionError::ConflictWithMessage(if is_temporary {
                "Session storage is not responding. Try again."
            } else {
                "Session state unavailable"
            })
        }
    }
}

fn refused_closing(error: StoreError) -> SessionError {
    match error {
        StoreError::Expired => {
            SessionError::ConflictWithMessage("Close is still finishing; refresh and try again")
        }
        error => refused(error),
    }
}

/// The session as the caller last saw it, which the token proves.
async fn capture(
    writes: &Arc<SessionWrites>,
    id: &str,
    token: &str,
) -> Result<(CapturedOrganization, OrganizationProjection), SessionError> {
    let captured = writes.capture_organization(id.into()).await;
    let captured = captured.map_err(refused)?;
    let projection = captured.projection();
    if projection.session_action_token.as_deref() != Some(token) {
        return Err(SessionError::ConflictWithMessage(CHANGED));
    }
    Ok((captured, projection))
}

impl SessionApplication {
    pub(super) async fn session_action_sql(
        writes: Arc<SessionWrites>,
        id: &str,
        request: SessionActionRequest,
        wait: Duration,
    ) -> Result<SessionActionOutcome, SessionError> {
        let action = request.action;
        let (captured, _) = capture(&writes, id, &request.token).await?;
        if !captured.permits(action) {
            return Err(SessionError::ConflictWithMessage(
                "Action is unavailable in this session state",
            ));
        }
        if captured.is_busy() {
            return Err(SessionError::ConflictWithMessage(BUSY));
        }
        if matches!(action, SessionAction::Favorite | SessionAction::Unfavorite) {
            let saved = captured.set_favorited(action == SessionAction::Favorite);
            let projection = saved.await.map_err(refused)?;
            return Ok(SessionActionOutcome::Projection(projection));
        }
        // An archived choice outlives a record that says the session runs again.
        if captured.state() == SessionState::Archived && !captured.is_closed().map_err(refused)? {
            return Err(SessionError::ConflictWithMessage(
                "Session is still closing",
            ));
        }
        let refused = if captured.state() == SessionState::Active {
            refused_closing
        } else {
            refused
        };
        match action {
            SessionAction::Delete => delete(writes, captured, wait, refused).await,
            SessionAction::Close => {
                let closed = captured.close_with_timeout(wait).await;
                closed.map_err(refused)?;
                Ok(SessionActionOutcome::Empty)
            }
            action => {
                let saved = captured.apply_with_timeout(action, wait).await;
                saved.map_err(refused)?;
                Ok(SessionActionOutcome::Empty)
            }
        }
    }

    /// Deletes a session that has already ended.
    pub(super) async fn forget_session_sql(
        writes: Arc<SessionWrites>,
        id: &str,
    ) -> Result<SessionActionOutcome, SessionError> {
        let captured = writes.capture_organization(id.into()).await;
        let captured = captured.map_err(refused)?;
        if captured.is_busy() {
            return Err(SessionError::ConflictWithMessage(BUSY));
        }
        if !captured.is_closed().map_err(refused)? {
            return Err(SessionError::ConflictWithMessage(UNFINISHED));
        }
        delete(writes, captured, Duration::ZERO, refused).await
    }

    pub(super) async fn remove_managed_worktree_sql(
        writes: Arc<SessionWrites>,
        id: &str,
        token: &str,
    ) -> Result<OrganizationProjection, SessionError> {
        let (captured, projection) = capture(&writes, id, token).await?;
        if !captured.is_closed().map_err(refused)? {
            return Err(SessionError::ConflictWithMessage(
                "Close this session before removing its managed worktree.",
            ));
        }
        let Some(worktree) = captured.worktree() else {
            return Err(SessionError::ConflictWithMessage(
                "This session does not have a managed worktree.",
            ));
        };
        if worktree.cleanup_status == ManagedWorktreeCleanupStatus::Removed {
            return Ok(projection);
        }
        if captured.is_busy() {
            return Err(SessionError::ConflictWithMessage(BUSY));
        }
        let removed = captured.remove_worktree().await.map_err(refused)?;
        removed.ok_or(SessionError::ConflictWithMessage(
            "Another active session is currently using this managed worktree.",
        ))
    }
}

async fn delete(
    writes: Arc<SessionWrites>,
    captured: CapturedOrganization,
    wait: Duration,
    refused: fn(StoreError) -> SessionError,
) -> Result<SessionActionOutcome, SessionError> {
    let admitted = captured.begin_delete_with_timeout(wait).await;
    let admitted = admitted.map_err(refused)?;
    let kept = admitted.preserved_worktree;
    // The session is gone from here on, so its files go with or without the caller.
    let cleanup = tokio::spawn(async move {
        writes
            .settle_deletion(&admitted.id, &admitted.created_at)
            .await
    });
    if !cleanup.await.unwrap_or(false) {
        return Err(SessionError::DeletionPending(kept));
    }
    Ok(kept.map_or(
        SessionActionOutcome::Empty,
        SessionActionOutcome::PreservedWorktree,
    ))
}

/// What to tell the user about a deletion whose files are not all gone.
pub(crate) fn pending_deletion_message(kept: Option<&PreservedWorktreeNotice>) -> String {
    let message = "The session was deleted, but some of its files could not be removed yet. OrkWorks tries again when this workspace is next opened.";
    match kept {
        Some(kept) => format!(
            "{message} Managed worktree kept at {}: {}",
            kept.preserved_worktree_path, kept.reason
        ),
        None => message.into(),
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
#[path = "sql_actions_tests.rs"]
pub(crate) mod tests;
