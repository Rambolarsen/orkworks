//! Read-only qualification of Claude Code interactive inventory snapshots.
//! No persistence, attention writes or transcript reads.

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
mod completion;
#[cfg(target_os = "macos")]
mod probe;
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub(crate) use completion::schedule;

const MAX_BYTES: usize = 256 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Signal {
    Busy,
    Idle,
    Permission,
    Question,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Unavailable {
    Invalid,
    Missing,
    Mismatch,
    Ambiguous,
    Unsupported,
}

// Deliberately omit name, cwd and other content from the decoded type.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Row {
    pid: Option<u32>,
    session_id: Option<String>,
    kind: String,
    started_at: u64,
    status: Option<String>,
    waiting_for: Option<String>,
    state: Option<serde::de::IgnoredAny>,
}

#[cfg(test)]
pub(super) fn decode(bytes: &[u8], pid: u32, session: &str) -> Result<Signal, Unavailable> {
    observation(bytes, pid, session).map(|row| row.signal)
}

pub(super) struct Observation {
    pub(super) signal: Signal,
    pub(super) started_at: u64,
}

pub(super) fn observation(
    bytes: &[u8],
    pid: u32,
    session: &str,
) -> Result<Observation, Unavailable> {
    use Unavailable::*;
    let expected = uuid::Uuid::try_parse(session).map_err(|_| Invalid)?;
    if bytes.len() > MAX_BYTES || pid == 0 || expected.is_nil() || expected.to_string() != session {
        return Err(Invalid);
    }
    let rows: Vec<Row> = serde_json::from_slice(bytes).map_err(|_| Invalid)?;
    // A second row sharing either key makes even an exact match ambiguous.
    let mut candidates = rows.iter().filter(|r| {
        // Aliases can make an exact match ambiguous, but may never win.
        r.pid == Some(pid)
            || r.session_id
                .as_deref()
                .and_then(|id| uuid::Uuid::try_parse(id).ok())
                == Some(expected)
    });
    let row = candidates.next().ok_or(Missing)?;
    if candidates.next().is_some() {
        return Err(Ambiguous);
    }
    if row.pid != Some(pid) || row.session_id.as_deref() != Some(session) {
        return Err(Mismatch);
    }
    if row.kind != "interactive" || row.state.is_some() || row.started_at == 0 {
        return Err(Unsupported);
    }
    let signal = match (row.status.as_deref(), row.waiting_for.as_deref()) {
        (Some("busy"), None) => Ok(Signal::Busy),
        (Some("idle"), None) => Ok(Signal::Idle),
        (Some("waiting"), Some("permission prompt")) => Ok(Signal::Permission),
        (Some("waiting"), Some("input needed")) => Ok(Signal::Question),
        _ => Err(Unsupported),
    }?;
    Ok(Observation {
        signal,
        started_at: row.started_at,
    })
}

pub(super) use super::claude_membership::Candidate;

/// A comparison candidate only. An idle foreground cannot certify that
/// the harness reported every delegated job or authorize automatic cleanup.
pub(super) fn project(signal: Signal, prompt_pending: bool, background: bool) -> Candidate {
    match signal {
        Signal::Permission | Signal::Question => Candidate::NeedsYou,
        _ if prompt_pending => Candidate::NeedsYou,
        Signal::Busy => Candidate::Working,
        Signal::Idle if background => Candidate::Working,
        Signal::Idle => Candidate::Idle,
    }
}

fn readiness(
    signal: Option<Signal>,
    prompt: bool,
    active: bool,
    empty_parent: bool,
) -> Option<Candidate> {
    match signal.map(|s| project(s, prompt, active)) {
        Some(Candidate::Idle) if !empty_parent => None,
        None if prompt => Some(Candidate::NeedsYou),
        None if active => Some(Candidate::Working),
        candidate => candidate,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    const ID: &str = "bca03a1b-a9b2-4441-b03e-14a78803b1d4";
    const OTHER: &str = "39dc905e-92db-4173-ac87-60ac5bfa3d39";

    fn row(pid: u32, session: &str) -> Value {
        json!({"kind":"interactive","startedAt":1790000000000u64,"pid":pid,
            "sessionId":session,"status":"idle","cwd":"/same","name":"busy"})
    }

    fn sample(rows: &[Value]) -> Result<Signal, Unavailable> {
        decode(&serde_json::to_vec(rows).unwrap(), 42, ID)
    }

    #[test]
    fn resume_mismatch_cannot_match_by_pid_directory_or_session_alone() {
        assert_eq!(sample(&[row(42, OTHER)]), Err(Unavailable::Mismatch));
        assert_eq!(sample(&[row(43, ID)]), Err(Unavailable::Mismatch));
        assert_eq!(sample(&[row(43, OTHER)]), Err(Unavailable::Missing));
        assert_eq!(sample(&[row(43, OTHER), row(42, ID)]), Ok(Signal::Idle));
        for duplicate in [row(42, ID), row(43, ID), row(42, OTHER)] {
            assert_eq!(
                sample(&[row(42, ID), duplicate]),
                Err(Unavailable::Ambiguous)
            );
        }
    }

    #[test]
    fn native_identity_rejects_aliases_and_nil_even_for_an_exact_pid() {
        for id in [
            ID.to_uppercase(),
            ID.replace('-', ""),
            uuid::Uuid::nil().to_string(),
        ] {
            let bytes = serde_json::to_vec(&[row(42, &id)]).unwrap();
            assert_eq!(decode(&bytes, 42, &id), Err(Unavailable::Invalid));
        }
        assert_eq!(
            sample(&[row(42, ID), row(43, &ID.to_uppercase())]),
            Err(Unavailable::Ambiguous)
        );
    }

    #[test]
    fn recognizes_explicit_interactive_status_only() {
        let mut r = row(42, ID);
        r["status"] = json!("busy");
        assert_eq!(sample(&[r.clone()]), Ok(Signal::Busy));
        r["waitingFor"] = json!("permission prompt");
        assert_eq!(sample(&[r.clone()]), Err(Unavailable::Unsupported));
        r["status"] = json!("waiting");
        assert_eq!(sample(&[r.clone()]), Ok(Signal::Permission));
        r["waitingFor"] = json!("input needed");
        assert_eq!(sample(&[r.clone()]), Ok(Signal::Question));
        r["waitingFor"] = json!("worker request");
        assert_eq!(sample(&[r]), Err(Unavailable::Unsupported));
        for field in ["kind", "status", "state", "startedAt"] {
            let mut r = row(42, ID);
            r[field] = json!("background");
            assert!(sample(&[r]).is_err());
        }
    }

    #[test]
    fn malformed_or_unbounded_inventory_is_unavailable() {
        assert_eq!(sample(&[]), Err(Unavailable::Missing));
        for bytes in [
            b"[".as_slice(),
            b"{}",
            b"[] trailing",
            b"[{\"pid\":42,\"pid\":42}]",
            &[b' '; 262145],
        ] {
            assert_eq!(decode(bytes, 42, ID), Err(Unavailable::Invalid));
        }
        assert!(decode(b"[]", 0, ID).is_err());
        assert!(decode(b"[]", 42, "").is_err());
    }
    #[test]
    fn a_ready_foreground_is_not_always_an_idle_session() {
        use Candidate::*;
        assert_eq!(project(Signal::Idle, false, true), Working);
        assert_eq!(project(Signal::Idle, false, false), Idle);
        assert_eq!(project(Signal::Busy, false, false), Working);
        for signal in [Signal::Idle, Signal::Busy] {
            assert_eq!(project(signal, true, true), NeedsYou);
        }
        for signal in [Signal::Permission, Signal::Question] {
            assert_eq!(project(signal, false, true), NeedsYou);
        }
    }
}

#[cfg(test)]
mod readiness_tests {
    use super::*;

    #[test]
    fn claude_readiness_requires_independent_idle_and_empty_parent_stop() {
        use Candidate::*;
        assert_eq!(readiness(None, false, false, true), None);
        assert_eq!(readiness(Some(Signal::Idle), false, false, false), None);
        assert_eq!(
            readiness(Some(Signal::Idle), false, true, true),
            Some(Working)
        );
        assert_eq!(
            readiness(Some(Signal::Idle), false, false, true),
            Some(Idle)
        );
        assert_eq!(
            readiness(Some(Signal::Busy), false, false, true),
            Some(Working)
        );
        assert_eq!(readiness(None, false, true, false), Some(Working));
        assert_eq!(readiness(None, true, true, false), Some(NeedsYou));
        assert_eq!(
            readiness(Some(Signal::Question), false, true, false),
            Some(NeedsYou)
        );
        assert_eq!(
            readiness(Some(Signal::Permission), false, true, false),
            Some(NeedsYou)
        );
    }
}
