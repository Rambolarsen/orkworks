//! Staged source for one connection's complete live snapshot and later changes.

use super::{encode_bounded, encode_row, live_rows, LiveRow, SessionWrites, StoreError};
use crate::{
    runtime::session_runtime::RuntimeIdentity,
    session_application::sql_writes::live_read::LiveSession,
    session_store::{LiveResponseBytes, Summary},
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, sync::Arc};

pub(super) const SESSION_READ_PROTOCOL: u8 = 2;

pub(crate) struct SessionUpdateSource {
    instance: String,
    owner: Arc<SessionWrites>,
    previous: Option<Baseline>,
}

struct Baseline {
    sequence: u64,
    rows: BTreeMap<String, RowVersion>,
    history_generation: i64,
}

#[derive(PartialEq, Eq)]
struct RowVersion {
    runtime: RuntimeIdentity,
    summary_digest: [u8; 32],
}

#[derive(Serialize)]
struct Update<'a> {
    version: u8,
    instance: &'a str,
    sequence: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    base: Option<u64>,
    reset: bool,
    changed: &'a [LiveRow],
    removed: &'a [&'a str],
    #[serde(skip_serializing_if = "Option::is_none")]
    history_changed: Option<String>,
}

impl SessionUpdateSource {
    pub(crate) fn new(owner: Arc<SessionWrites>) -> Self {
        Self {
            instance: uuid::Uuid::new_v4().to_string(),
            owner,
            previous: None,
        }
    }

    /// A new source starts with a complete snapshot and a history invalidation.
    /// A connection with a gap or a failed send discards its source and instance.
    pub(crate) async fn next(&mut self) -> Result<Option<LiveResponseBytes>, StoreError> {
        let previous_ids = self
            .previous
            .iter()
            .flat_map(|old| old.rows.keys().map(String::as_str));
        let mut next = None;
        let body = self
            .owner
            .encode_live(previous_ids, |summaries, captured, history_generation| {
                let (bytes, baseline) = self.prepare(summaries, captured, history_generation)?;
                next = Some(baseline);
                Ok(bytes)
            })
            .await?;
        // Only accept a baseline after the application owner revalidates the
        // workspace and exact live inventory following serialization.
        self.previous = next;
        Ok((!body.as_ref().is_empty()).then_some(body))
    }

    fn prepare(
        &self,
        summaries: Vec<Summary>,
        captured: &[LiveSession],
        history_generation: i64,
    ) -> Result<(Vec<u8>, Baseline), StoreError> {
        let previous = self.previous.as_ref();
        let mut current = BTreeMap::new();
        let mut changed = Vec::new();
        let mut changed_bytes = 0;
        for (row, session) in live_rows(summaries, captured)?.into_iter().zip(captured) {
            let bytes = encode_row(&row)?;
            let version = RowVersion {
                runtime: session.runtime.clone(),
                summary_digest: Sha256::digest(&bytes).into(),
            };
            let changed_row = previous.and_then(|old| old.rows.get(&session.id)) != Some(&version);
            current.insert(session.id.clone(), version);
            if changed_row {
                changed_bytes += bytes.len();
                changed.push(row);
            }
        }
        let removed: Vec<&str> = previous
            .into_iter()
            .flat_map(|old| old.rows.keys())
            .filter(|id| !current.contains_key(*id))
            .map(String::as_str)
            .collect();
        let history_changed = previous
            .is_none_or(|old| old.history_generation != history_generation)
            .then(|| history_generation.to_string());
        let has_changes = !changed.is_empty() || !removed.is_empty() || history_changed.is_some();
        let base = previous.map(|old| old.sequence);
        let sequence = match (has_changes, base) {
            (true, Some(last)) => last.checked_add(1).ok_or(StoreError::TooLarge)?,
            (_, last) => last.unwrap_or(0),
        };
        let bytes = if has_changes {
            let mut update = Update {
                version: SESSION_READ_PROTOCOL,
                instance: &self.instance,
                sequence,
                base,
                reset: previous.is_none(),
                changed: &[],
                removed: &[],
                history_changed,
            };
            // IDs are validated ASCII without JSON escapes by the live owner.
            let removed_bytes: usize = removed.iter().map(|id| id.len() + 2).sum();
            let encoded_len = serde_json::to_vec(&update)?.len()
                + changed_bytes
                + changed.len().saturating_sub(1)
                + removed_bytes
                + removed.len().saturating_sub(1);
            update.changed = &changed;
            update.removed = &removed;
            encode_bounded(&update, encoded_len)?
        } else {
            Vec::new()
        };
        Ok((
            bytes,
            Baseline {
                sequence,
                rows: current,
                history_generation,
            },
        ))
    }
}
