//! The anti-spam trim of evidence files. What is dropped is decided by the rule of
//! `redundant_occurrences`, as in a JSON workspace.
use super::*;

/// The Peon hits of one session with their sequence numbers.
type Hits = Vec<(u64, Occurrence<String>)>;

fn hit(record: &RecordData, protected: &HashSet<String>) -> Option<Occurrence<String>> {
    let Occurrence {
        fingerprint,
        is_protected,
        observed_at,
    } = Occurrence::of(record.observation()?, protected)?;
    Some(Occurrence {
        fingerprint: fingerprint.to_owned(),
        is_protected,
        observed_at,
    })
}

/// The sequence numbers of the hits to drop.
fn redundant(mut hits: Hits) -> HashSet<u64> {
    hits.sort_by_key(|(sequence, _)| *sequence);
    redundant_occurrences(hits, chrono::Duration::seconds(SPAM_WINDOW_SECS))
}

/// The sessions with something to trim.
pub(in crate::workflow_observations) fn redundant_sessions(
    directory: &HeldDir,
    request: ScanRequest,
    epoch: &str,
    workspace: &str,
    protected: &HashSet<String>,
) -> Result<Vec<String>> {
    let mut found = Vec::new();
    let mut current = (String::new(), Hits::new());
    let mut finish = |(session, hits): (String, Hits)| {
        if !redundant(hits).is_empty() {
            found.push(session);
        }
    };
    request.inspect_at(
        directory,
        epoch,
        workspace,
        None,
        |session, record, _, _, _| {
            if current.0 != session {
                finish(std::mem::replace(
                    &mut current,
                    (session.to_owned(), Hits::new()),
                ));
            }
            if let Some(hit) = hit(record, protected) {
                current.1.push((record.sequence(), hit));
            }
            Ok(())
        },
    )?;
    finish(current);
    Ok(found)
}

/// Trims one session's file and returns the IDs of the removed observations. The
/// file is replaced as a whole, so an error leaves the old one in place.
pub(in crate::workflow_observations) fn trim(
    directory: &HeldDir,
    source: &SqlSource,
    request: ScanRequest,
    protected: &HashSet<String>,
    now: DateTime<Utc>,
) -> Result<Vec<String>> {
    let deadline = request.deadline();
    let session = source.session_id();
    let name = native::component(directory, session)?;
    let mut segment = native::Pin::capture(directory, &name)?;
    let mut indices = Vec::new();
    let mut hits = Hits::new();
    let inventory = request.inspect_at(
        directory,
        source.database_epoch(),
        source.workspace_sha256(),
        Some(session),
        |_, record, offset, len, stamp| {
            if segment.original != Some(stamp) {
                return Err(StoreError::Conflict);
            }
            let hit = hit(record, protected);
            hits.extend(hit.map(|hit| (record.sequence(), hit)));
            indices.push(Index::of(record, offset, len)?);
            Ok(())
        },
    )?;
    let dropped = redundant(hits);
    if dropped.is_empty() {
        return Ok(Vec::new());
    }
    indices.sort_by_key(|index| index.sequence);
    let mut budget = ReadBudget {
        used: inventory.bytes,
    };
    let mut removed = Vec::new();
    for index in &mut indices {
        index.expire(now);
        if dropped.contains(&index.sequence) {
            let line = segment.read(directory, index, &mut budget, Some(deadline))?;
            let old = decode_line(&line, session)?;
            index.evict(session, &old, now)?;
            removed.push(old.identity().0.to_owned());
        }
    }
    let retries = indices.iter().filter(|i| i.mode == Mode::Tombstone).count();
    let excess = retries.saturating_sub(MAX_TOMBSTONES);
    let retries = indices.iter_mut().filter(|i| i.mode == Mode::Tombstone);
    retries.take(excess).for_each(|i| i.mode = Mode::Drop);
    check_deadline(deadline)?;
    native::rewrite(
        directory,
        &mut segment,
        &indices,
        None,
        session,
        now,
        &mut budget,
    )?;
    Ok(removed)
}
