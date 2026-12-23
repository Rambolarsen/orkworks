//! User-owned title operations. Label epochs fence delayed automatic work.
use super::sql_writes::live_write::{SessionIntent, SessionWrite, WriteFailure};
use super::sql_writes::SessionWrites;
use super::{SessionApplication, SessionError, SessionTransactionError, WriteScope};
use crate::metadata::internal_mutations::InternalMutation;
use crate::metadata::{LabelSource, SessionMetadata};
use crate::session_store::StoreError;
use crate::{peon, AppState, SessionHandle};
use std::sync::Arc;

#[derive(serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum TitleAction {
    Read,
    Set,
    Automatic,
}

#[derive(serde::Serialize)]
pub(crate) struct SessionTitle {
    pub(crate) title: String,
    pub(crate) automatic: bool,
}

impl SessionTitle {
    fn of(meta: &SessionMetadata) -> Self {
        Self {
            title: meta.label.clone(),
            automatic: meta.label_source != LabelSource::User,
        }
    }
}

/// Ends label work that started before this title.
fn retire_label_work(
    state: &AppState,
    id: &str,
    epochs: &mut std::collections::HashMap<String, u64>,
) -> u64 {
    let epoch = epochs.entry(id.to_owned()).or_default();
    *epoch = epoch.saturating_add(1);
    state.peon.label_hint.write().unwrap().remove(id);
    state.peon.label_pending.write().unwrap().remove(id);
    *epoch
}

/// Lets Peon improve an automatic title.
fn hint_at_title(state: &AppState, id: &str, title: &SessionTitle, epoch: u64) {
    if !title.automatic || !peon::is_descriptive_input(&title.title) {
        return;
    }
    state.peon.label_hint.write().unwrap().insert(
        id.to_owned(),
        crate::LabelHint {
            text: title.title.clone(),
            epoch,
            from_initial_prompt: false,
            context: Vec::new(),
        },
    );
    let mut pending = state.peon.label_pending.write().unwrap();
    pending.insert(id.to_owned());
}

/// Retires label work that started before this title, then shows it.
fn show_title(
    state: &AppState,
    id: &str,
    title: &SessionTitle,
    epochs: &mut std::collections::HashMap<String, u64>,
    handle: Option<&mut SessionHandle>,
) {
    let epoch = retire_label_work(state, id, epochs);
    if let Some(handle) = handle {
        handle.info.label.clone_from(&title.title);
        hint_at_title(state, id, title, epoch);
    }
}

impl SessionApplication {
    /// A title belongs to the session, so an ended one can have it too.
    fn session_title_sql(
        &self,
        writes: Arc<SessionWrites>,
        id: &str,
        expected_workspace: &str,
        changing: bool,
        title: Option<String>,
    ) -> Result<SessionTitle, SessionError> {
        let path = writes.with_workspace(|ws| ws.path.clone())?;
        let path = path.canonicalize().map_err(|_| SessionError::Conflict)?;
        if path.to_string_lossy() != expected_workspace {
            return Err(SessionError::Conflict);
        }
        if !changing {
            let record = writes.record(id).map_err(WriteFailure::from)?;
            return Ok(SessionTitle::of(&record.metadata));
        }
        crate::codex_session_store::invalidate_label_refresh_generation(id);
        let session = id.to_owned();
        // Older label work ends now, so a line typed while this is saved counts as
        // newer. The guard keeps epochs in the order of the lane.
        let mut epochs = self.state.peon.label_epochs.write().unwrap();
        let hint = self.state.peon.label_hint.read().unwrap().get(id).cloned();
        let pending = self.state.peon.label_pending.read().unwrap().contains(id);
        let epoch = retire_label_work(&self.state, id, &mut epochs);
        let ticket = writes.submit_for_session(
            id,
            SessionWrite {
                intent: SessionIntent::Ready(InternalMutation::UserTitle { title }),
                publish: Box::new(move |view, stored, _| {
                    let title = SessionTitle::of(stored?);
                    if let Some(handle) = view.handle.as_deref_mut() {
                        handle.info.label.clone_from(&title.title);
                        handle.runtime.titled_epoch = epoch;
                        // Not after a newer title or a conversation reset.
                        if view.label_epoch == epoch {
                            hint_at_title(view.state, &session, &title, epoch);
                        }
                    }
                    Some(title)
                }),
                afterwards: None,
            },
        );
        drop(epochs);
        let outcome = ticket.wait();
        if matches!(outcome, Err(WriteFailure::Store(ref error)) if !matches!(error, StoreError::Missing))
        {
            // No title was saved, so the naming it interrupted goes on.
            let epochs = self.state.peon.label_epochs.read().unwrap();
            let mut hints = self.state.peon.label_hint.write().unwrap();
            if epochs.get(id) == Some(&epoch) && !hints.contains_key(id) {
                if let Some(hint) = hint {
                    hints.insert(id.to_owned(), crate::LabelHint { epoch, ..hint });
                }
                if pending {
                    let mut pending = self.state.peon.label_pending.write().unwrap();
                    pending.insert(id.to_owned());
                }
            }
        }
        match outcome {
            Ok(title) => title.ok_or(SessionError::Internal("Could not save session title.")),
            Err(WriteFailure::Store(StoreError::Missing)) => {
                self.state.peon.label_epochs.write().unwrap().remove(id);
                Err(SessionError::NotFound)
            }
            // The workspace was closed, before or after the title was saved.
            Err(WriteFailure::Superseded | WriteFailure::Detached) => Err(SessionError::Conflict),
            Err(_) => Err(SessionError::Internal("Could not save session title.")),
        }
    }

    pub(crate) fn session_title(
        &self,
        id: &str,
        expected_workspace: &str,
        action: TitleAction,
        title: Option<String>,
    ) -> Result<SessionTitle, SessionError> {
        if id.is_empty()
            || id.len() > 256
            || !id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
        {
            return Err(SessionError::BadRequest("Invalid session ID."));
        }
        let title = match (&action, title) {
            (TitleAction::Set, Some(title)) => Some(
                crate::metadata::internal_mutations::normalize_user_title(&title).map_err(
                    |_| {
                        SessionError::BadRequest(
                            "Title must contain 1–100 characters without control characters.",
                        )
                    },
                )?,
            ),
            (TitleAction::Read | TitleAction::Automatic, None) => None,
            _ => {
                return Err(SessionError::BadRequest(
                    "Title must contain 1–100 characters without control characters.",
                ))
            }
        };
        let changing = !matches!(action, TitleAction::Read);
        if let Some(writes) = self.sql_writes() {
            return self.session_title_sql(writes, id, expected_workspace, changing, title);
        }
        // Match the native gate -> epoch -> workspace -> sessions lock ordering.
        if changing {
            crate::codex_session_store::invalidate_label_refresh_generation(id);
        }
        let mut epochs = self.state.peon.label_epochs.write().unwrap();
        let ws = self.state.workspace.lock().unwrap();
        let ws = ws.as_ref().ok_or(SessionError::Conflict)?;
        if ws
            .path
            .canonicalize()
            .map_err(|_| SessionError::Conflict)?
            .to_string_lossy()
            != expected_workspace
        {
            return Err(SessionError::Conflict);
        }
        if !changing {
            let meta = ws.metadata.read_session(id).ok_or(SessionError::NotFound)?;
            return Ok(SessionTitle::of(&meta));
        }
        let mut selected = None;
        let saved = ws
            .metadata
            .mutate_session_optional(id, WriteScope::NONE, |meta| {
                crate::metadata::internal_mutations::apply_user_title(meta, title.as_deref())?;
                selected = Some(SessionTitle::of(meta));
                Ok(true)
            })
            .map_err(|error| match error {
                SessionTransactionError::Io(error)
                    if error.kind() == std::io::ErrorKind::NotFound =>
                {
                    SessionError::NotFound
                }
                _ => SessionError::Internal("Could not save session title."),
            })?;
        if saved.is_none() {
            return Err(SessionError::NotFound);
        }
        let selected = selected.ok_or(SessionError::Internal("Could not save session title."))?;
        show_title(
            &self.state,
            id,
            &selected,
            &mut epochs,
            self.state.sessions.lock().unwrap().get_mut(id),
        );
        self.state.updates.sessions_changed();
        Ok(selected)
    }

    pub(crate) fn queue_contextual_title(
        &self,
        attempt: &crate::runtime::peon_runtime::AttemptContextView,
        capture: &crate::runtime::peon_runtime::PeonOutputCaptureIdentity,
        expected_epoch: u64,
        output: &[String],
    ) -> bool {
        let id = attempt.session_id();
        // Only this attempt refines the title, and a new title or topic moves the
        // epoch checked below, so the saved record may be read first.
        let saved = match self.sql_writes() {
            Some(writes) => match writes.record(id) {
                Ok(record) => Some(record.metadata),
                Err(_) => return false,
            },
            None => None,
        };
        let epochs = self.state.peon.label_epochs.read().unwrap();
        if epochs.get(id).copied().unwrap_or(0) != expected_epoch || output.is_empty() {
            return false;
        }
        let workspace = self.state.workspace.lock().unwrap();
        let sessions = self.state.sessions.lock().unwrap();
        if !sessions.get(id).is_some_and(|h| {
            attempt.is_current_with_session(h)
                && capture.is_current(
                    h.runtime.input_generation,
                    h.runtime.min_peon_output_revision,
                    &h.runtime.identity(),
                )
        }) {
            return false;
        };
        let Some(meta) = saved.or_else(|| {
            workspace
                .as_ref()
                .and_then(|ws| ws.metadata.read_session(id))
        }) else {
            return false;
        };
        if meta.label_context_refined
            || !meta.label_source.is_automatic()
            || !meta.label_source.accepts_peon()
        {
            return false;
        }
        let input = meta
            .last_user_input
            .as_deref()
            .filter(|s| peon::is_descriptive_input(s))
            .unwrap_or(&meta.label);
        if !peon::is_descriptive_input(input) || super::is_placeholder_label(input, id) {
            return false;
        }
        let context: Vec<String> = output
            .iter()
            .rev()
            .take(40)
            .map(|line| line.chars().take(500).collect())
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        self.state.peon.label_hint.write().unwrap().insert(
            id.to_owned(),
            crate::LabelHint {
                text: input.to_owned(),
                epoch: expected_epoch,
                from_initial_prompt: meta.label_from_initial_prompt,
                context,
            },
        );
        self.state
            .peon
            .label_pending
            .write()
            .unwrap()
            .insert(id.to_owned());
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_title_survives_conversation_reset_and_automatic_restores_input() {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let mut meta = crate::test_support::test_session_metadata(
            "manual-title",
            "Login",
            dir.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        meta.last_user_input = Some("repair the login redirect".into());
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);
        let app = SessionApplication::new(state.clone());
        let workspace = dir.path().canonicalize().unwrap().display().to_string();
        app.session_title(
            "manual-title",
            &workspace,
            TitleAction::Set,
            Some("Auth repair".into()),
        )
        .unwrap();
        assert!(app.reset_session_topic("manual-title", None));
        let selected = app
            .session_title("manual-title", &workspace, TitleAction::Read, None)
            .unwrap();
        assert_eq!(selected.title, "Auth repair");
        assert!(!selected.automatic);
        let selected = app
            .session_title("manual-title", &workspace, TitleAction::Automatic, None)
            .unwrap();
        assert_eq!(selected.title, "repair the login redirect");
        assert!(selected.automatic);
        assert_eq!(
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session("manual-title")
                .unwrap()
                .last_activity,
            "now"
        );
    }
}
